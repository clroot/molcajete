//! Two-step sign-in: a TOTP code (or a recovery code) after the password.
//!
//! A user turns it on for themselves, or must use it: `[auth.mfa]
//! required`, or a group of theirs with `mfaRequired`. Only password
//! sign-ins ask for a code. Single sign-on leaves the second factor to the
//! identity provider, and API tokens and one-time session links are
//! credentials of their own; creating an API token needs a session, which
//! went through this step.
//!
//! **Signing in.** When the password is right and the user has TOTP (or
//! must set it up), `POST /api/auth/login` opens no session: it answers
//! `{"mfa": "verify"}` or `{"mfa": "enroll"}` and sets the `molcajete_mfa`
//! cookie, naming a pending sign-in kept in `molcajete_mfa_login` (keyed
//! by the token's SHA-256, so every replica finds it). It lasts five
//! minutes and takes five codes at most. Then:
//!
//! - `POST /api/auth/login/totp` `{code}`: a TOTP code or a recovery code;
//!   opens the session.
//! - `POST /api/auth/login/totp/setup`: a new secret to set up, for a user
//!   who must use TOTP and has none; `.../confirm` `{code}` takes its first
//!   code, opens the session and returns the recovery codes.
//!
//! **Guessing.** A wrong code counts as a failed sign-in for the address
//! and username (`[auth.throttle]`, per replica). In the database, where
//! every replica sees it, each pending sign-in takes five codes, and ten
//! wrong codes in a row refuse the user's codes for fifteen minutes. A
//! code is accepted once: the step of the last accepted code is stored.
//!
//! **Settings.** `GET /api/auth/totp` says whether TOTP is on and
//! required; `POST /api/auth/totp/setup` and `.../confirm` turn it on,
//! `.../disable` `{code}` off (not when required), and
//! `.../recovery-codes` `{code}` makes a new set. Administrators turn a
//! user's TOTP off with `DELETE /api/users/{id}/totp`, and anyone with the
//! server with `molcajete-gateway reset-mfa <username>`. None of this
//! works with an API token ([`crate::tokens::restricted`]).

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{AppendHeaders, IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tracing::warn;

use crate::AppState;
use crate::api::{self, ApiError, Me};
use crate::audit::{self, Entry, action, target};
use crate::auth::{self, AdminUser, ClientAddress, CurrentUser};
use crate::db::{DbError, Totp, User, now_millis};
use crate::proxy::Client;
use crate::throttle::{self, Reason, Throttled};
use crate::totp;

/// Names the pending sign-in of this browser.
pub const PENDING_COOKIE: &str = "molcajete_mfa";
/// How long the code step of a sign-in may take.
const PENDING_TTL: Duration = Duration::from_secs(300);
/// Codes one pending sign-in takes.
const MAX_ATTEMPTS: i64 = 5;
/// Wrong codes in a row before the user's codes are refused for a while.
const MAX_FAILURES: i64 = 10;
/// How long codes are refused after [`MAX_FAILURES`].
const LOCK: Duration = Duration::from_secs(900);

type ApiResult<T> = Result<T, ApiError>;

/// What the user does after the password.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    /// Enter a code.
    Verify,
    /// Set up TOTP first: it is required and the user has none.
    Enroll,
}

/// Whether the user must use two-step sign-in.
pub async fn required(state: &AppState, user: &User) -> Result<bool, DbError> {
    Ok(state.runtime().config.auth.mfa.required || state.db.group_requires_mfa(&user.id).await?)
}

/// After a correct password: the response asking for a code or a passkey,
/// when the user needs one; `None` to open the session right away. It says
/// which ways the user has (`methods`): a passkey only when they have one
/// for the address in use.
pub async fn after_password(
    state: &AppState,
    user: &User,
    headers: &HeaderMap,
) -> ApiResult<Option<Response>> {
    let secure = auth::is_https(headers);
    let step = if user.has_mfa() {
        Step::Verify
    } else if required(state, user).await? {
        Step::Enroll
    } else {
        return Ok(None);
    };
    let token = auth::new_token();
    state
        .db
        .create_mfa_login(
            &auth::token_hash(&token),
            &user.id,
            PENDING_TTL.as_millis() as i64,
        )
        .await?;
    let cookie = pending_cookie(&token, PENDING_TTL.as_secs(), secure);
    let rp_id = crate::webauthn::rp_for(state, headers);
    let passkey = match rp_id.as_deref() {
        Some(rp_id) => !state.db.passkeys(&user.id, Some(rp_id)).await?.is_empty(),
        None => false,
    };
    let methods = json!({
        "passkey": passkey,
        "totp": user.totp_enabled,
        "recoveryCode": user.has_mfa(),
        // Whether a passkey can be set up here, for `enroll`.
        "passkeySetup": rp_id.is_some(),
    });
    Ok(Some(
        (
            [(header::SET_COOKIE, cookie)],
            Json(json!({ "mfa": step, "methods": methods })),
        )
            .into_response(),
    ))
}

fn pending_cookie(token: &str, max_age_secs: u64, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{PENDING_COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age_secs}{secure}"
    ))
    .expect("cookie is ASCII")
}

/// `410 Gone`, unlike a wrong code's `401`: the page starts again from the
/// password.
pub(crate) fn expired() -> ApiError {
    ApiError::new(StatusCode::GONE, "This sign-in has expired. Sign in again.")
}

/// The hash of this browser's pending sign-in token.
pub(crate) fn pending_hash(headers: &HeaderMap) -> ApiResult<String> {
    auth::cookie(headers, PENDING_COOKIE)
        .map(auth::token_hash)
        .ok_or_else(expired)
}

/// The enabled user of the pending sign-in, counting one more code tried
/// when `attempt`.
pub(crate) async fn pending_user(
    state: &AppState,
    token_hash: &str,
    attempt: bool,
) -> ApiResult<User> {
    let user_id = if attempt {
        state.db.take_mfa_attempt(token_hash, MAX_ATTEMPTS).await
    } else {
        state.db.mfa_login_user(token_hash).await
    };
    let user = match user_id {
        Ok(id) => state.db.user(&id).await,
        Err(err) => Err(err),
    };
    match user {
        Ok(user) if !user.disabled => Ok(user),
        Ok(_) | Err(DbError::NotFound) => Err(expired()),
        Err(err) => Err(err.into()),
    }
}

/// How a code was accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Accepted {
    Totp,
    RecoveryCode,
    Passkey,
}

impl Accepted {
    fn as_str(self) -> &'static str {
        match self {
            Self::Totp => "totp",
            Self::RecoveryCode => "recovery_code",
            Self::Passkey => "passkey",
        }
    }
}

/// A refusal while the user's codes are locked out; `None` otherwise.
fn locked(totp: &Totp) -> Option<Throttled> {
    let wait = totp.locked_until? - now_millis();
    (wait > 0).then(|| Throttled {
        reason: Reason::Code,
        retry_after: Duration::from_millis(wait as u64),
        started: false,
    })
}

/// Checks a TOTP code or a recovery code against the user's TOTP, using it
/// up when it is right. A wrong one is counted against the user; reaching
/// [`MAX_FAILURES`] returns the lockout that starts.
async fn check_code(
    state: &AppState,
    user: &User,
    totp: &Totp,
    code: &str,
) -> ApiResult<Result<Accepted, Option<Throttled>>> {
    if !user.has_mfa() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "Two-step sign-in is not set up for this account.",
        ));
    }
    let accepted = if totp::as_code(code).is_some() {
        let now = now_millis() / 1000;
        // A passkey-only user has no TOTP: any code is wrong.
        match totp
            .secret
            .as_deref()
            .and_then(|secret| totp::verify(secret, code, now, totp.last_step))
        {
            Some(step) => state
                .db
                .take_totp_step(&user.id, step)
                .await?
                .then_some(Accepted::Totp),
            None => None,
        }
    } else {
        state
            .db
            .take_recovery_code(&user.id, &totp::recovery_code_hash(code))
            .await?
            .then_some(Accepted::RecoveryCode)
    };
    if let Some(accepted) = accepted {
        return Ok(Ok(accepted));
    }
    metrics::counter!("molcajete_gateway_mfa_failures_total").increment(1);
    let lock_ms = LOCK.as_millis() as i64;
    let started = state
        .db
        .totp_failed(&user.id, MAX_FAILURES, lock_ms)
        .await?;
    Ok(Err(started.map(|_| Throttled {
        reason: Reason::Code,
        retry_after: LOCK,
        started: true,
    })))
}

/// Records the use of a recovery code and warns when few are left.
async fn record_recovery_use(state: &AppState, user: &User, address: &ClientAddress) {
    let left = state.db.count_recovery_codes(&user.id).await.unwrap_or(0);
    let entry = Entry::new(action::MFA_RECOVERY_USE)
        .by(user)
        .from(address)
        .detail("left", left);
    audit::record(&state.db, entry).await;
}

#[derive(Deserialize)]
pub struct CodeRequest {
    code: String,
}

/// `POST /api/auth/login/totp`: the code after the password.
pub async fn verify_login(
    State(state): State<Arc<AppState>>,
    address: ClientAddress,
    client: Client,
    headers: HeaderMap,
    Json(body): Json<CodeRequest>,
) -> ApiResult<Response> {
    let token_hash = pending_hash(&headers)?;
    let user = pending_user(&state, &token_hash, true).await?;
    if let Err(throttled) = state.throttle.check(&user.username, client.ip).await {
        return Ok(throttle::refuse(&state, &user.username, &address, throttled).await);
    }
    let totp = state.db.totp(&user.id).await?;
    if let Some(throttled) = locked(&totp) {
        return Ok(throttle::refuse(&state, &user.username, &address, throttled).await);
    }
    let accepted = match check_code(&state, &user, &totp, &body.code).await? {
        Ok(accepted) => accepted,
        Err(lockout) => {
            state.throttle.failed(&user.username, client.ip).await;
            let entry = Entry::new(action::LOGIN_FAILURE)
                .by(&user)
                .from(&address)
                .detail("reason", "wrong_code");
            audit::record(&state.db, entry).await;
            if let Some(throttled) = lockout {
                return Ok(throttle::refuse(&state, &user.username, &address, throttled).await);
            }
            return Err(ApiError::new(StatusCode::UNAUTHORIZED, "Incorrect code."));
        }
    };
    if accepted == Accepted::RecoveryCode {
        record_recovery_use(&state, &user, &address).await;
    }
    let secure = auth::is_https(&headers);
    let cookies = finish_sign_in(
        &state,
        &user,
        &token_hash,
        client,
        &address,
        accepted,
        secure,
    )
    .await?;
    let me = Me::load(&state, user).await?;
    Ok((cookies, Json(me)).into_response())
}

/// Opens the session of a sign-in whose code was accepted; the cookies to
/// set.
pub(crate) async fn finish_sign_in(
    state: &AppState,
    user: &User,
    token_hash: &str,
    client: Client,
    address: &ClientAddress,
    accepted: Accepted,
    secure: bool,
) -> ApiResult<AppendHeaders<[(header::HeaderName, HeaderValue); 2]>> {
    state.db.delete_mfa_login(token_hash).await?;
    state.throttle.succeeded(&user.username, client.ip).await;
    let session = api::start_session(state, user, secure, None).await?;
    let entry = Entry::new(action::LOGIN_SUCCESS)
        .by(user)
        .from(address)
        .detail("secondFactor", accepted.as_str());
    audit::record(&state.db, entry).await;
    // Appended: both are `Set-Cookie`.
    Ok(AppendHeaders([
        (header::SET_COOKIE, session),
        (header::SET_COOKIE, pending_cookie("", 0, secure)),
    ]))
}

/// A secret to set up: as text and as the `otpauth://` URI (and its QR
/// code) authenticator apps scan.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    secret: String,
    uri: String,
    qr_svg: String,
}

async fn new_setup(state: &AppState, user: &User) -> ApiResult<Setup> {
    let secret = totp::new_secret();
    state.db.set_pending_totp(&user.id, &secret).await?;
    let uri = totp::otpauth_uri(
        &state.runtime().config.auth.mfa.issuer,
        &user.username,
        &secret,
    );
    let qr_svg = totp::qr_svg(&uri).map_err(|err| {
        warn!(%err, "making the QR code of a TOTP secret");
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The QR code could not be made.",
        )
    })?;
    Ok(Setup {
        secret,
        uri,
        qr_svg,
    })
}

fn already_enabled() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "Two-step sign-in is already on for this account.",
    )
}

/// Confirms the secret being set up with its first code; the new recovery
/// codes. `Ok(None)` for a wrong code.
async fn confirm(state: &AppState, user: &User, code: &str) -> ApiResult<Option<Vec<String>>> {
    let totp = state.db.totp(&user.id).await?;
    if totp.secret.is_some() {
        return Err(already_enabled());
    }
    let Some(pending) = &totp.pending_secret else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "Start setting up two-step sign-in first.",
        ));
    };
    let Some(step) = totp::verify(pending, code, now_millis() / 1000, None) else {
        return Ok(None);
    };
    // A user with passkeys has recovery codes already: they stay.
    let codes = if user.passkey_count > 0 {
        Vec::new()
    } else {
        totp::new_recovery_codes()
    };
    let hashes: Vec<String> = codes.iter().map(|c| totp::recovery_code_hash(c)).collect();
    match state.db.confirm_totp(&user.id, step, &hashes).await {
        Ok(()) => Ok(Some(codes)),
        // Another request confirmed it first.
        Err(DbError::NotFound) => Err(already_enabled()),
        Err(err) => Err(err.into()),
    }
}

fn wrong_setup_code() -> ApiError {
    ApiError::bad_request(
        "That code does not match. Check the time on your phone and enter the current code.",
    )
}

/// `POST /api/auth/login/totp/setup`: a secret for a user who must set up
/// TOTP while signing in.
pub async fn setup_login(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(_): Json<Map<String, Value>>,
) -> ApiResult<Json<Setup>> {
    let user = pending_user(&state, &pending_hash(&headers)?, false).await?;
    if user.totp_enabled {
        return Err(already_enabled());
    }
    Ok(Json(new_setup(&state, &user).await?))
}

/// The signed-in user with their first recovery codes.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Enrolled {
    #[serde(flatten)]
    me: Me,
    recovery_codes: Vec<String>,
}

impl Enrolled {
    pub(crate) fn new(me: Me, recovery_codes: Vec<String>) -> Self {
        Self { me, recovery_codes }
    }
}

/// `POST /api/auth/login/totp/confirm`: the first code of the secret set up
/// while signing in; opens the session.
pub async fn confirm_login(
    State(state): State<Arc<AppState>>,
    address: ClientAddress,
    client: Client,
    headers: HeaderMap,
    Json(body): Json<CodeRequest>,
) -> ApiResult<Response> {
    let token_hash = pending_hash(&headers)?;
    let user = pending_user(&state, &token_hash, true).await?;
    let Some(recovery_codes) = confirm(&state, &user, &body.code).await? else {
        return Err(wrong_setup_code());
    };
    let entry = Entry::new(action::MFA_ENABLE)
        .by(&user)
        .from(&address)
        .detail("duringSignIn", true);
    audit::record(&state.db, entry).await;
    let secure = auth::is_https(&headers);
    let cookies = finish_sign_in(
        &state,
        &user,
        &token_hash,
        client,
        &address,
        Accepted::Totp,
        secure,
    )
    .await?;
    let user = state.db.user(&user.id).await?;
    let body = Enrolled {
        me: Me::load(&state, user).await?,
        recovery_codes,
    };
    Ok((cookies, Json(body)).into_response())
}

/// `GET /api/auth/totp`: the signed-in user's two-step sign-in.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// TOTP is on.
    enabled: bool,
    required: bool,
    recovery_codes_left: i64,
    /// The user's passkeys, at every address.
    passkey_count: i64,
    /// Passkeys can be set up and used at the address in use.
    passkeys_here: bool,
}

pub async fn status(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    headers: HeaderMap,
) -> ApiResult<Json<Status>> {
    Ok(Json(Status {
        enabled: user.totp_enabled,
        required: required(&state, &user).await?,
        recovery_codes_left: state.db.count_recovery_codes(&user.id).await?,
        passkey_count: user.passkey_count,
        passkeys_here: crate::webauthn::rp_for(&state, &headers).is_some(),
    }))
}

/// `POST /api/auth/totp/setup`.
pub async fn setup(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Json(_): Json<Map<String, Value>>,
) -> ApiResult<Json<Setup>> {
    if user.totp_enabled {
        return Err(already_enabled());
    }
    Ok(Json(new_setup(&state, &user).await?))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryCodes {
    recovery_codes: Vec<String>,
}

/// `POST /api/auth/totp/confirm`.
pub async fn confirm_setup(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    address: ClientAddress,
    Json(body): Json<CodeRequest>,
) -> ApiResult<Json<RecoveryCodes>> {
    let Some(recovery_codes) = confirm(&state, &user, &body.code).await? else {
        return Err(wrong_setup_code());
    };
    let entry = Entry::new(action::MFA_ENABLE).by(&user).from(&address);
    audit::record(&state.db, entry).await;
    Ok(Json(RecoveryCodes { recovery_codes }))
}

/// Checks the code a signed-in user gives to change their TOTP: a wrong one
/// is counted like one at sign-in. `Some` is the refusal of a lockout.
pub(crate) async fn check_own_code(
    state: &AppState,
    user: &User,
    address: &ClientAddress,
    code: &str,
) -> ApiResult<Option<Response>> {
    let totp = state.db.totp(&user.id).await?;
    if let Some(throttled) = locked(&totp) {
        return Ok(Some(
            throttle::refuse(state, &user.username, address, throttled).await,
        ));
    }
    match check_code(state, user, &totp, code).await? {
        Ok(Accepted::Totp | Accepted::Passkey) => Ok(None),
        Ok(Accepted::RecoveryCode) => {
            record_recovery_use(state, user, address).await;
            Ok(None)
        }
        Err(Some(throttled)) => Ok(Some(
            throttle::refuse(state, &user.username, address, throttled).await,
        )),
        Err(None) => Err(ApiError::bad_request("Incorrect code.")),
    }
}

/// `POST /api/auth/totp/disable` `{code}`.
pub async fn disable(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    address: ClientAddress,
    Json(body): Json<CodeRequest>,
) -> ApiResult<Response> {
    // With passkeys, two-step sign-in stays on without TOTP.
    if user.passkey_count == 0 && required(&state, &user).await? {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "Two-step sign-in is required for your account; it cannot be turned off.",
        ));
    }
    if let Some(refused) = check_own_code(&state, &user, &address, &body.code).await? {
        return Ok(refused);
    }
    if user.passkey_count > 0 {
        state.db.disable_totp(&user.id).await?;
    } else {
        state.db.reset_totp(&user.id).await?;
    }
    let entry = Entry::new(action::MFA_DISABLE).by(&user).from(&address);
    audit::record(&state.db, entry).await;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `POST /api/auth/totp/recovery-codes` `{code}`: a new set, replacing the
/// old one.
pub async fn new_recovery_codes(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    address: ClientAddress,
    Json(body): Json<CodeRequest>,
) -> ApiResult<Response> {
    if let Some(refused) = check_own_code(&state, &user, &address, &body.code).await? {
        return Ok(refused);
    }
    let recovery_codes = totp::new_recovery_codes();
    let hashes: Vec<String> = recovery_codes
        .iter()
        .map(|c| totp::recovery_code_hash(c))
        .collect();
    state.db.replace_recovery_codes(&user.id, &hashes).await?;
    let entry = Entry::new(action::MFA_RECOVERY_CODES)
        .by(&user)
        .from(&address);
    audit::record(&state.db, entry).await;
    Ok(Json(RecoveryCodes { recovery_codes }).into_response())
}

/// `DELETE /api/users/{id}/totp`: an administrator turns a user's TOTP off,
/// for instance after they lost their phone. If two-step sign-in is
/// required for them, they set it up again at their next sign-in.
pub async fn reset(
    State(state): State<Arc<AppState>>,
    AdminUser(admin): AdminUser,
    address: ClientAddress,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let user = state.db.user(&id).await?;
    state.db.reset_totp(&user.id).await?;
    let entry = Entry::new(action::MFA_RESET)
        .by(&admin)
        .from(&address)
        .target(target::USER, &user.id, &user.username);
    audit::record(&state.db, entry).await;
    Ok(StatusCode::NO_CONTENT)
}
