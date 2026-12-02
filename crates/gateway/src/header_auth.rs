//! Users named by an authenticating reverse proxy (`[header_auth]`):
//! oauth2-proxy, Authelia, Authentik's proxy outpost, Pomerium, …
//!
//! The proxy signs the user in and forwards each request with the username
//! in `user_header` (and their groups in `groups_header`). The gateway
//! believes these headers only when the request's TCP peer is one of
//! `[header_auth] trusted_proxies`; from anyone else they are ignored.
//!
//! Every request is authenticated this way, the WebSocket tunnel included:
//! there is no session cookie, so signing out at the proxy signs out here
//! at once, and the header wins over a cookie. Creating or linking the
//! user and applying their groups ([`crate::directory`], issuer `header`,
//! the username as subject: the header carries no stable id) happen when
//! a user is first seen, after `sync_interval_secs`, or when their groups
//! header changes; the users seen are remembered in memory, per replica.
//! A user seen anew, or again after a session lifetime, is recorded as
//! `login.success` with `source` `header`.
//!
//! Two-step sign-in does not apply: as with single sign-on, the proxy is
//! responsible for it.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, StatusCode};
use tracing::warn;

use crate::AppState;
use crate::api::{ApiError, validate_username};
use crate::audit::{self, Entry, action};
use crate::auth::ClientAddress;
use crate::config::HeaderAuthConfig;
use crate::db::{DbError, User};
use crate::directory::{self, Account, SignInError};
use crate::proxy;

/// The issuer of proxy accounts in `molcajete_user_identity`.
pub const ISSUER: &str = "header";

/// What is remembered about a user the proxy named.
#[derive(Debug, Clone)]
struct Seen {
    user_id: String,
    /// The groups header as it was, to notice a change.
    groups: Option<String>,
    synced: Instant,
    signed_in: Instant,
}

pub struct HeaderAuth {
    pub config: HeaderAuthConfig,
    seen: Mutex<HashMap<String, Seen>>,
}

impl HeaderAuth {
    pub fn new(config: HeaderAuthConfig) -> Self {
        Self {
            config,
            seen: Mutex::new(HashMap::new()),
        }
    }

    fn header<'a>(&self, headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }

    /// The username the proxy gave, when the request comes from one of the
    /// trusted proxies and has the header.
    pub fn username<'a>(
        &self,
        headers: &'a HeaderMap,
        peer: Option<SocketAddr>,
    ) -> Option<&'a str> {
        let peer = peer?.ip().to_canonical();
        if !self
            .config
            .trusted_proxies
            .iter()
            .any(|net| net.contains(&peer))
        {
            return None;
        }
        self.header(headers, &self.config.user_header)
    }

    fn groups(&self, raw: Option<&str>) -> Vec<String> {
        let Some(raw) = raw else {
            return Vec::new();
        };
        let mut groups: Vec<String> = raw
            .split(self.config.groups_separator.as_str())
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(str::to_owned)
            .collect();
        groups.sort();
        groups.dedup();
        groups
    }

    /// The user of a request the proxy vouches for; `None` when the request
    /// is not one (then the session cookie applies).
    pub async fn user(
        &self,
        state: &AppState,
        headers: &HeaderMap,
        peer: Option<SocketAddr>,
    ) -> Option<Result<User, ApiError>> {
        let username = self.username(headers, peer)?;
        Some(self.resolve(state, headers, peer, username).await)
    }

    async fn resolve(
        &self,
        state: &AppState,
        headers: &HeaderMap,
        peer: Option<SocketAddr>,
        username: &str,
    ) -> Result<User, ApiError> {
        let groups_raw = self
            .config
            .groups_header
            .as_deref()
            .and_then(|name| self.header(headers, name))
            .map(str::to_owned);
        let interval = Duration::from_secs(self.config.sync_interval_secs);
        let session = Duration::from_secs(state.config.auth.session_ttl_hours.max(1) * 3600);
        let seen = self.seen.lock().unwrap().get(username).cloned();

        // Seen recently with the same groups: only check the user is still
        // there and enabled.
        if let Some(seen) = &seen
            && seen.groups == groups_raw
            && seen.synced.elapsed() < interval
        {
            match state.db.user(&seen.user_id).await {
                Ok(user) if user.disabled => return Err(refused("disabled", username)),
                Ok(user) => return Ok(user),
                Err(DbError::NotFound) => {}
                Err(err) => return Err(err.into()),
            }
        }

        if validate_username(username).is_err() {
            return Err(refused("invalid_username", username));
        }
        let address = ClientAddress(
            proxy::resolve(headers, peer, &state.config.server.trusted_proxies).display,
        );
        let groups = self.groups(groups_raw.as_deref());
        let account = Account {
            issuer: ISSUER,
            subject: username,
            username,
            groups: &groups,
        };
        let mapping = self.config.mapping();
        let user =
            match directory::sign_in(&state.db, &mapping, &directory::HEADER, &account, &address)
                .await
            {
                Ok(user) => user,
                Err(SignInError::Db(err)) => return Err(err.into()),
                Err(SignInError::Disabled) => return Err(refused("disabled", username)),
                Err(SignInError::NotAllowed(_)) => return Err(refused("not_allowed", username)),
                Err(SignInError::UsernameTaken(_)) => {
                    return Err(refused("username_taken", username));
                }
            };
        // The proxy's groups may have taken connections away.
        crate::sessions::policy::enforce(state, &user, &address).await;

        let now = Instant::now();
        let first = seen
            .as_ref()
            .is_none_or(|s| s.user_id != user.id || s.signed_in.elapsed() >= session);
        let signed_in = match &seen {
            Some(s) if !first => s.signed_in,
            _ => now,
        };
        self.seen.lock().unwrap().insert(
            username.to_owned(),
            Seen {
                user_id: user.id.clone(),
                groups: groups_raw,
                synced: now,
                signed_in,
            },
        );
        if first {
            state.db.record_login(&user.id).await?;
            let entry = Entry::new(action::LOGIN_SUCCESS)
                .by(&user)
                .from(&address)
                .detail("source", ISSUER);
            audit::record(&state.db, entry).await;
        }
        Ok(user)
    }
}

/// A user the proxy named but who cannot use the gateway: `403` with the
/// reason counted in `molcajete_gateway_header_auth_refusals_total`.
fn refused(reason: &'static str, username: &str) -> ApiError {
    metrics::counter!("molcajete_gateway_header_auth_refusals_total", "reason" => reason)
        .increment(1);
    warn!(username, reason, "the proxy's user cannot sign in here");
    let message = match reason {
        "disabled" => "Your account is disabled.",
        "not_allowed" => "There is no account for you here. Ask an administrator to create one.",
        _ => "Your account cannot be used here. Ask an administrator.",
    };
    ApiError::new(StatusCode::FORBIDDEN, message)
}
