//! Users named by an authenticating reverse proxy (`[header_auth]`):
//! oauth2-proxy, Authelia, Authentik's proxy outpost, Pomerium, Cloudflare
//! Access, …
//!
//! The proxy signs the user in and forwards each request saying who it is,
//! in one of two ways:
//!
//! - **A plain header** (`user_header`, and `groups_header`), believed only
//!   when the request's TCP peer is one of `trusted_proxies`; from anyone
//!   else it is ignored. The username is the account's subject (issuer
//!   `header`): the header carries no stable id.
//! - **A signed JWT** (`[header_auth.jwt]`), such as Cloudflare Access's
//!   `Cf-Access-Jwt-Assertion`: its signature is checked against the
//!   proxy's published keys (`jwks_url`, fetched again hourly and when an
//!   unknown key id shows up, at most once a minute), as are `iss`, `aud`
//!   and its expiry. The user is the token's `iss` and `sub`, named by
//!   `username_claim`. `trusted_proxies` is optional then; when given, the
//!   peer must be one of them too. A request with an invalid token gets
//!   `401`; one without the header falls back to the session cookie.
//!
//! Every request is authenticated this way, the WebSocket tunnel included:
//! there is no session cookie, so signing out at the proxy signs out here
//! at once, and the proxy wins over a cookie. Creating or linking the user
//! and applying their groups ([`crate::directory`]) happen when a user is
//! first seen, after `sync_interval_secs`, or when their name or groups
//! change;
//! the users seen are remembered in memory, per replica. A user seen anew,
//! or again after a session lifetime, is recorded as `login.success` with
//! `source` `header`.
//!
//! Two-step sign-in does not apply: as with single sign-on, the proxy is
//! responsible for it.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow};
use axum::http::{HeaderMap, StatusCode};
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use openidconnect::reqwest;
use serde_json::{Map, Value};
use tracing::warn;

use crate::AppState;
use crate::api::{ApiError, validate_username};
use crate::audit::{self, Entry, action};
use crate::auth::ClientAddress;
use crate::config::{HeaderAuthConfig, HeaderJwtConfig};
use crate::db::{DbError, User};
use crate::directory::{self, Account, SignInError};
use crate::{oidc, proxy};

/// The issuer of accounts named by a plain header in
/// `molcajete_user_identity`; JWT accounts use the token's `iss`.
pub const ISSUER: &str = "header";
/// How long the proxy's keys are used before they are fetched again.
const JWKS_TTL: Duration = Duration::from_secs(3600);
/// The least time between two fetches of the keys.
const JWKS_RETRY: Duration = Duration::from_secs(60);
/// Clock difference allowed for `exp` and `nbf`.
const LEEWAY_SECS: u64 = 60;

/// Who the proxy says the request is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Claimed {
    issuer: String,
    subject: String,
    username: String,
    groups: Vec<String>,
}

/// What is remembered about a user the proxy named.
#[derive(Debug, Clone)]
struct Seen {
    user_id: String,
    username: String,
    groups: Vec<String>,
    synced: Instant,
    signed_in: Instant,
}

pub struct HeaderAuth {
    pub config: HeaderAuthConfig,
    jwt: Option<Jwt>,
    seen: Mutex<HashMap<(String, String), Seen>>,
}

impl HeaderAuth {
    pub fn new(config: HeaderAuthConfig) -> anyhow::Result<Self> {
        let jwt = config.jwt.clone().map(Jwt::new).transpose()?;
        Ok(Self {
            config,
            jwt,
            seen: Mutex::new(HashMap::new()),
        })
    }

    fn header<'a>(&self, headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }

    /// Whether the proxy speaks for this request: it comes from a trusted
    /// proxy (any peer, with a JWT and no list) and carries the header.
    pub fn applies(&self, headers: &HeaderMap, peer: Option<SocketAddr>) -> bool {
        let proxies = &self.config.trusted_proxies;
        let trusted = match peer.map(|p| p.ip().to_canonical()) {
            Some(ip) => proxies.iter().any(|net| net.contains(&ip)),
            None => false,
        };
        let header = match &self.jwt {
            Some(jwt) => &jwt.config.header,
            None => &self.config.user_header,
        };
        (trusted || (proxies.is_empty() && self.jwt.is_some()))
            && self.header(headers, header).is_some()
    }

    fn groups_from(&self, raw: &str) -> Vec<String> {
        raw.split(self.config.groups_separator.as_str())
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Who the request is, from the JWT or the plain headers.
    async fn claimed(&self, headers: &HeaderMap) -> Result<Claimed, ApiError> {
        let mut claimed = match &self.jwt {
            Some(jwt) => {
                let token = self.header(headers, &jwt.config.header).unwrap_or_default();
                let claims = jwt.verify(token).await.map_err(|err| {
                    let reason = if err.is::<KeysUnavailable>() {
                        "keys_unavailable"
                    } else {
                        "invalid_token"
                    };
                    warn!(error = %format!("{err:#}"), "the proxy's token was refused");
                    refused(reason, "")
                })?;
                self.read_claims(&jwt.config, &claims)?
            }
            None => {
                let username = self
                    .header(headers, &self.config.user_header)
                    .unwrap_or_default();
                let groups = self
                    .config
                    .groups_header
                    .as_deref()
                    .and_then(|name| self.header(headers, name))
                    .map(|raw| self.groups_from(raw))
                    .unwrap_or_default();
                Claimed {
                    issuer: ISSUER.to_owned(),
                    subject: username.to_owned(),
                    username: username.to_owned(),
                    groups,
                }
            }
        };
        claimed.groups.sort();
        claimed.groups.dedup();
        Ok(claimed)
    }

    fn read_claims(
        &self,
        config: &HeaderJwtConfig,
        claims: &Map<String, Value>,
    ) -> Result<Claimed, ApiError> {
        let text = |name: &str| {
            oidc::claim(claims, name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        let (Some(issuer), Some(subject)) = (text("iss"), text("sub")) else {
            // Cloudflare's service tokens have an empty `sub`: not a person.
            return Err(refused("no_subject", ""));
        };
        let Some(username) = text(&config.username_claim) else {
            return Err(refused("no_username", &subject));
        };
        let groups = match config
            .groups_claim
            .as_deref()
            .and_then(|c| oidc::claim(claims, c))
        {
            Some(Value::String(raw)) => self.groups_from(raw),
            Some(value) => oidc::string_list(value),
            None => Vec::new(),
        };
        Ok(Claimed {
            issuer,
            subject,
            username,
            groups,
        })
    }

    /// The user of a request the proxy vouches for; `None` when the request
    /// is not one (then the session cookie applies).
    pub async fn user(
        &self,
        state: &AppState,
        headers: &HeaderMap,
        peer: Option<SocketAddr>,
    ) -> Option<Result<User, ApiError>> {
        if !self.applies(headers, peer) {
            return None;
        }
        Some(match self.claimed(headers).await {
            Ok(claimed) => self.resolve(state, headers, peer, claimed).await,
            Err(err) => Err(err),
        })
    }

    async fn resolve(
        &self,
        state: &AppState,
        headers: &HeaderMap,
        peer: Option<SocketAddr>,
        claimed: Claimed,
    ) -> Result<User, ApiError> {
        let username = claimed.username.as_str();
        let key = (claimed.issuer.clone(), claimed.subject.clone());
        let runtime = state.runtime();
        let interval = Duration::from_secs(self.config.sync_interval_secs);
        let session = Duration::from_secs(runtime.config.auth.session_ttl_hours.max(1) * 3600);
        let seen = self.seen.lock().unwrap().get(&key).cloned();

        // Seen recently with the same name and groups: only check the user
        // is still there and enabled.
        if let Some(seen) = &seen
            && seen.username == claimed.username
            && seen.groups == claimed.groups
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
            proxy::resolve(headers, peer, &runtime.config.server.trusted_proxies).display,
        );
        let account = Account {
            issuer: &claimed.issuer,
            subject: &claimed.subject,
            username,
            groups: &claimed.groups,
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
            key,
            Seen {
                user_id: user.id.clone(),
                username: claimed.username.clone(),
                groups: claimed.groups.clone(),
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

/// A request the proxy spoke for that cannot use the gateway, with the
/// reason counted in `molcajete_gateway_header_auth_refusals_total`:
/// `401` for a token that does not check out, `503` when the proxy's keys
/// cannot be fetched, `403` for a user who is not allowed in.
fn refused(reason: &'static str, username: &str) -> ApiError {
    metrics::counter!("molcajete_gateway_header_auth_refusals_total", "reason" => reason)
        .increment(1);
    warn!(username, reason, "the proxy's user cannot sign in here");
    let (status, message) = match reason {
        "invalid_token" | "no_subject" | "no_username" => (
            StatusCode::UNAUTHORIZED,
            "Your sign-in could not be verified. Reload the page to sign in again.",
        ),
        "keys_unavailable" => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Sign-in cannot be checked right now. Try again in a moment.",
        ),
        "disabled" => (StatusCode::FORBIDDEN, "Your account is disabled."),
        "not_allowed" => (
            StatusCode::FORBIDDEN,
            "There is no account for you here. Ask an administrator to create one.",
        ),
        _ => (
            StatusCode::FORBIDDEN,
            "Your account cannot be used here. Ask an administrator.",
        ),
    };
    ApiError::new(status, message)
}

/// The proxy's keys could not be fetched.
#[derive(Debug, thiserror::Error)]
#[error("fetching the proxy's keys: {0:#}")]
struct KeysUnavailable(anyhow::Error);

/// The keys of the proxy that signs the JWTs.
struct Jwt {
    config: HeaderJwtConfig,
    http: reqwest::Client,
    keys: tokio::sync::Mutex<Keys>,
}

#[derive(Default)]
struct Keys {
    by_id: HashMap<String, DecodingKey>,
    fetched: Option<Instant>,
}

impl Jwt {
    fn new(config: HeaderJwtConfig) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .context("making the HTTP client for header_auth.jwt")?;
        Ok(Self {
            config,
            http,
            keys: tokio::sync::Mutex::new(Keys::default()),
        })
    }

    async fn fetch(&self) -> anyhow::Result<HashMap<String, DecodingKey>> {
        let body = self
            .http
            .get(&self.config.jwks_url)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        let set: JwkSet = serde_json::from_slice(&body).context("reading the JWK set")?;
        let mut keys = HashMap::new();
        for jwk in &set.keys {
            let Some(id) = &jwk.common.key_id else {
                continue;
            };
            match DecodingKey::from_jwk(jwk) {
                Ok(key) => {
                    keys.insert(id.clone(), key);
                }
                Err(err) => warn!(kid = %id, %err, "header_auth.jwt: skipping a key"),
            }
        }
        if keys.is_empty() {
            return Err(anyhow!("{} has no usable key", self.config.jwks_url));
        }
        Ok(keys)
    }

    /// The key `kid`, fetching the keys when they are old or do not have
    /// it (at most once per [`JWKS_RETRY`]).
    async fn key(&self, kid: &str) -> anyhow::Result<DecodingKey> {
        let mut keys = self.keys.lock().await;
        let age = keys.fetched.map(|t| t.elapsed());
        let stale = age.is_none_or(|a| a >= JWKS_TTL);
        let missing = !keys.by_id.contains_key(kid);
        let may_fetch = age.is_none_or(|a| a >= JWKS_RETRY);
        if (stale || missing) && may_fetch {
            keys.fetched = Some(Instant::now());
            match self.fetch().await {
                Ok(fresh) => keys.by_id = fresh,
                // Old keys keep working while the proxy cannot be reached.
                Err(err) if !keys.by_id.is_empty() && !missing => {
                    warn!(error = %format!("{err:#}"), "header_auth.jwt: keeping the old keys");
                }
                Err(err) => return Err(KeysUnavailable(err).into()),
            }
        }
        keys.by_id
            .get(kid)
            .cloned()
            .ok_or_else(|| anyhow!("no key {kid:?} at {}", self.config.jwks_url))
    }

    /// The claims of a token whose signature, issuer, audience and expiry
    /// check out.
    async fn verify(&self, token: &str) -> anyhow::Result<Map<String, Value>> {
        let header = jsonwebtoken::decode_header(token).context("reading the token")?;
        // Only public-key algorithms: a shared secret would be the
        // public key itself.
        if !matches!(
            header.alg,
            Algorithm::RS256
                | Algorithm::RS384
                | Algorithm::RS512
                | Algorithm::PS256
                | Algorithm::PS384
                | Algorithm::PS512
                | Algorithm::ES256
                | Algorithm::ES384
                | Algorithm::EdDSA
        ) {
            return Err(anyhow!("algorithm {:?} is not accepted", header.alg));
        }
        let kid = header.kid.context("the token names no key")?;
        let key = self.key(&kid).await?;
        let mut validation = Validation::new(header.alg);
        validation.set_issuer(&[&self.config.issuer]);
        validation.set_audience(&[&self.config.audience]);
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
        validation.leeway = LEEWAY_SECS;
        let data = jsonwebtoken::decode::<Map<String, Value>>(token, &key, &validation)
            .context("checking the token")?;
        Ok(data.claims)
    }
}
