//! `molcajete_signin_failure`, `molcajete_signin_known` and
//! `molcajete_signin_lockout`: failed sign-ins shared by gateway replicas
//! (`[auth.throttle] store = "database"`, see `throttle.rs`). Times are
//! milliseconds.

use sqlx::Row as _;

use super::{Database, DbError, DbResult, query};

/// What a failure is counted against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKey<'a> {
    Address(&'a str),
    Username(&'a str),
}

impl FailureKey<'_> {
    fn column(self) -> &'static str {
        match self {
            Self::Address(_) => "address",
            Self::Username(_) => "username",
        }
    }

    fn value(&self) -> &str {
        match self {
            Self::Address(v) | Self::Username(v) => v,
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Self::Address(_) => "address",
            Self::Username(_) => "username",
        }
    }
}

/// An address or username being refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredLockout {
    pub kind: String,
    pub key: String,
    pub until: i64,
}

impl Database {
    pub async fn record_signin_failure(
        &self,
        address: Option<&str>,
        username: &str,
        at: i64,
    ) -> DbResult<()> {
        query!(
            self,
            "INSERT INTO molcajete_signin_failure (failure_id, address, username, failed_at) \
             VALUES (?, ?, ?, ?)"
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(address)
        .bind(username)
        .bind(at)
        .execute(&self.pool)
        .await
        .map_err(DbError::from_sqlx)?;
        Ok(())
    }

    /// The times of the newest `limit` failures for `key` after `since`,
    /// newest first.
    pub async fn recent_signin_failures(
        &self,
        key: FailureKey<'_>,
        since: i64,
        limit: u32,
    ) -> DbResult<Vec<i64>> {
        let sql = format!(
            "SELECT failed_at FROM molcajete_signin_failure \
             WHERE {} = ? AND failed_at > ? ORDER BY failed_at DESC LIMIT {}",
            key.column(),
            limit.max(1)
        );
        let rows = query!(self, &sql)
            .bind(key.value())
            .bind(since)
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| row.try_get("failed_at").map_err(DbError::from))
            .collect()
    }

    /// Whether the user signed in from `address` after `since`.
    pub async fn signin_known(&self, username: &str, address: &str, since: i64) -> DbResult<bool> {
        let row = query!(
            self,
            "SELECT COUNT(*) AS n FROM molcajete_signin_known \
             WHERE username = ? AND address = ? AND last_at > ?"
        )
        .bind(username)
        .bind(address)
        .bind(since)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get::<i64, _>("n")? > 0)
    }

    /// A successful sign-in: forgets the address's failures for this
    /// username (only), and remembers the address as the user's.
    pub async fn signin_succeeded(&self, username: &str, address: &str, at: i64) -> DbResult<()> {
        let mut tx = self.pool.begin().await?;
        query!(
            self,
            "DELETE FROM molcajete_signin_failure WHERE address = ? AND username = ?"
        )
        .bind(address)
        .bind(username)
        .execute(&mut *tx)
        .await?;
        let updated = query!(
            self,
            "UPDATE molcajete_signin_known SET last_at = ? WHERE username = ? AND address = ?"
        )
        .bind(at)
        .bind(username)
        .bind(address)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() == 0 {
            let inserted = query!(
                self,
                "INSERT INTO molcajete_signin_known (username, address, last_at) VALUES (?, ?, ?)"
            )
            .bind(username)
            .bind(address)
            .bind(at)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from_sqlx);
            // Another replica remembered it at the same moment.
            match inserted {
                Ok(_) | Err(DbError::Conflict) => {}
                Err(err) => return Err(err),
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Records that `kind`/`key` is refused until `until`; true when this
    /// starts a lockout (none was in force at `now`), whichever replica
    /// asks first.
    pub async fn start_signin_lockout(
        &self,
        kind: &str,
        key: &str,
        until: i64,
        now: i64,
    ) -> DbResult<bool> {
        let renewed = query!(
            self,
            "UPDATE molcajete_signin_lockout SET until_at = ? \
             WHERE lock_kind = ? AND lock_key = ? AND until_at > ?"
        )
        .bind(until)
        .bind(kind)
        .bind(key)
        .bind(now)
        .execute(&self.pool)
        .await?;
        if renewed.rows_affected() > 0 {
            return Ok(false);
        }
        // None in force: replace an expired one, or insert.
        let replaced = query!(
            self,
            "UPDATE molcajete_signin_lockout SET until_at = ? \
             WHERE lock_kind = ? AND lock_key = ? AND until_at <= ?"
        )
        .bind(until)
        .bind(kind)
        .bind(key)
        .bind(now)
        .execute(&self.pool)
        .await?;
        if replaced.rows_affected() > 0 {
            return Ok(true);
        }
        match query!(
            self,
            "INSERT INTO molcajete_signin_lockout (lock_kind, lock_key, until_at) VALUES (?, ?, ?)"
        )
        .bind(kind)
        .bind(key)
        .bind(until)
        .execute(&self.pool)
        .await
        .map_err(DbError::from_sqlx)
        {
            Ok(_) => Ok(true),
            // Another replica started it a moment ago.
            Err(DbError::Conflict) => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// Lockouts in force at `now`.
    pub async fn signin_lockouts(&self, now: i64) -> DbResult<Vec<StoredLockout>> {
        let rows = query!(
            self,
            "SELECT lock_kind, lock_key, until_at FROM molcajete_signin_lockout \
             WHERE until_at > ? ORDER BY until_at DESC"
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(StoredLockout {
                    kind: row.try_get("lock_kind")?,
                    key: row.try_get("lock_key")?,
                    until: row.try_get("until_at")?,
                })
            })
            .collect()
    }

    /// Forgets the failures and the lockout of `key`; how many failures.
    pub async fn clear_signin_failures(&self, key: FailureKey<'_>) -> DbResult<u64> {
        let mut tx = self.pool.begin().await?;
        let sql = format!(
            "DELETE FROM molcajete_signin_failure WHERE {} = ?",
            key.column()
        );
        let failures = query!(self, &sql)
            .bind(key.value())
            .execute(&mut *tx)
            .await?
            .rows_affected();
        query!(
            self,
            "DELETE FROM molcajete_signin_lockout WHERE lock_kind = ? AND lock_key = ?"
        )
        .bind(key.kind())
        .bind(key.value())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(failures)
    }

    /// Forgets every failure and lockout.
    pub async fn clear_all_signin_failures(&self) -> DbResult<u64> {
        let mut tx = self.pool.begin().await?;
        let failures = query!(self, "DELETE FROM molcajete_signin_failure")
            .execute(&mut *tx)
            .await?
            .rows_affected();
        query!(self, "DELETE FROM molcajete_signin_lockout")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(failures)
    }

    /// Deletes failures before `failures_before`, known addresses before
    /// `known_before` and lockouts over before `now`.
    pub async fn sweep_signin_throttle(
        &self,
        failures_before: i64,
        known_before: i64,
        now: i64,
    ) -> DbResult<()> {
        query!(
            self,
            "DELETE FROM molcajete_signin_failure WHERE failed_at <= ?"
        )
        .bind(failures_before)
        .execute(&self.pool)
        .await?;
        query!(
            self,
            "DELETE FROM molcajete_signin_known WHERE last_at <= ?"
        )
        .bind(known_before)
        .execute(&self.pool)
        .await?;
        query!(
            self,
            "DELETE FROM molcajete_signin_lockout WHERE until_at <= ?"
        )
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
