//! Passkeys and security keys (WebAuthn), through `webauthn-rs`.
//!
//! **Where.** `[auth.webauthn] origins` (by default `[server] public_url`)
//! lists the addresses passkeys work at; the relying party id of each is its
//! host, and a passkey works only at the host it was registered at. A
//! request's address is its `Origin` header, or for a `GET` its `Host` with
//! the scheme the proxy reports.
//!
//! **What.** A passkey is a second step after the password, like a TOTP
//! code (two-step sign-in is on when the user has TOTP or a passkey, and
//! recovery codes are shared). A user with a local password can also sign
//! in with a passkey alone (a discoverable credential, with user
//! verification, so it is two factors by itself). Directory users cannot:
//! that would skip the directory's check that the account is still
//! active. Single sign-on and proxy users sign in elsewhere and register
//! none.
//!
//! **Ceremonies.** Each registration or sign-in is started by one request
//! and finished by another; the state between them is kept in
//! `molcajete_webauthn_ceremony` for five minutes, keyed by the SHA-256 of
//! an id given to the browser, and used once, so any replica can finish
//! it. Registration asks for user verification, a discoverable credential
//! where the authenticator can (`residentKey: preferred`) and no
//! attestation, so any authenticator works.
//!
//! Endpoints, under `/api`:
//!
//! - `GET /auth/passkeys`, `POST /auth/passkeys/register/{start,finish}`,
//!   `POST /auth/passkeys/{id}/remove`: the signed-in user's passkeys.
//! - `POST /auth/login/passkey/{start,finish}`: the second step of a
//!   password sign-in; `POST /auth/login/passkey/register/{start,finish}`:
//!   setting up a first passkey while signing in, when required.
//! - `POST /auth/passkey/{start,finish}`: signing in with a passkey alone.
//! - `GET /users/{id}/passkeys`, `DELETE /users/{id}/passkeys/{passkey}`:
//!   administrators.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, bail};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tracing::warn;
use webauthn_rs::prelude::{
    DiscoverableAuthentication, Passkey as WebauthnPasskey, PasskeyAuthentication,
    PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential, Url, Uuid,
};
use webauthn_rs::{Webauthn, WebauthnBuilder};

use crate::AppState;
use crate::api::{self, ApiError, Me};
use crate::audit::{self, Entry, action, target};
use crate::auth::{self, AdminUser, ClientAddress, CurrentUser};
use crate::config::Config;
use crate::db::{Ceremony, DbError, Passkey, User, now_millis};
use crate::mfa::{self, Accepted, Enrolled};
use crate::proxy::Client;
use crate::totp;

/// How long a ceremony may take.
const CEREMONY_TTL: Duration = Duration::from_secs(300);
/// The longest passkey name.
const MAX_NAME_CHARS: usize = 64;

type ApiResult<T> = Result<T, ApiError>;

/// The relying parties: one per allowed origin.
pub struct RelyingParties {
    /// By origin (`https://host[:port]`): the RP id and its `Webauthn`.
    by_origin: HashMap<String, (String, Webauthn)>,
}

impl RelyingParties {
    /// The configured origins; `None` when passkeys are off.
    pub fn new(config: &Config) -> anyhow::Result<Option<Self>> {
        let origins = match &config.auth.webauthn.origins {
            Some(origins) => origins.clone(),
            None => config.server.public_url.iter().cloned().collect(),
        };
        let mut by_origin = HashMap::new();
        for origin in origins {
            let url = Url::parse(&origin)
                .with_context(|| format!("auth.webauthn: {origin:?} is not a URL"))?;
            if url.scheme() != "https" && url.host_str() != Some("localhost") {
                bail!("auth.webauthn: passkeys need https (or localhost), not {origin}");
            }
            let rp_id = url
                .host_str()
                .with_context(|| format!("auth.webauthn: {origin} has no host"))?
                .to_owned();
            let webauthn = WebauthnBuilder::new(&rp_id, &url)
                .with_context(|| format!("auth.webauthn: {origin}"))?
                .rp_name(&config.auth.mfa.issuer)
                .timeout(CEREMONY_TTL)
                .build()
                .with_context(|| format!("auth.webauthn: {origin}"))?;
            by_origin.insert(url.origin().ascii_serialization(), (rp_id, webauthn));
        }
        Ok((!by_origin.is_empty()).then_some(Self { by_origin }))
    }

    fn for_origin(&self, origin: &str) -> Option<(&str, &Webauthn)> {
        self.by_origin
            .get(origin)
            .map(|(rp_id, webauthn)| (rp_id.as_str(), webauthn))
    }
}

/// The browser-visible origin of a request: its `Origin`, else the origin
/// of its `Referer` (a `GET` has no `Origin`, and proxies on the way may
/// rewrite `Host`), else its `Host`. It only chooses the relying party:
/// the browser signs the origin it saw into each answer, which
/// webauthn-rs checks.
fn request_origin(headers: &HeaderMap) -> Option<String> {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if let Some(origin) = text(header::ORIGIN.as_str()) {
        return Some(origin.trim_end_matches('/').to_owned());
    }
    if let Some(referer) = text(header::REFERER.as_str()).and_then(|r| Url::parse(r).ok()) {
        return Some(referer.origin().ascii_serialization());
    }
    let host = text("x-forwarded-host")
        .and_then(|v| v.split(',').next())
        .or_else(|| text(header::HOST.as_str()))?
        .trim();
    let scheme = if auth::is_https(headers) {
        "https"
    } else {
        "http"
    };
    Some(format!("{scheme}://{host}"))
}

/// The relying party of the request's address, if passkeys work there.
fn relying_party<'a>(
    runtime: &'a crate::Runtime,
    headers: &HeaderMap,
) -> Option<(&'a str, &'a Webauthn)> {
    let parties = runtime.webauthn.as_ref()?;
    parties.for_origin(&request_origin(headers)?)
}

/// The RP id of the request's address, if passkeys work there.
pub fn rp_for(state: &AppState, headers: &HeaderMap) -> Option<String> {
    let runtime = state.runtime();
    relying_party(&runtime, headers).map(|(rp_id, _)| rp_id.to_owned())
}

fn not_here() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "Passkeys cannot be used at this address.",
    )
}

fn failed() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "The passkey could not be verified.",
    )
}

/// The WebAuthn user id of a user: their id as a UUID.
fn user_handle(user: &User) -> ApiResult<Uuid> {
    Uuid::parse_str(&user.id).map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "This account cannot use passkeys.",
        )
    })
}

fn credential_id(id: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(id)
}

/// Whether the user may have passkeys: they sign in with a password, here
/// or in the directory.
async fn may_register(state: &AppState, user: &User) -> ApiResult<()> {
    let me = Me::load(state, user.clone()).await?;
    if me.password_sign_in() {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::CONFLICT,
            "Your account signs in through single sign-on or a proxy, which takes care of this.",
        ))
    }
}

/// Starts a ceremony; the id the browser sends back.
async fn begin(
    state: &AppState,
    kind: &str,
    user_id: Option<&str>,
    rp_id: &str,
    ceremony_state: &impl Serialize,
) -> ApiResult<String> {
    let id = auth::new_token();
    let ceremony = Ceremony {
        user_id: user_id.map(str::to_owned),
        kind: kind.to_owned(),
        rp_id: rp_id.to_owned(),
        state: serde_json::to_string(ceremony_state).map_err(anyhow::Error::from)?,
    };
    state
        .db
        .create_ceremony(
            &auth::token_hash(&id),
            &ceremony,
            CEREMONY_TTL.as_millis() as i64,
        )
        .await?;
    Ok(id)
}

/// Takes a ceremony of `kind`, for `user_id` (or none) at `rp_id`, and its
/// state.
async fn take<T: for<'de> Deserialize<'de>>(
    state: &AppState,
    id: &str,
    kind: &str,
    user_id: Option<&str>,
    rp_id: &str,
) -> ApiResult<T> {
    let ceremony = match state.db.take_ceremony(&auth::token_hash(id)).await {
        Ok(ceremony) => ceremony,
        Err(DbError::NotFound) => {
            return Err(ApiError::new(
                StatusCode::GONE,
                "This took too long. Try again.",
            ));
        }
        Err(err) => return Err(err.into()),
    };
    if ceremony.kind != kind || ceremony.user_id.as_deref() != user_id || ceremony.rp_id != rp_id {
        return Err(failed());
    }
    serde_json::from_str(&ceremony.state).map_err(|err| anyhow::Error::from(err).into())
}

/// The options for `navigator.credentials.create`, asking for a
/// discoverable credential where the authenticator can make one, so that
/// it can also sign in without a password. Only the browser's choice
/// changes; the checks are webauthn-rs's.
fn creation_options(options: impl Serialize) -> ApiResult<Value> {
    let mut options = serde_json::to_value(options).map_err(anyhow::Error::from)?;
    if let Some(selection) = options
        .pointer_mut("/publicKey/authenticatorSelection")
        .and_then(Value::as_object_mut)
    {
        selection.insert("residentKey".into(), json!("preferred"));
        selection.insert("requireResidentKey".into(), json!(false));
    }
    Ok(options)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    ceremony_id: String,
    /// For `navigator.credentials.create` or `.get`.
    options: Value,
}

/// Starts registering a passkey for `user` at the request's address.
async fn start_registration(
    state: &AppState,
    headers: &HeaderMap,
    user: &User,
    kind: &str,
) -> ApiResult<Started> {
    let runtime = state.runtime();
    let (rp_id, webauthn) = relying_party(&runtime, headers).ok_or_else(not_here)?;
    let existing = state.db.passkeys(&user.id, Some(rp_id)).await?;
    let exclude = existing
        .iter()
        .filter_map(|p| serde_json::from_str::<WebauthnPasskey>(&p.record).ok())
        .map(|p| p.cred_id().clone())
        .collect::<Vec<_>>();
    let (options, registration) = webauthn
        .start_passkey_registration(
            user_handle(user)?,
            &user.username,
            &user.username,
            (!exclude.is_empty()).then_some(exclude),
        )
        .map_err(|err| anyhow::anyhow!("starting a passkey registration: {err}"))?;
    let ceremony_id = begin(state, kind, Some(&user.id), rp_id, &registration).await?;
    Ok(Started {
        ceremony_id,
        options: creation_options(options)?,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRequest {
    ceremony_id: String,
    name: Option<String>,
    credential: RegisterPublicKeyCredential,
}

fn passkey_name(name: Option<&str>) -> ApiResult<String> {
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("Passkey");
    if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(ApiError::bad_request(format!(
            "A passkey name needs at most {MAX_NAME_CHARS} characters."
        )));
    }
    Ok(name.to_owned())
}

/// Finishes registering a passkey; the new recovery codes when it is the
/// user's first second factor.
async fn finish_registration(
    state: &AppState,
    headers: &HeaderMap,
    user: &User,
    kind: &str,
    body: &RegisterRequest,
    address: &ClientAddress,
    during_sign_in: bool,
) -> ApiResult<(Passkey, Vec<String>)> {
    let name = passkey_name(body.name.as_deref())?;
    let runtime = state.runtime();
    let (rp_id, webauthn) = relying_party(&runtime, headers).ok_or_else(not_here)?;
    let registration: PasskeyRegistration =
        take(state, &body.ceremony_id, kind, Some(&user.id), rp_id).await?;
    let passkey = webauthn
        .finish_passkey_registration(&body.credential, &registration)
        .map_err(|err| {
            warn!(username = %user.username, %err, "a passkey registration failed");
            ApiError::bad_request("The passkey could not be registered.")
        })?;
    let first = !user.has_mfa();
    let stored = Passkey {
        id: credential_id(passkey.cred_id()),
        user_id: user.id.clone(),
        rp_id: rp_id.to_owned(),
        name,
        record: serde_json::to_string(&passkey).map_err(anyhow::Error::from)?,
        created_at: now_millis(),
        last_used_at: None,
    };
    match state.db.add_passkey(&stored).await {
        Ok(()) => {}
        Err(DbError::Conflict) => {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "This passkey is registered already.",
            ));
        }
        Err(err) => return Err(err.into()),
    }
    let recovery_codes = if first {
        let codes = totp::new_recovery_codes();
        let hashes: Vec<String> = codes.iter().map(|c| totp::recovery_code_hash(c)).collect();
        state.db.replace_recovery_codes(&user.id, &hashes).await?;
        codes
    } else {
        Vec::new()
    };
    let mut entry = Entry::new(action::MFA_PASSKEY_ADD)
        .by(user)
        .from(address)
        .detail("name", stored.name.as_str())
        .detail("rpId", rp_id);
    if during_sign_in {
        entry = entry.detail("duringSignIn", true);
    }
    audit::record(&state.db, entry).await;
    Ok((stored, recovery_codes))
}

/// Checks an assertion against one of `user`'s passkeys and records its
/// use (and new counter).
async fn check_assertion(
    state: &AppState,
    webauthn: &Webauthn,
    stored: &[Passkey],
    credential: &PublicKeyCredential,
    authentication: &PasskeyAuthentication,
) -> Option<String> {
    let result = webauthn
        .finish_passkey_authentication(credential, authentication)
        .map_err(|err| warn!(%err, "a passkey sign-in failed"))
        .ok()?;
    let id = credential_id(result.cred_id());
    let found = stored.iter().find(|p| p.id == id)?;
    let mut passkey: WebauthnPasskey = serde_json::from_str(&found.record).ok()?;
    let record = passkey
        .update_credential(&result)
        .filter(|changed| *changed)
        .and_then(|_| serde_json::to_string(&passkey).ok());
    state.db.touch_passkey(&id, record.as_deref()).await.ok()?;
    Some(id)
}

// ---------------------------------------------------------------------------
// The signed-in user's passkeys

/// `GET /api/auth/passkeys`.
pub async fn list(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<Passkey>>> {
    Ok(Json(state.db.passkeys(&user.id, None).await?))
}

/// `POST /api/auth/passkeys/register/start`.
pub async fn register_start(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    headers: HeaderMap,
    Json(_): Json<Map<String, Value>>,
) -> ApiResult<Json<Started>> {
    may_register(&state, &user).await?;
    Ok(Json(
        start_registration(&state, &headers, &user, "register").await?,
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Registered {
    passkey: Passkey,
    /// New recovery codes when this is the user's first second factor;
    /// empty otherwise.
    recovery_codes: Vec<String>,
}

/// `POST /api/auth/passkeys/register/finish`.
pub async fn register_finish(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    address: ClientAddress,
    headers: HeaderMap,
    Json(body): Json<RegisterRequest>,
) -> ApiResult<Json<Registered>> {
    may_register(&state, &user).await?;
    let (passkey, recovery_codes) =
        finish_registration(&state, &headers, &user, "register", &body, &address, false).await?;
    Ok(Json(Registered {
        passkey,
        recovery_codes,
    }))
}

#[derive(Deserialize, Default)]
pub struct RemoveRequest {
    code: Option<String>,
}

/// `POST /api/auth/passkeys/{id}/remove` `{code?}`. Removing the user's
/// last second factor needs a recovery code (or a TOTP code), as turning
/// TOTP off does, and is refused when two-step sign-in is required.
pub async fn remove(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    address: ClientAddress,
    Path(id): Path<String>,
    Json(body): Json<RemoveRequest>,
) -> ApiResult<Response> {
    let passkey = match state.db.passkey(&id).await {
        Ok(passkey) if passkey.user_id == user.id => passkey,
        Ok(_) | Err(DbError::NotFound) => return Err(ApiError::not_found()),
        Err(err) => return Err(err.into()),
    };
    let last = !user.totp_enabled && user.passkey_count <= 1;
    if last {
        if mfa::required(&state, &user).await? {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "Two-step sign-in is required for your account; add another passkey or TOTP first.",
            ));
        }
        let code = body.code.as_deref().unwrap_or_default();
        if let Some(refused) = mfa::check_own_code(&state, &user, &address, code).await? {
            return Ok(refused);
        }
    }
    state.db.remove_passkey(&user.id, &passkey.id).await?;
    if last {
        // No second factor left: two-step sign-in is off.
        state.db.reset_totp(&user.id).await?;
    }
    let entry = Entry::new(action::MFA_PASSKEY_REMOVE)
        .by(&user)
        .from(&address)
        .detail("name", passkey.name.as_str())
        .detail("rpId", passkey.rp_id.as_str());
    audit::record(&state.db, entry).await;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ---------------------------------------------------------------------------
// Signing in

/// `POST /api/auth/login/passkey/start`: the passkey step after the
/// password.
pub async fn login_start(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(_): Json<Map<String, Value>>,
) -> ApiResult<Json<Started>> {
    let user = mfa::pending_user(&state, &mfa::pending_hash(&headers)?, false).await?;
    let runtime = state.runtime();
    let (rp_id, webauthn) = relying_party(&runtime, &headers).ok_or_else(not_here)?;
    let stored = state.db.passkeys(&user.id, Some(rp_id)).await?;
    let passkeys: Vec<WebauthnPasskey> = stored
        .iter()
        .filter_map(|p| serde_json::from_str(&p.record).ok())
        .collect();
    if passkeys.is_empty() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "You have no passkey for this address.",
        ));
    }
    let (options, authentication) = webauthn
        .start_passkey_authentication(&passkeys)
        .map_err(|err| anyhow::anyhow!("starting a passkey sign-in: {err}"))?;
    let ceremony_id = begin(
        &state,
        "second_factor",
        Some(&user.id),
        rp_id,
        &authentication,
    )
    .await?;
    Ok(Json(Started {
        ceremony_id,
        options: serde_json::to_value(options).map_err(anyhow::Error::from)?,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssertionRequest {
    ceremony_id: String,
    credential: PublicKeyCredential,
}

/// `POST /api/auth/login/passkey/finish`: opens the session.
pub async fn login_finish(
    State(state): State<Arc<AppState>>,
    address: ClientAddress,
    client: Client,
    headers: HeaderMap,
    Json(body): Json<AssertionRequest>,
) -> ApiResult<Response> {
    let token_hash = mfa::pending_hash(&headers)?;
    let user = mfa::pending_user(&state, &token_hash, true).await?;
    let runtime = state.runtime();
    let (rp_id, webauthn) = relying_party(&runtime, &headers).ok_or_else(not_here)?;
    let authentication: PasskeyAuthentication = take(
        &state,
        &body.ceremony_id,
        "second_factor",
        Some(&user.id),
        rp_id,
    )
    .await?;
    let stored = state.db.passkeys(&user.id, Some(rp_id)).await?;
    if check_assertion(&state, webauthn, &stored, &body.credential, &authentication)
        .await
        .is_none()
    {
        metrics::counter!("molcajete_gateway_mfa_failures_total").increment(1);
        state.throttle.failed(&user.username, client.ip).await;
        let entry = Entry::new(action::LOGIN_FAILURE)
            .by(&user)
            .from(&address)
            .detail("reason", "wrong_passkey");
        audit::record(&state.db, entry).await;
        return Err(failed());
    }
    let secure = auth::is_https(&headers);
    let cookies = mfa::finish_sign_in(
        &state,
        &user,
        &token_hash,
        client,
        &address,
        Accepted::Passkey,
        secure,
    )
    .await?;
    let me = Me::load(&state, user).await?;
    Ok((cookies, Json(me)).into_response())
}

/// `POST /api/auth/login/passkey/register/start`: a first passkey for a
/// user who must use two-step sign-in, while signing in.
pub async fn login_register_start(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(_): Json<Map<String, Value>>,
) -> ApiResult<Json<Started>> {
    let user = mfa::pending_user(&state, &mfa::pending_hash(&headers)?, false).await?;
    if user.has_mfa() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "Two-step sign-in is already on for this account.",
        ));
    }
    Ok(Json(
        start_registration(&state, &headers, &user, "register_sign_in").await?,
    ))
}

/// `POST /api/auth/login/passkey/register/finish`: opens the session and
/// returns the recovery codes.
pub async fn login_register_finish(
    State(state): State<Arc<AppState>>,
    address: ClientAddress,
    client: Client,
    headers: HeaderMap,
    Json(body): Json<RegisterRequest>,
) -> ApiResult<Response> {
    let token_hash = mfa::pending_hash(&headers)?;
    let user = mfa::pending_user(&state, &token_hash, true).await?;
    if user.has_mfa() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "Two-step sign-in is already on for this account.",
        ));
    }
    let (_, recovery_codes) = finish_registration(
        &state,
        &headers,
        &user,
        "register_sign_in",
        &body,
        &address,
        true,
    )
    .await?;
    let secure = auth::is_https(&headers);
    let cookies = mfa::finish_sign_in(
        &state,
        &user,
        &token_hash,
        client,
        &address,
        Accepted::Passkey,
        secure,
    )
    .await?;
    let user = state.db.user(&user.id).await?;
    let body = Enrolled::new(Me::load(&state, user).await?, recovery_codes);
    Ok((cookies, Json(body)).into_response())
}

/// `POST /api/auth/passkey/start`: signing in with a passkey alone.
pub async fn passwordless_start(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(_): Json<Map<String, Value>>,
) -> ApiResult<Json<Started>> {
    if !state.password_login() {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Password sign-in is turned off; use single sign-on.",
        ));
    }
    let runtime = state.runtime();
    let (rp_id, webauthn) = relying_party(&runtime, &headers).ok_or_else(not_here)?;
    let (options, authentication) = webauthn
        .start_discoverable_authentication()
        .map_err(|err| anyhow::anyhow!("starting a passkey sign-in: {err}"))?;
    let ceremony_id = begin(&state, "passwordless", None, rp_id, &authentication).await?;
    Ok(Json(Started {
        ceremony_id,
        options: serde_json::to_value(options).map_err(anyhow::Error::from)?,
    }))
}

/// `POST /api/auth/passkey/finish`: opens the session of the passkey's
/// user, who must have a local password (see the module's notes).
pub async fn passwordless_finish(
    State(state): State<Arc<AppState>>,
    address: ClientAddress,
    headers: HeaderMap,
    Json(body): Json<AssertionRequest>,
) -> ApiResult<Response> {
    let runtime = state.runtime();
    let (rp_id, webauthn) = relying_party(&runtime, &headers).ok_or_else(not_here)?;
    let authentication: DiscoverableAuthentication =
        take(&state, &body.ceremony_id, "passwordless", None, rp_id).await?;
    let refuse = |reason: &'static str| {
        metrics::counter!("molcajete_gateway_mfa_failures_total").increment(1);
        warn!(reason, "a sign-in with a passkey alone was refused");
        failed()
    };
    let (handle, raw_id) = webauthn
        .identify_discoverable_authentication(&body.credential)
        .map_err(|_| refuse("unreadable"))?;
    let stored = match state.db.passkey(&credential_id(raw_id)).await {
        Ok(stored) if stored.rp_id == rp_id => stored,
        Ok(_) | Err(DbError::NotFound) => return Err(refuse("unknown_passkey")),
        Err(err) => return Err(err.into()),
    };
    let user = state.db.user(&stored.user_id).await?;
    if user_handle(&user)? != handle {
        return Err(refuse("wrong_user"));
    }
    let passkey: WebauthnPasskey =
        serde_json::from_str(&stored.record).map_err(anyhow::Error::from)?;
    let result = webauthn
        .finish_discoverable_authentication_v2(&body.credential, authentication, &passkey)
        .map_err(|err| {
            warn!(%err, "a sign-in with a passkey alone failed");
            refuse("invalid")
        })?;
    let failure = |reason: &'static str| {
        Entry::new(action::LOGIN_FAILURE)
            .by(&user)
            .from(&address)
            .detail("source", "passkey")
            .detail("reason", reason)
    };
    let has_password = state.db.password_hash(&user.id).await? != auth::NO_PASSWORD;
    if user.disabled || !has_password {
        let reason = if user.disabled {
            "disabled"
        } else {
            "no_password"
        };
        audit::record(&state.db, failure(reason)).await;
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            if user.disabled {
                "Your account is disabled."
            } else {
                "Sign in with your password, then use your passkey."
            },
        ));
    }
    let mut updated = passkey;
    let record = updated
        .update_credential(&result)
        .filter(|changed| *changed)
        .and_then(|_| serde_json::to_string(&updated).ok());
    state
        .db
        .touch_passkey(&stored.id, record.as_deref())
        .await?;
    let secure = auth::is_https(&headers);
    let cookie = api::start_session(&state, &user, secure, None).await?;
    let entry = Entry::new(action::LOGIN_SUCCESS)
        .by(&user)
        .from(&address)
        .detail("source", "passkey")
        .detail("passkey", stored.name.as_str());
    audit::record(&state.db, entry).await;
    let me = Me::load(&state, user).await?;
    Ok(([(header::SET_COOKIE, cookie)], Json(me)).into_response())
}

// ---------------------------------------------------------------------------
// Administrators

/// `GET /api/users/{id}/passkeys`.
pub async fn user_passkeys(
    State(state): State<Arc<AppState>>,
    AdminUser(_): AdminUser,
    Path(id): Path<String>,
) -> ApiResult<Json<Vec<Passkey>>> {
    let user = state.db.user(&id).await?;
    Ok(Json(state.db.passkeys(&user.id, None).await?))
}

/// `DELETE /api/users/{id}/passkeys/{passkey}`. Removing a user's last
/// second factor turns two-step sign-in off for them, as a reset does.
pub async fn remove_user_passkey(
    State(state): State<Arc<AppState>>,
    AdminUser(admin): AdminUser,
    address: ClientAddress,
    Path((id, passkey_id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let user = state.db.user(&id).await?;
    let passkey = match state.db.passkey(&passkey_id).await {
        Ok(passkey) if passkey.user_id == user.id => passkey,
        Ok(_) | Err(DbError::NotFound) => return Err(ApiError::not_found()),
        Err(err) => return Err(err.into()),
    };
    state.db.remove_passkey(&user.id, &passkey.id).await?;
    if !user.totp_enabled && user.passkey_count <= 1 {
        state.db.reset_totp(&user.id).await?;
    }
    let entry = Entry::new(action::MFA_PASSKEY_REMOVE)
        .by(&admin)
        .from(&address)
        .target(target::USER, &user.id, &user.username)
        .detail("name", passkey.name.as_str())
        .detail("rpId", passkey.rp_id.as_str());
    audit::record(&state.db, entry).await;
    Ok(StatusCode::NO_CONTENT)
}
