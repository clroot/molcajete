//! `molcajete_webauthn_credential` and `molcajete_webauthn_ceremony`:
//! users' passkeys and security keys, and registrations and sign-ins in
//! progress (see `webauthn.rs`).

use serde::Serialize;
use sqlx::Row as _;

use super::{Database, DbError, DbResult, now_millis, query};

/// A stored credential, as listed to its user and administrators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Passkey {
    /// The credential id, base64url.
    pub id: String,
    pub user_id: String,
    /// The host it was registered for; it works only there.
    pub rp_id: String,
    pub name: String,
    #[serde(skip)]
    pub record: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

impl Passkey {
    fn from_row(row: &sqlx::any::AnyRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("credential_id")?,
            user_id: row.try_get("user_id")?,
            rp_id: row.try_get("rp_id")?,
            name: row.try_get("name")?,
            record: row.try_get("passkey")?,
            created_at: row.try_get("created_at")?,
            last_used_at: row.try_get("last_used_at")?,
        })
    }
}

const COLUMNS: &str = "credential_id, user_id, rp_id, name, passkey, created_at, last_used_at";

/// A ceremony taken from the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ceremony {
    pub user_id: Option<String>,
    pub kind: String,
    pub rp_id: String,
    pub state: String,
}

impl Database {
    /// The user's credentials, for every RP id or one.
    pub async fn passkeys(&self, user_id: &str, rp_id: Option<&str>) -> DbResult<Vec<Passkey>> {
        let rows = match rp_id {
            Some(rp_id) => {
                let sql = format!(
                    "SELECT {COLUMNS} FROM molcajete_webauthn_credential \
                     WHERE user_id = ? AND rp_id = ? ORDER BY created_at"
                );
                query!(self, &sql)
                    .bind(user_id)
                    .bind(rp_id)
                    .fetch_all(&self.pool)
                    .await?
            }
            None => {
                let sql = format!(
                    "SELECT {COLUMNS} FROM molcajete_webauthn_credential \
                     WHERE user_id = ? ORDER BY created_at"
                );
                query!(self, &sql)
                    .bind(user_id)
                    .fetch_all(&self.pool)
                    .await?
            }
        };
        Ok(rows
            .iter()
            .map(Passkey::from_row)
            .collect::<Result<_, _>>()?)
    }

    pub async fn passkey(&self, credential_id: &str) -> DbResult<Passkey> {
        let sql =
            format!("SELECT {COLUMNS} FROM molcajete_webauthn_credential WHERE credential_id = ?");
        let row = query!(self, &sql)
            .bind(credential_id)
            .fetch_one(&self.pool)
            .await
            .map_err(DbError::from_sqlx)?;
        Ok(Passkey::from_row(&row)?)
    }

    pub async fn count_passkeys(&self, user_id: &str) -> DbResult<i64> {
        let row = query!(
            self,
            "SELECT COUNT(*) AS n FROM molcajete_webauthn_credential WHERE user_id = ?"
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get("n")?)
    }

    /// Stores a new credential; [`DbError::Conflict`] when its id is
    /// registered already.
    pub async fn add_passkey(&self, passkey: &Passkey) -> DbResult<()> {
        query!(
            self,
            "INSERT INTO molcajete_webauthn_credential \
             (credential_id, user_id, rp_id, name, passkey, created_at) VALUES (?, ?, ?, ?, ?, ?)"
        )
        .bind(&passkey.id)
        .bind(&passkey.user_id)
        .bind(&passkey.rp_id)
        .bind(&passkey.name)
        .bind(&passkey.record)
        .bind(passkey.created_at)
        .execute(&self.pool)
        .await
        .map_err(DbError::from_sqlx)?;
        Ok(())
    }

    /// Records a use, with the record updated for its new counter.
    pub async fn touch_passkey(&self, credential_id: &str, record: Option<&str>) -> DbResult<()> {
        match record {
            Some(record) => {
                query!(
                    self,
                    "UPDATE molcajete_webauthn_credential SET last_used_at = ?, passkey = ? \
                     WHERE credential_id = ?"
                )
                .bind(now_millis())
                .bind(record)
                .bind(credential_id)
                .execute(&self.pool)
                .await?
            }
            None => {
                query!(
                    self,
                    "UPDATE molcajete_webauthn_credential SET last_used_at = ? \
                     WHERE credential_id = ?"
                )
                .bind(now_millis())
                .bind(credential_id)
                .execute(&self.pool)
                .await?
            }
        };
        Ok(())
    }

    /// Removes one of the user's credentials; false when they have none
    /// with that id.
    pub async fn remove_passkey(&self, user_id: &str, credential_id: &str) -> DbResult<bool> {
        let done = query!(
            self,
            "DELETE FROM molcajete_webauthn_credential WHERE user_id = ? AND credential_id = ?"
        )
        .bind(user_id)
        .bind(credential_id)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn remove_all_passkeys(&self, user_id: &str) -> DbResult<()> {
        query!(
            self,
            "DELETE FROM molcajete_webauthn_credential WHERE user_id = ?"
        )
        .bind(user_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Remembers a ceremony, keyed by the hash of the id the browser gets.
    pub async fn create_ceremony(
        &self,
        hash: &str,
        ceremony: &Ceremony,
        ttl_ms: i64,
    ) -> DbResult<()> {
        let now = now_millis();
        query!(
            self,
            "DELETE FROM molcajete_webauthn_ceremony WHERE expires_at <= ?"
        )
        .bind(now)
        .execute(&self.pool)
        .await?;
        query!(
            self,
            "INSERT INTO molcajete_webauthn_ceremony \
             (ceremony_hash, user_id, kind, rp_id, state, created_at, expires_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?)"
        )
        .bind(hash)
        .bind(ceremony.user_id.as_deref())
        .bind(&ceremony.kind)
        .bind(&ceremony.rp_id)
        .bind(&ceremony.state)
        .bind(now)
        .bind(now.saturating_add(ttl_ms))
        .execute(&self.pool)
        .await
        .map_err(DbError::from_sqlx)?;
        Ok(())
    }

    /// Removes and returns an unexpired ceremony; a second call finds
    /// nothing.
    pub async fn take_ceremony(&self, hash: &str) -> DbResult<Ceremony> {
        let row = query!(
            self,
            "SELECT user_id, kind, rp_id, state, expires_at FROM molcajete_webauthn_ceremony \
             WHERE ceremony_hash = ?"
        )
        .bind(hash)
        .fetch_one(&self.pool)
        .await
        .map_err(DbError::from_sqlx)?;
        let deleted = query!(
            self,
            "DELETE FROM molcajete_webauthn_ceremony WHERE ceremony_hash = ?"
        )
        .bind(hash)
        .execute(&self.pool)
        .await?;
        let expires_at: i64 = row.try_get("expires_at")?;
        if deleted.rows_affected() != 1 || expires_at <= now_millis() {
            return Err(DbError::NotFound);
        }
        Ok(Ceremony {
            user_id: row.try_get("user_id")?,
            kind: row.try_get("kind")?,
            rp_id: row.try_get("rp_id")?,
            state: row.try_get("state")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::every_backend;
    use super::super::{NewUser, Role};
    use super::*;

    #[tokio::test]
    async fn passkeys_and_ceremonies() {
        for (db, _dir) in every_backend().await {
            let name = db.dialect().name();
            let user = db
                .create_user(NewUser {
                    username: "p",
                    password_hash: "h",
                    role: Role::User,
                    disabled: false,
                })
                .await
                .unwrap();
            let passkey = |id: &str, rp_id: &str| Passkey {
                id: id.into(),
                user_id: user.id.clone(),
                rp_id: rp_id.into(),
                name: format!("key {id}"),
                record: "{}".into(),
                created_at: now_millis(),
                last_used_at: None,
            };
            db.add_passkey(&passkey("a", "one.test")).await.unwrap();
            db.add_passkey(&passkey("b", "two.test")).await.unwrap();
            assert!(matches!(
                db.add_passkey(&passkey("a", "one.test")).await,
                Err(DbError::Conflict)
            ));
            assert_eq!(db.count_passkeys(&user.id).await.unwrap(), 2, "{name}");
            assert_eq!(db.user(&user.id).await.unwrap().passkey_count, 2, "{name}");
            let one = db.passkeys(&user.id, Some("one.test")).await.unwrap();
            assert_eq!(one.len(), 1, "{name}");
            db.touch_passkey("a", Some("{\"counter\":1}"))
                .await
                .unwrap();
            let a = db.passkey("a").await.unwrap();
            assert!(a.last_used_at.is_some(), "{name}");
            assert_eq!(a.record, "{\"counter\":1}", "{name}");
            assert!(db.remove_passkey(&user.id, "a").await.unwrap(), "{name}");
            assert!(!db.remove_passkey(&user.id, "a").await.unwrap(), "{name}");
            // A reset of two-step sign-in removes the rest.
            db.reset_totp(&user.id).await.unwrap();
            assert_eq!(db.count_passkeys(&user.id).await.unwrap(), 0, "{name}");

            let ceremony = Ceremony {
                user_id: Some(user.id.clone()),
                kind: "register".into(),
                rp_id: "one.test".into(),
                state: "{}".into(),
            };
            db.create_ceremony("live", &ceremony, 60_000).await.unwrap();
            db.create_ceremony("expired", &ceremony, -1).await.unwrap();
            assert_eq!(db.take_ceremony("live").await.unwrap(), ceremony, "{name}");
            assert!(db.take_ceremony("live").await.is_err(), "{name}");
            assert!(db.take_ceremony("expired").await.is_err(), "{name}");
            let anonymous = Ceremony {
                user_id: None,
                ..ceremony
            };
            db.create_ceremony("anon", &anonymous, 60_000)
                .await
                .unwrap();
            assert_eq!(
                db.take_ceremony("anon").await.unwrap().user_id,
                None,
                "{name}"
            );
        }
    }
}
