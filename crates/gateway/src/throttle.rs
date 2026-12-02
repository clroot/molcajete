//! Throttling of password sign-ins (`[auth.throttle]`).
//!
//! Failed sign-ins are counted in sliding windows, in memory (so per
//! gateway replica, and forgotten on restart), or with `store =
//! "database"` in the database, shared by every replica and kept over
//! restarts (`db/throttle.rs`); the rules are the same:
//!
//! - **per client address** (an IPv6 address counts as its /64): more than
//!   `address_failures` within `address_window_secs` and that address gets
//!   `429` for any username;
//! - **per username**, from any address: more than `username_failures`
//!   within `username_window_secs` and that username gets `429`, which
//!   stops a guess spread over many addresses. So that an attacker cannot
//!   lock a user out everywhere, addresses the user signed in from within
//!   `known_address_days` are exempt from this limit (not from the
//!   address limit).
//!
//! A refused attempt is answered before the database or Argon2 is touched,
//! and does not count as a failure: once the window has passed the guesses
//! start again, as do the user's. A successful sign-in forgets that
//! address's failures for that username only, so signing in to one's own
//! account does not clear guesses at another.
//!
//! Argon2 verifications run at most `max_concurrent_verifications` at a
//! time, so a burst of sign-ins cannot take every CPU from the tunnels.
//!
//! Memory: each failure is kept until its window ends. The address limit
//! and the cost of Argon2 bound how fast failures can be added. In the
//! database, expired rows are deleted at most once a minute per replica.
//! A database error lets the sign-in go on, with a warning: it needs the
//! database anyway.
//!
//! Administrators list the lockouts in force and clear them
//! ([`LoginThrottle::lockouts`], [`LoginThrottle::clear`]): everyone's with
//! the database, the replica's own in memory.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tokio::sync::Semaphore;
use tracing::warn;

use serde::Serialize;

use crate::AppState;
use crate::audit::{self, Entry, action};
use crate::auth::{self, ClientAddress};
use crate::config::{ThrottleConfig, ThrottleStore};
use crate::db::{Database, DbError, FailureKey, now_millis};

const SWEEP_INTERVAL: Duration = Duration::from_secs(60);
/// `Retry-After` when every verification slot stayed busy.
const BUSY_RETRY_AFTER: Duration = Duration::from_secs(5);

/// Why a sign-in was not attempted; the `reason` of
/// `molcajete_gateway_logins_throttled_total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Too many failures from the client's address.
    Address,
    /// Too many failures for the username.
    Username,
    /// Every verification slot stayed busy.
    Busy,
    /// Too many wrong TOTP codes in a row for the user (counted in the
    /// database, so for every replica; see `mfa.rs`).
    Code,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Address => "address",
            Self::Username => "username",
            Self::Busy => "busy",
            Self::Code => "code",
        }
    }
}

/// A refused sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Throttled {
    pub reason: Reason,
    pub retry_after: Duration,
    /// The first refusal of this lockout (audited once).
    pub started: bool,
}

impl Throttled {
    fn retry_after_secs(&self) -> u64 {
        self.retry_after.as_secs_f64().ceil().max(1.0) as u64
    }
}

impl IntoResponse for Throttled {
    fn into_response(self) -> Response {
        let secs = self.retry_after_secs();
        let (status, message) = match self.reason {
            Reason::Busy => (
                StatusCode::SERVICE_UNAVAILABLE,
                "The server is busy. Try again in a moment.".to_owned(),
            ),
            // The same answer for both, so that it does not tell whether
            // the username exists or is under attack.
            Reason::Address | Reason::Username | Reason::Code => (
                StatusCode::TOO_MANY_REQUESTS,
                format!(
                    "Too many failed sign-ins. Try again in {}.",
                    human_duration(secs)
                ),
            ),
        };
        let mut response = (status, Json(serde_json::json!({ "error": message }))).into_response();
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from(secs));
        response
    }
}

fn human_duration(secs: u64) -> String {
    match secs {
        0..=1 => "a second".to_owned(),
        2..=59 => format!("{secs} seconds"),
        60..=119 => "a minute".to_owned(),
        _ => format!("{} minutes", secs.div_ceil(60)),
    }
}

/// The failed sign-in counters and the verification slots; one per
/// gateway, in [`AppState`].
pub struct LoginThrottle {
    config: ThrottleConfig,
    counters: Mutex<Counters>,
    /// With `store = "database"`: where the counters are instead.
    db: Option<Database>,
    last_db_sweep: Mutex<Option<Instant>>,
    verifications: Semaphore,
    /// The time, when a test has stopped the clock.
    frozen: Mutex<Option<Instant>>,
    /// An instant and the Unix milliseconds it was, to tell the database
    /// times by this throttle's clock.
    epoch: (Instant, i64),
}

#[derive(Default)]
struct Counters {
    /// Failures from an address, oldest first, with the username tried.
    by_address: HashMap<IpAddr, VecDeque<(Instant, String)>>,
    /// Failures for a username, oldest first, with the address.
    by_username: HashMap<String, VecDeque<(Instant, Option<IpAddr>)>>,
    /// When a user last signed in from an address.
    known: HashMap<(String, IpAddr), Instant>,
    /// Until when an address or username is refused, to tell when a
    /// lockout starts.
    lockouts: HashMap<Lock, Instant>,
    last_sweep: Option<Instant>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Lock {
    Address(IpAddr),
    Username(String),
}

/// A lockout in force, as administrators see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lockout {
    /// `address` or `username`.
    pub kind: &'static str,
    /// The address (an IPv6 address as its /64) or the username (trimmed,
    /// in lower case).
    pub key: String,
    /// Unix milliseconds.
    pub until: i64,
}

/// What [`LoginThrottle::clear`] forgets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clear {
    Username(String),
    Address(IpAddr),
    All,
}

/// Usernames are compared trimmed and case-insensitively, so that `Admin`
/// and `admin ` share one budget whatever the database's collation.
pub fn username_key(username: &str) -> String {
    username
        .trim()
        .chars()
        .take(255)
        .collect::<String>()
        .to_lowercase()
}

/// An IPv6 client usually holds a whole /64.
pub fn address_key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let bits = u128::from(v6) & !((1u128 << 64) - 1);
            IpAddr::V6(Ipv6Addr::from(bits))
        }
        v4 => v4,
    }
}

/// Drops failures older than `window`.
fn prune<T>(failures: &mut VecDeque<(Instant, T)>, now: Instant, window: Duration) {
    while failures
        .front()
        .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= window)
    {
        failures.pop_front();
    }
}

/// How long until fewer than `limit` failures are within `window`, if
/// `limit` are now.
fn over_limit<T>(
    failures: &VecDeque<(Instant, T)>,
    limit: u32,
    now: Instant,
    window: Duration,
) -> Option<Duration> {
    let limit = limit as usize;
    if limit == 0 || failures.len() < limit {
        return None;
    }
    let (at, _) = &failures[failures.len() - limit];
    Some((*at + window).saturating_duration_since(now))
}

fn millis(duration: Duration) -> i64 {
    duration.as_millis().min(i64::MAX as u128) as i64
}

impl LoginThrottle {
    /// `db` is used when `config.store` is `database`.
    pub fn new(config: &ThrottleConfig, db: Option<Database>) -> Self {
        let slots = match config.max_concurrent_verifications {
            0 => std::thread::available_parallelism().map_or(4, |n| n.get()),
            n => n,
        };
        let db = db.filter(|_| config.store == ThrottleStore::Database);
        Self {
            config: config.clone(),
            counters: Mutex::default(),
            db,
            last_db_sweep: Mutex::default(),
            verifications: Semaphore::new(slots),
            frozen: Mutex::default(),
            epoch: (Instant::now(), now_millis()),
        }
    }

    /// Whether the counters are shared through the database.
    pub fn is_shared(&self) -> bool {
        self.db.is_some()
    }

    fn now(&self) -> Instant {
        self.frozen.lock().unwrap().unwrap_or_else(Instant::now)
    }

    /// Unix milliseconds by this throttle's clock.
    fn now_ms(&self) -> i64 {
        let (instant, ms) = self.epoch;
        ms.saturating_add(millis(self.now().saturating_duration_since(instant)))
    }

    /// Stops this throttle's clock (it only moves with [`Self::advance`]).
    #[cfg(test)]
    pub fn freeze(&self) {
        let now = self.now();
        *self.frozen.lock().unwrap() = Some(now);
    }

    /// Stops this throttle's clock `by` from now.
    #[cfg(test)]
    pub fn advance(&self, by: Duration) {
        let later = self.now() + by;
        *self.frozen.lock().unwrap() = Some(later);
    }

    fn address_window(&self) -> Duration {
        Duration::from_secs(self.config.address_window_secs)
    }

    fn username_window(&self) -> Duration {
        Duration::from_secs(self.config.username_window_secs)
    }

    fn known_for(&self) -> Duration {
        Duration::from_secs(self.config.known_address_days.saturating_mul(86_400))
    }

    /// Whether `username` may try to sign in from `ip` now.
    pub async fn check(&self, username: &str, ip: Option<IpAddr>) -> Result<(), Throttled> {
        let Some(db) = &self.db else {
            return self.check_memory(username, ip);
        };
        match self.check_database(db, username, ip).await {
            Ok(result) => result,
            // The sign-in goes on: it needs the database too, and fails
            // there if it is down.
            Err(err) => {
                warn!(%err, "checking failed sign-ins in the database");
                Ok(())
            }
        }
    }

    fn check_memory(&self, username: &str, ip: Option<IpAddr>) -> Result<(), Throttled> {
        let now = self.now();
        let mut counters = self.counters.lock().unwrap();
        self.sweep(&mut counters, now);
        let ip = ip.map(address_key);
        if let Some(ip) = ip
            && let Some(failures) = counters.by_address.get_mut(&ip)
        {
            let window = self.address_window();
            prune(failures, now, window);
            if let Some(wait) = over_limit(failures, self.config.address_failures, now, window) {
                return Err(counters.lockout(Lock::Address(ip), Reason::Address, wait, now));
            }
        }
        let name = username_key(username);
        let known = ip.is_some_and(|ip| {
            counters
                .known
                .get(&(name.clone(), ip))
                .is_some_and(|at| now.saturating_duration_since(*at) < self.known_for())
        });
        if !known && let Some(failures) = counters.by_username.get_mut(&name) {
            let window = self.username_window();
            prune(failures, now, window);
            if let Some(wait) = over_limit(failures, self.config.username_failures, now, window) {
                return Err(counters.lockout(Lock::Username(name), Reason::Username, wait, now));
            }
        }
        Ok(())
    }

    /// The database's answer: the newest `limit` failures within the
    /// window, a lockout when there are `limit`, and whether this replica
    /// is the first to refuse in it.
    async fn check_database(
        &self,
        db: &Database,
        username: &str,
        ip: Option<IpAddr>,
    ) -> Result<Result<(), Throttled>, DbError> {
        let now = self.now_ms();
        self.sweep_database(db, now).await?;
        let ip = ip.map(|ip| address_key(ip).to_string());
        let over = |failures: &[i64], limit: u32, window: Duration| {
            let limit = limit as usize;
            (limit > 0 && failures.len() >= limit)
                .then(|| failures[limit - 1] + millis(window) - now)
                .filter(|wait| *wait > 0)
        };
        if let Some(ip) = &ip {
            let window = self.address_window();
            let limit = self.config.address_failures;
            if limit > 0 {
                let failures = db
                    .recent_signin_failures(FailureKey::Address(ip), now - millis(window), limit)
                    .await?;
                if let Some(wait) = over(&failures, limit, window) {
                    let started = db
                        .start_signin_lockout("address", ip, now + wait, now)
                        .await?;
                    return Ok(Err(Throttled {
                        reason: Reason::Address,
                        retry_after: Duration::from_millis(wait as u64),
                        started,
                    }));
                }
            }
        }
        let name = username_key(username);
        let limit = self.config.username_failures;
        if limit == 0 {
            return Ok(Ok(()));
        }
        let known = match &ip {
            Some(ip) => {
                db.signin_known(&name, ip, now - millis(self.known_for()))
                    .await?
            }
            None => false,
        };
        if !known {
            let window = self.username_window();
            let failures = db
                .recent_signin_failures(FailureKey::Username(&name), now - millis(window), limit)
                .await?;
            if let Some(wait) = over(&failures, limit, window) {
                let started = db
                    .start_signin_lockout("username", &name, now + wait, now)
                    .await?;
                return Ok(Err(Throttled {
                    reason: Reason::Username,
                    retry_after: Duration::from_millis(wait as u64),
                    started,
                }));
            }
        }
        Ok(Ok(()))
    }

    /// Counts a refused sign-in.
    pub async fn failed(&self, username: &str, ip: Option<IpAddr>) {
        let name = username_key(username);
        let ip = ip.map(address_key);
        if let Some(db) = &self.db {
            let address = ip.map(|ip| ip.to_string());
            if let Err(err) = db
                .record_signin_failure(address.as_deref(), &name, self.now_ms())
                .await
            {
                warn!(%err, "recording a failed sign-in in the database");
            }
            return;
        }
        let now = self.now();
        let mut counters = self.counters.lock().unwrap();
        if let Some(ip) = ip {
            counters
                .by_address
                .entry(ip)
                .or_default()
                .push_back((now, name.clone()));
        }
        counters
            .by_username
            .entry(name)
            .or_default()
            .push_back((now, ip));
    }

    /// Forgets the address's failures for this username (only), and
    /// remembers the address as one the user signs in from.
    pub async fn succeeded(&self, username: &str, ip: Option<IpAddr>) {
        let Some(ip) = ip.map(address_key) else {
            return;
        };
        let name = username_key(username);
        if let Some(db) = &self.db {
            if let Err(err) = db
                .signin_succeeded(&name, &ip.to_string(), self.now_ms())
                .await
            {
                warn!(%err, "recording a sign-in in the database");
            }
            return;
        }
        let now = self.now();
        let mut counters = self.counters.lock().unwrap();
        if let Some(failures) = counters.by_address.get_mut(&ip) {
            failures.retain(|(_, tried)| *tried != name);
        }
        if let Some(failures) = counters.by_username.get_mut(&name) {
            failures.retain(|(_, from)| *from != Some(ip));
        }
        counters.known.insert((name, ip), now);
    }

    /// The lockouts in force: everyone's with the database, this replica's
    /// otherwise.
    pub async fn lockouts(&self) -> Result<Vec<Lockout>, DbError> {
        if let Some(db) = &self.db {
            let now = self.now_ms();
            return Ok(db
                .signin_lockouts(now)
                .await?
                .into_iter()
                .map(|l| Lockout {
                    kind: if l.kind == "address" {
                        "address"
                    } else {
                        "username"
                    },
                    key: l.key,
                    until: l.until,
                })
                .collect());
        }
        let now = self.now();
        let now_ms = self.now_ms();
        let counters = self.counters.lock().unwrap();
        let mut lockouts: Vec<Lockout> = counters
            .lockouts
            .iter()
            .filter(|(_, until)| **until > now)
            .map(|(lock, until)| {
                let (kind, key) = match lock {
                    Lock::Address(ip) => ("address", ip.to_string()),
                    Lock::Username(name) => ("username", name.clone()),
                };
                Lockout {
                    kind,
                    key,
                    until: now_ms + millis(until.saturating_duration_since(now)),
                }
            })
            .collect();
        lockouts.sort_by_key(|l| std::cmp::Reverse(l.until));
        Ok(lockouts)
    }

    /// Forgets the failures and lockout of a username, an address or
    /// everyone, so that they can sign in at once; how many failures.
    pub async fn clear(&self, what: &Clear) -> Result<u64, DbError> {
        if let Some(db) = &self.db {
            return match what {
                Clear::Username(name) => {
                    db.clear_signin_failures(FailureKey::Username(&username_key(name)))
                        .await
                }
                Clear::Address(ip) => {
                    db.clear_signin_failures(FailureKey::Address(&address_key(*ip).to_string()))
                        .await
                }
                Clear::All => db.clear_all_signin_failures().await,
            };
        }
        let mut counters = self.counters.lock().unwrap();
        let removed = match what {
            Clear::Username(name) => {
                let name = username_key(name);
                counters.lockouts.remove(&Lock::Username(name.clone()));
                counters.by_username.remove(&name).map_or(0, |f| f.len())
            }
            Clear::Address(ip) => {
                let ip = address_key(*ip);
                counters.lockouts.remove(&Lock::Address(ip));
                counters.by_address.remove(&ip).map_or(0, |f| f.len())
            }
            Clear::All => {
                counters.lockouts.clear();
                let n = counters.by_username.values().map(VecDeque::len).sum();
                counters.by_username.clear();
                counters.by_address.clear();
                n
            }
        };
        Ok(removed as u64)
    }

    /// Verifies a password in one of the verification slots; [`Reason::Busy`]
    /// when none frees up within `verification_wait_secs`.
    pub async fn verify(&self, password: String, hash: String) -> Result<bool, Throttled> {
        let wait = Duration::from_secs(self.config.verification_wait_secs);
        match tokio::time::timeout(wait, self.verifications.acquire()).await {
            Ok(Ok(_slot)) => Ok(auth::verify_password_blocking(password, hash).await),
            _ => Err(Throttled {
                reason: Reason::Busy,
                retry_after: BUSY_RETRY_AFTER,
                started: false,
            }),
        }
    }

    /// Drops what has expired, once a minute.
    fn sweep(&self, counters: &mut Counters, now: Instant) {
        if counters
            .last_sweep
            .is_some_and(|at| now.saturating_duration_since(at) < SWEEP_INTERVAL)
        {
            return;
        }
        counters.last_sweep = Some(now);
        let (address_window, username_window) = (self.address_window(), self.username_window());
        counters.by_address.retain(|_, failures| {
            prune(failures, now, address_window);
            !failures.is_empty()
        });
        counters.by_username.retain(|_, failures| {
            prune(failures, now, username_window);
            !failures.is_empty()
        });
        let known_for = self.known_for();
        counters
            .known
            .retain(|_, at| now.saturating_duration_since(*at) < known_for);
        counters.lockouts.retain(|_, until| *until > now);
    }

    /// Deletes from the database what has expired, at most once a minute
    /// per replica.
    async fn sweep_database(&self, db: &Database, now_ms: i64) -> Result<(), DbError> {
        let now = self.now();
        {
            let mut last = self.last_db_sweep.lock().unwrap();
            if last.is_some_and(|at| now.saturating_duration_since(at) < SWEEP_INTERVAL) {
                return Ok(());
            }
            *last = Some(now);
        }
        let window = self.address_window().max(self.username_window());
        db.sweep_signin_throttle(
            now_ms - millis(window),
            now_ms - millis(self.known_for()),
            now_ms,
        )
        .await
    }
}

impl Counters {
    fn lockout(&mut self, lock: Lock, reason: Reason, wait: Duration, now: Instant) -> Throttled {
        let until = now + wait;
        let started = self
            .lockouts
            .insert(lock, until)
            .is_none_or(|previous| previous <= now);
        Throttled {
            reason,
            retry_after: wait,
            started,
        }
    }
}

/// The response to a throttled sign-in for `username`: counted in
/// `molcajete_gateway_logins_throttled_total`, and logged and audited
/// (`login.throttled`) when a lockout starts.
pub async fn refuse(
    state: &AppState,
    username: &str,
    address: &ClientAddress,
    throttled: Throttled,
) -> Response {
    let reason = throttled.reason.as_str();
    metrics::counter!("molcajete_gateway_logins_throttled_total", "reason" => reason).increment(1);
    if throttled.started {
        let retry_after = throttled.retry_after_secs();
        warn!(
            reason,
            username,
            source = %address.0,
            retry_after,
            "too many failed sign-ins; refusing more for a while"
        );
        let entry = Entry::new(action::LOGIN_THROTTLED)
            .by_name(username.trim())
            .from(address)
            .detail("reason", reason)
            .detail("retryAfterSecs", retry_after);
        audit::record(&state.db, entry).await;
    }
    throttled.into_response()
}

/// `GET /api/throttle`: the lockouts in force, and whether they are every
/// replica's (`shared`) or this one's.
pub async fn list(
    axum::extract::State(state): axum::extract::State<std::sync::Arc<AppState>>,
    _: auth::AdminUser,
) -> Result<Json<serde_json::Value>, crate::api::ApiError> {
    let lockouts = state.throttle.lockouts().await?;
    Ok(Json(serde_json::json!({
        "shared": state.throttle.is_shared(),
        "lockouts": lockouts,
    })))
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearRequest {
    username: Option<String>,
    address: Option<String>,
    #[serde(default)]
    all: bool,
}

impl ClearRequest {
    fn target(&self) -> Result<Clear, crate::api::ApiError> {
        match (&self.username, &self.address, self.all) {
            (Some(name), None, false) if !name.trim().is_empty() => {
                Ok(Clear::Username(name.clone()))
            }
            (None, Some(address), false) => address
                .trim()
                .parse()
                .map(Clear::Address)
                .map_err(|_| crate::api::ApiError::bad_request("That is not an IP address.")),
            (None, None, true) => Ok(Clear::All),
            _ => Err(crate::api::ApiError::bad_request(
                "Give a username, an address, or all.",
            )),
        }
    }
}

/// Records a clearing in the audit log.
pub fn unlock_entry(what: &Clear, failures: u64) -> Entry {
    let (kind, key) = match what {
        Clear::Username(name) => ("username", username_key(name)),
        Clear::Address(ip) => ("address", address_key(*ip).to_string()),
        Clear::All => ("all", String::new()),
    };
    Entry::new(action::LOGIN_UNLOCK)
        .detail("kind", kind)
        .detail("key", key)
        .detail("failures", failures)
}

/// `POST /api/throttle/clear` `{username | address | all: true}`.
pub async fn clear(
    axum::extract::State(state): axum::extract::State<std::sync::Arc<AppState>>,
    auth::AdminUser(admin): auth::AdminUser,
    address: ClientAddress,
    Json(body): Json<ClearRequest>,
) -> Result<Json<serde_json::Value>, crate::api::ApiError> {
    let what = body.target()?;
    let failures = state.throttle.clear(&what).await?;
    let entry = unlock_entry(&what, failures).by(&admin).from(&address);
    audit::record(&state.db, entry).await;
    Ok(Json(serde_json::json!({ "failures": failures })))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One throttle per store, with its clock stopped: in memory, and in a
    /// database of every backend under test.
    async fn throttles(
        address_failures: u32,
        username_failures: u32,
    ) -> Vec<(LoginThrottle, Option<tempfile::TempDir>)> {
        let memory = ThrottleConfig {
            address_failures,
            username_failures,
            ..Default::default()
        };
        let database = ThrottleConfig {
            store: ThrottleStore::Database,
            ..memory.clone()
        };
        let mut all = vec![(LoginThrottle::new(&memory, None), None)];
        for (db, dir) in crate::db::tests::every_backend().await {
            all.push((LoginThrottle::new(&database, Some(db)), dir));
        }
        for (t, _) in &all {
            t.freeze();
        }
        all
    }

    fn ip(text: &str) -> Option<IpAddr> {
        Some(text.parse().unwrap())
    }

    fn store(t: &LoginThrottle) -> &'static str {
        if t.is_shared() { "database" } else { "memory" }
    }

    #[tokio::test]
    async fn sliding_window_per_address() {
        for (t, _dir) in throttles(3, 0).await {
            let name = store(&t);
            let a = ip("192.0.2.1");
            for _ in 0..3 {
                t.check("bob", a).await.unwrap();
                t.failed("bob", a).await;
                t.advance(Duration::from_secs(60));
            }
            let refused = t.check("alice", a).await.unwrap_err();
            assert_eq!(refused.reason, Reason::Address, "{name}");
            assert!(refused.started, "{name}");
            // The first failure leaves the window 300 s after it.
            assert_eq!(refused.retry_after, Duration::from_secs(120), "{name}");
            assert!(!t.check("bob", a).await.unwrap_err().started, "{name}");
            t.check("bob", ip("192.0.2.2")).await.unwrap();
            t.advance(Duration::from_secs(120));
            t.check("bob", a).await.unwrap();
            t.failed("bob", a).await;
            let again = t.check("bob", a).await.unwrap_err();
            assert!(again.started, "a new lockout ({name})");
            assert_eq!(again.retry_after, Duration::from_secs(60), "{name}");
        }
    }

    #[tokio::test]
    async fn ipv6_counts_per_64() {
        for (t, _dir) in throttles(1, 0).await {
            t.failed("bob", ip("2001:db8:1:2::1")).await;
            assert!(t.check("bob", ip("2001:db8:1:2:ffff::9")).await.is_err());
            t.check("bob", ip("2001:db8:1:3::1")).await.unwrap();
        }
    }

    #[tokio::test]
    async fn success_forgets_only_that_username() {
        for (t, _dir) in throttles(3, 0).await {
            let a = ip("192.0.2.1");
            t.failed("alice", a).await;
            t.failed("alice", a).await;
            t.failed("Bob", a).await;
            t.succeeded("bob ", a).await;
            t.check("x", a).await.unwrap();
            t.failed("alice", a).await;
            assert!(t.check("bob", a).await.is_err(), "{}", store(&t));
        }
    }

    #[tokio::test]
    async fn username_limit_spares_known_addresses() {
        for (t, _dir) in throttles(0, 3).await {
            let name = store(&t);
            let home = ip("198.51.100.1");
            t.check("bob", home).await.unwrap();
            t.succeeded("bob", home).await;
            for n in 0..3 {
                t.failed("bob", ip(&format!("203.0.113.{n}"))).await;
            }
            let refused = t.check("BOB", ip("203.0.113.200")).await.unwrap_err();
            assert_eq!(refused.reason, Reason::Username, "{name}");
            assert_eq!(refused.retry_after, Duration::from_secs(900), "{name}");
            t.check("bob", home).await.unwrap();
            t.check("alice", ip("203.0.113.200")).await.unwrap();
            t.advance(Duration::from_secs(31 * 86_400));
            assert!(
                t.check("bob", home).await.is_ok(),
                "the failures expired too"
            );
            for n in 0..3 {
                t.failed("bob", ip(&format!("203.0.113.{n}"))).await;
            }
            assert!(
                t.check("bob", home).await.is_err(),
                "no longer known ({name})"
            );
        }
    }

    #[tokio::test]
    async fn sweeps_expired_entries() {
        let t = LoginThrottle::new(
            &ThrottleConfig {
                address_failures: 5,
                username_failures: 5,
                ..Default::default()
            },
            None,
        );
        t.freeze();
        t.failed("bob", ip("192.0.2.1")).await;
        t.check("bob", ip("192.0.2.9")).await.unwrap();
        t.advance(Duration::from_secs(3600));
        t.check("x", None).await.unwrap();
        let counters = t.counters.lock().unwrap();
        assert!(counters.by_address.is_empty() && counters.by_username.is_empty());
    }

    #[tokio::test]
    async fn busy_verifications_wait_then_give_up() {
        let t = LoginThrottle::new(
            &ThrottleConfig {
                max_concurrent_verifications: 1,
                verification_wait_secs: 0,
                ..Default::default()
            },
            None,
        );
        let slot = t.verifications.acquire().await.unwrap();
        let refused = t
            .verify("x".into(), auth::dummy_hash().into())
            .await
            .unwrap_err();
        assert_eq!(refused.reason, Reason::Busy);
        drop(slot);
        assert_eq!(
            t.verify("x".into(), auth::dummy_hash().into()).await,
            Ok(false)
        );
    }

    #[test]
    fn messages() {
        assert_eq!(human_duration(1), "a second");
        assert_eq!(human_duration(42), "42 seconds");
        assert_eq!(human_duration(61), "a minute");
        assert_eq!(human_duration(299), "5 minutes");
    }
}
