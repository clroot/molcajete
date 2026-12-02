//! Two-step sign-in: users' TOTP secrets and recovery codes
//! (`molcajete_user`, `molcajete_recovery_code`), the groups that require
//! it, and password sign-ins waiting for a code (`molcajete_mfa_login`).
//!
//! Secrets are stored encrypted with the `[secrets]` key, authenticated
//! with the user id ([`crate::secrets::SecretKeys::seal_user`]); these
//! functions take and return them decrypted.

use sqlx::Row as _;

use super::{Database, DbError, DbResult, now_millis, query};
use crate::secrets;

/// A user's TOTP state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Totp {
    /// The confirmed secret (base32); `None` without TOTP.
    pub secret: Option<String>,
    /// A secret being set up, waiting for a first code.
    pub pending_secret: Option<String>,
    /// The time step of the last accepted code.
    pub last_step: Option<i64>,
    /// Until when codes are refused after too many wrong ones (ms).
    pub locked_until: Option<i64>,
}

impl Database {
    pub async fn totp(&self, user_id: &str) -> DbResult<Totp> {
        let row = query!(
            self,
            "SELECT totp_secret, totp_pending_secret, totp_last_step, totp_locked_until \
             FROM molcajete_user WHERE user_id = ?"
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await
        .map_err(DbError::from_sqlx)?;
        let open = |column: &str| -> DbResult<Option<String>> {
            match row.try_get::<Option<String>, _>(column)? {
                Some(sealed) => Ok(Some(self.secrets()?.open_user(user_id, &sealed)?)),
                None => Ok(None),
            }
        };
        Ok(Totp {
            secret: open("totp_secret")?,
            pending_secret: open("totp_pending_secret")?,
            last_step: row.try_get("totp_last_step")?,
            locked_until: row.try_get("totp_locked_until")?,
        })
    }

    /// Keeps `secret` as the one being set up, replacing an earlier one.
    pub async fn set_pending_totp(&self, user_id: &str, secret: &str) -> DbResult<()> {
        let sealed = self.secrets()?.seal_user(user_id, secret);
        let done = query!(
            self,
            "UPDATE molcajete_user SET totp_pending_secret = ? WHERE user_id = ?"
        )
        .bind(sealed)
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        if done.rows_affected() == 0 {
            return Err(DbError::NotFound);
        }
        Ok(())
    }

    /// Makes the secret being set up the user's, with `step` as the last
    /// code used and `recovery_hashes` as their recovery codes. Fails with
    /// [`DbError::NotFound`] when no secret is being set up (or another
    /// request confirmed it first).
    pub async fn confirm_totp(
        &self,
        user_id: &str,
        step: i64,
        recovery_hashes: &[String],
    ) -> DbResult<()> {
        let mut tx = self.pool.begin().await?;
        let done = query!(
            self,
            "UPDATE molcajete_user SET totp_secret = totp_pending_secret, \
             totp_pending_secret = NULL, totp_last_step = ?, totp_failures = 0, \
             totp_locked_until = NULL \
             WHERE user_id = ? AND totp_pending_secret IS NOT NULL"
        )
        .bind(step)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() == 0 {
            return Err(DbError::NotFound);
        }
        // None given: the user's recovery codes stay.
        if !recovery_hashes.is_empty() {
            self.store_recovery_codes(&mut tx, user_id, recovery_hashes)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Records that the code of `step` was used, unless that step or a
    /// later one was used already (by another request, on any replica).
    /// Clears the count of wrong codes. Returns whether this call took it.
    pub async fn take_totp_step(&self, user_id: &str, step: i64) -> DbResult<bool> {
        let done = query!(
            self,
            "UPDATE molcajete_user SET totp_last_step = ?, totp_failures = 0 \
             WHERE user_id = ? AND (totp_last_step IS NULL OR totp_last_step < ?)"
        )
        .bind(step)
        .bind(user_id)
        .bind(step)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// Counts a wrong code. The `max_failures`-th in a row refuses codes
    /// for `lock_ms` and starts counting afresh; returns until when, then.
    pub async fn totp_failed(
        &self,
        user_id: &str,
        max_failures: i64,
        lock_ms: i64,
    ) -> DbResult<Option<i64>> {
        query!(
            self,
            "UPDATE molcajete_user SET totp_failures = totp_failures + 1 WHERE user_id = ?"
        )
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        let until = now_millis().saturating_add(lock_ms);
        let locked = query!(
            self,
            "UPDATE molcajete_user SET totp_failures = 0, totp_locked_until = ? \
             WHERE user_id = ? AND totp_failures >= ?"
        )
        .bind(until)
        .bind(user_id)
        .bind(max_failures)
        .execute(&self.pool)
        .await?;
        Ok((locked.rows_affected() == 1).then_some(until))
    }

    /// Turns two-step sign-in off: the TOTP secret, the one being set up,
    /// passkeys, the recovery codes, a lockout from wrong codes and
    /// sign-ins waiting for a code all go.
    pub async fn reset_totp(&self, user_id: &str) -> DbResult<()> {
        let mut tx = self.pool.begin().await?;
        let done = query!(
            self,
            "UPDATE molcajete_user SET totp_secret = NULL, totp_pending_secret = NULL, \
             totp_last_step = NULL, totp_failures = 0, totp_locked_until = NULL \
             WHERE user_id = ?"
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() == 0 {
            return Err(DbError::NotFound);
        }
        query!(
            self,
            "DELETE FROM molcajete_recovery_code WHERE user_id = ?"
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        query!(
            self,
            "DELETE FROM molcajete_webauthn_credential WHERE user_id = ?"
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        query!(self, "DELETE FROM molcajete_mfa_login WHERE user_id = ?")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Turns TOTP alone off, keeping passkeys and recovery codes.
    pub async fn disable_totp(&self, user_id: &str) -> DbResult<()> {
        query!(
            self,
            "UPDATE molcajete_user SET totp_secret = NULL, totp_pending_secret = NULL, \
             totp_last_step = NULL WHERE user_id = ?"
        )
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Replaces the user's recovery codes.
    pub async fn replace_recovery_codes(&self, user_id: &str, hashes: &[String]) -> DbResult<()> {
        let mut tx = self.pool.begin().await?;
        self.store_recovery_codes(&mut tx, user_id, hashes).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn store_recovery_codes(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Any>,
        user_id: &str,
        hashes: &[String],
    ) -> DbResult<()> {
        query!(
            self,
            "DELETE FROM molcajete_recovery_code WHERE user_id = ?"
        )
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
        let now = now_millis();
        for hash in hashes {
            query!(
                self,
                "INSERT INTO molcajete_recovery_code (user_id, code_hash, created_at) \
                 VALUES (?, ?, ?)"
            )
            .bind(user_id)
            .bind(hash)
            .bind(now)
            .execute(&mut **tx)
            .await
            .map_err(DbError::from_sqlx)?;
        }
        Ok(())
    }

    /// Uses up a recovery code; false when the user has no such code.
    pub async fn take_recovery_code(&self, user_id: &str, hash: &str) -> DbResult<bool> {
        let done = query!(
            self,
            "DELETE FROM molcajete_recovery_code WHERE user_id = ? AND code_hash = ?"
        )
        .bind(user_id)
        .bind(hash)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn count_recovery_codes(&self, user_id: &str) -> DbResult<i64> {
        let row = query!(
            self,
            "SELECT COUNT(*) AS n FROM molcajete_recovery_code WHERE user_id = ?"
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get("n")?)
    }

    /// Whether one of the user's groups requires two-step sign-in.
    pub async fn group_requires_mfa(&self, user_id: &str) -> DbResult<bool> {
        let row = query!(
            self,
            "SELECT COUNT(*) AS n FROM molcajete_group_member m \
             JOIN molcajete_group g ON g.group_id = m.group_id \
             WHERE m.user_id = ? AND g.mfa_required <> 0"
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get::<i64, _>("n")? > 0)
    }

    /// Remembers a password sign-in waiting for a code, keyed by the hash
    /// of the token in its cookie.
    pub async fn create_mfa_login(
        &self,
        token_hash: &str,
        user_id: &str,
        ttl_ms: i64,
    ) -> DbResult<()> {
        let now = now_millis();
        query!(
            self,
            "DELETE FROM molcajete_mfa_login WHERE expires_at <= ?"
        )
        .bind(now)
        .execute(&self.pool)
        .await?;
        query!(
            self,
            "INSERT INTO molcajete_mfa_login (token_hash, user_id, attempts, created_at, expires_at) \
             VALUES (?, ?, 0, ?, ?)"
        )
        .bind(token_hash)
        .bind(user_id)
        .bind(now)
        .bind(now.saturating_add(ttl_ms))
        .execute(&self.pool)
        .await
        .map_err(DbError::from_sqlx)?;
        Ok(())
    }

    /// The user of an unexpired sign-in waiting for a code.
    pub async fn mfa_login_user(&self, token_hash: &str) -> DbResult<String> {
        let row = query!(
            self,
            "SELECT user_id FROM molcajete_mfa_login WHERE token_hash = ? AND expires_at > ?"
        )
        .bind(token_hash)
        .bind(now_millis())
        .fetch_one(&self.pool)
        .await
        .map_err(DbError::from_sqlx)?;
        Ok(row.try_get("user_id")?)
    }

    /// Counts one more code tried for the sign-in and returns its user;
    /// [`DbError::NotFound`] when it expired or used its `max_attempts`.
    /// The count is taken before the code is checked, in one statement, so
    /// concurrent requests on several replicas cannot try more.
    pub async fn take_mfa_attempt(&self, token_hash: &str, max_attempts: i64) -> DbResult<String> {
        let done = query!(
            self,
            "UPDATE molcajete_mfa_login SET attempts = attempts + 1 \
             WHERE token_hash = ? AND attempts < ? AND expires_at > ?"
        )
        .bind(token_hash)
        .bind(max_attempts)
        .bind(now_millis())
        .execute(&self.pool)
        .await?;
        if done.rows_affected() != 1 {
            return Err(DbError::NotFound);
        }
        self.mfa_login_user(token_hash).await
    }

    pub async fn delete_mfa_login(&self, token_hash: &str) -> DbResult<()> {
        query!(self, "DELETE FROM molcajete_mfa_login WHERE token_hash = ?")
            .bind(token_hash)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Whether some user's TOTP secret is stored encrypted.
    pub(super) async fn has_sealed_totp(&self) -> DbResult<bool> {
        let row = query!(
            self,
            "SELECT COUNT(*) AS n FROM molcajete_user \
             WHERE totp_secret IS NOT NULL OR totp_pending_secret IS NOT NULL"
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get::<i64, _>("n")? > 0)
    }

    /// Re-encrypts every TOTP secret not under the current key with it, in
    /// one transaction; returns how many.
    pub(super) async fn rotate_totp_secrets(&self) -> DbResult<usize> {
        let keys = self.secrets()?;
        let mut tx = self.pool.begin().await?;
        let rows = query!(
            self,
            "SELECT user_id, totp_secret, totp_pending_secret FROM molcajete_user \
             WHERE totp_secret IS NOT NULL OR totp_pending_secret IS NOT NULL"
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut changed = 0;
        for row in &rows {
            let user_id: String = row.try_get("user_id")?;
            for column in ["totp_secret", "totp_pending_secret"] {
                let Some(sealed) = row.try_get::<Option<String>, _>(column)? else {
                    continue;
                };
                if secrets::key_id(&sealed) == Some(keys.current_id()) {
                    continue;
                }
                let resealed = keys.seal_user(&user_id, &keys.open_user(&user_id, &sealed)?);
                let sql = format!("UPDATE molcajete_user SET {column} = ? WHERE user_id = ?");
                query!(self, &sql)
                    .bind(resealed)
                    .bind(&user_id)
                    .execute(&mut *tx)
                    .await?;
                changed += 1;
            }
        }
        tx.commit().await?;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::every_backend;
    use super::super::{GroupUpdate, NewUser, Role};
    use super::*;

    async fn user(db: &Database, name: &str) -> String {
        db.create_user(NewUser {
            username: name,
            password_hash: "h",
            role: Role::User,
            disabled: false,
        })
        .await
        .unwrap()
        .id
    }

    #[tokio::test]
    async fn sets_up_uses_and_resets_totp() {
        for (db, _dir) in every_backend().await {
            let name = db.dialect().name();
            let id = user(&db, "t").await;
            assert_eq!(db.totp(&id).await.unwrap(), Totp::default(), "{name}");
            assert!(!db.user(&id).await.unwrap().totp_enabled, "{name}");
            assert!(matches!(
                db.confirm_totp(&id, 1, &[]).await,
                Err(DbError::NotFound)
            ));

            db.set_pending_totp(&id, "FIRST").await.unwrap();
            db.set_pending_totp(&id, "SECOND").await.unwrap();
            let pending = db.totp(&id).await.unwrap();
            assert_eq!(pending.pending_secret.as_deref(), Some("SECOND"), "{name}");
            assert_eq!(pending.secret, None, "{name}");

            let hashes = vec!["h1".to_owned(), "h2".to_owned()];
            db.confirm_totp(&id, 100, &hashes).await.unwrap();
            let totp = db.totp(&id).await.unwrap();
            assert_eq!(totp.secret.as_deref(), Some("SECOND"), "{name}");
            assert_eq!(totp.pending_secret, None, "{name}");
            assert_eq!(totp.last_step, Some(100), "{name}");
            assert!(db.user(&id).await.unwrap().totp_enabled, "{name}");
            // Confirming twice finds nothing to confirm.
            assert!(matches!(
                db.confirm_totp(&id, 101, &[]).await,
                Err(DbError::NotFound)
            ));

            // A step is taken once, and never an earlier one.
            assert!(!db.take_totp_step(&id, 100).await.unwrap(), "{name}");
            assert!(!db.take_totp_step(&id, 99).await.unwrap(), "{name}");
            assert!(db.take_totp_step(&id, 101).await.unwrap(), "{name}");
            assert!(!db.take_totp_step(&id, 101).await.unwrap(), "{name}");

            assert_eq!(db.count_recovery_codes(&id).await.unwrap(), 2, "{name}");
            assert!(db.take_recovery_code(&id, "h1").await.unwrap(), "{name}");
            assert!(!db.take_recovery_code(&id, "h1").await.unwrap(), "{name}");
            assert!(!db.take_recovery_code(&id, "nope").await.unwrap(), "{name}");
            db.replace_recovery_codes(&id, &["h3".to_owned()])
                .await
                .unwrap();
            assert!(!db.take_recovery_code(&id, "h2").await.unwrap(), "{name}");
            assert_eq!(db.count_recovery_codes(&id).await.unwrap(), 1, "{name}");

            db.create_mfa_login("pending", &id, 60_000).await.unwrap();
            db.reset_totp(&id).await.unwrap();
            assert_eq!(db.totp(&id).await.unwrap(), Totp::default(), "{name}");
            assert_eq!(db.count_recovery_codes(&id).await.unwrap(), 0, "{name}");
            assert!(db.mfa_login_user("pending").await.is_err(), "{name}");
            assert!(matches!(
                db.reset_totp("nobody").await,
                Err(DbError::NotFound)
            ));
        }
    }

    #[tokio::test]
    async fn wrong_codes_lock_out_for_a_while() {
        for (db, _dir) in every_backend().await {
            let name = db.dialect().name();
            let id = user(&db, "w").await;
            for _ in 0..2 {
                assert_eq!(db.totp_failed(&id, 3, 60_000).await.unwrap(), None);
            }
            let until = db.totp_failed(&id, 3, 60_000).await.unwrap().unwrap();
            assert!(until > now_millis(), "{name}");
            assert_eq!(db.totp(&id).await.unwrap().locked_until, Some(until));
            // The count starts afresh, and an accepted code clears it.
            assert_eq!(db.totp_failed(&id, 3, 60_000).await.unwrap(), None);
            assert!(db.take_totp_step(&id, 1).await.unwrap(), "{name}");
            for _ in 0..2 {
                assert_eq!(db.totp_failed(&id, 3, 60_000).await.unwrap(), None);
            }
        }
    }

    #[tokio::test]
    async fn pending_sign_ins_take_a_few_codes() {
        for (db, _dir) in every_backend().await {
            let name = db.dialect().name();
            let id = user(&db, "p").await;
            db.create_mfa_login("live", &id, 60_000).await.unwrap();
            db.create_mfa_login("expired", &id, -1).await.unwrap();
            assert_eq!(db.mfa_login_user("live").await.unwrap(), id, "{name}");
            assert!(db.mfa_login_user("expired").await.is_err(), "{name}");
            assert!(db.take_mfa_attempt("expired", 5).await.is_err(), "{name}");
            for _ in 0..2 {
                assert_eq!(db.take_mfa_attempt("live", 2).await.unwrap(), id);
            }
            assert!(matches!(
                db.take_mfa_attempt("live", 2).await,
                Err(DbError::NotFound)
            ));
            db.delete_mfa_login("live").await.unwrap();
            assert!(db.mfa_login_user("live").await.is_err(), "{name}");
        }
    }

    #[tokio::test]
    async fn groups_can_require_it() {
        for (db, _dir) in every_backend().await {
            let name = db.dialect().name();
            let id = user(&db, "g").await;
            let group = db.create_group("ops", Role::User).await.unwrap();
            assert!(!group.mfa_required, "{name}");
            db.set_group_members(&group.id, std::slice::from_ref(&id))
                .await
                .unwrap();
            assert!(!db.group_requires_mfa(&id).await.unwrap(), "{name}");
            let update = GroupUpdate {
                mfa_required: Some(true),
                ..Default::default()
            };
            let group = db.update_group(&group.id, update).await.unwrap();
            assert!(group.mfa_required, "{name}");
            assert!(db.group_requires_mfa(&id).await.unwrap(), "{name}");
            // Renaming keeps it.
            let rename = GroupUpdate {
                name: Some("ops2"),
                ..Default::default()
            };
            assert!(
                db.update_group(&group.id, rename)
                    .await
                    .unwrap()
                    .mfa_required
            );
        }
    }

    #[tokio::test]
    async fn rotating_the_key_reencrypts_totp_secrets() {
        use crate::secrets::SecretKeys;
        use crate::secrets::tests::{KEY_A, KEY_B};
        for (db, _dir) in every_backend().await {
            let name = db.dialect().name();
            let id = user(&db, "r").await;
            assert!(!db.has_sealed_secrets().await.unwrap(), "{name}");
            db.set_pending_totp(&id, "SECRET").await.unwrap();
            db.confirm_totp(&id, 1, &[]).await.unwrap();
            db.set_pending_totp(&id, "NEXT").await.unwrap();
            assert!(db.has_sealed_secrets().await.unwrap(), "{name}");

            let rotated = db
                .clone()
                .with_secrets(SecretKeys::from_base64(KEY_B, &[KEY_A]).unwrap());
            assert_eq!(rotated.rotate_secrets().await.unwrap(), 2, "{name}");
            assert_eq!(rotated.rotate_secrets().await.unwrap(), 0, "{name}");
            let only_b = db
                .clone()
                .with_secrets(SecretKeys::from_base64(KEY_B, &[]).unwrap());
            let totp = only_b.totp(&id).await.unwrap();
            assert_eq!(totp.secret.as_deref(), Some("SECRET"), "{name}");
            assert_eq!(totp.pending_secret.as_deref(), Some("NEXT"), "{name}");
        }
    }
}
