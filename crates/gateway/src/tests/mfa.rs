//! Two-step sign-in end to end: turning TOTP on, signing in with a code
//! or a recovery code, setting it up while signing in when it is required,
//! limits on guessing, and resets.

use serde_json::{Value, json};

use super::*;
use crate::totp;

fn now_step() -> i64 {
    totp::step_at(db::now_millis() / 1000)
}

/// The code of `secret` for time step `step`.
fn code_at(secret: &str, step: i64) -> String {
    totp::code_at(&totp::base32_decode(secret).unwrap(), step)
}

/// The code of `secret` for the current time step plus `offset`.
fn code(secret: &str, offset: i64) -> String {
    code_at(secret, now_step() + offset)
}

/// A code that is never accepted now: outside the accepted skew.
fn wrong_code(secret: &str) -> String {
    code(secret, 5)
}

/// `name=value` of the cookie `name` the response sets.
fn set_cookie(response: &Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap().to_owned())
        .find(|pair| pair.starts_with(&format!("{name}=")) && !pair.ends_with('='))
}

impl TestApp {
    async fn post(&self, path: &str, cookie: Option<&str>, body: Value) -> Response {
        self.json(Method::POST, path, cookie, body).await
    }

    /// Signs in with a password where a code is asked for next; the
    /// pending sign-in's cookie and the step (`verify` or `enroll`).
    async fn password_step(&self, username: &str, password: &str) -> (String, String) {
        let response = self
            .post(
                "/api/auth/login",
                None,
                json!({ "username": username, "password": password }),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(set_cookie(&response, auth::SESSION_COOKIE), None);
        let cookie = set_cookie(&response, crate::mfa::PENDING_COOKIE).unwrap();
        let body = body_json(response).await;
        (cookie, body["mfa"].as_str().unwrap().to_owned())
    }

    /// Turns TOTP on for the signed-in user; their secret and recovery
    /// codes. The current step's code is used up.
    async fn enable_totp(&self, cookie: &str) -> (String, Vec<String>) {
        let setup = self
            .post("/api/auth/totp/setup", Some(cookie), json!({}))
            .await;
        assert_eq!(setup.status(), StatusCode::OK);
        let setup = body_json(setup).await;
        let secret = setup["secret"].as_str().unwrap().to_owned();
        let confirmed = self
            .post(
                "/api/auth/totp/confirm",
                Some(cookie),
                json!({ "code": code(&secret, 0) }),
            )
            .await;
        assert_eq!(confirmed.status(), StatusCode::OK);
        let codes = body_json(confirmed).await["recoveryCodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_owned())
            .collect();
        (secret, codes)
    }

    async fn user_id(&self, admin: &str, username: &str) -> String {
        let users = body_json(self.get("/api/users", Some(admin)).await).await;
        users
            .as_array()
            .unwrap()
            .iter()
            .find(|u| u["username"] == username)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

#[tokio::test]
async fn signing_in_with_a_code_or_a_recovery_code() {
    let app = app().await;
    let bob = app.login("bob", "bob-password").await;
    let status = body_json(app.get("/api/auth/totp", Some(&bob)).await).await;
    assert_eq!(
        status,
        json!({ "enabled": false, "required": false, "recoveryCodesLeft": 0 })
    );

    // Setting it up: the first code confirms the secret.
    let setup = body_json(
        app.post("/api/auth/totp/setup", Some(&bob), json!({}))
            .await,
    )
    .await;
    let secret = setup["secret"].as_str().unwrap();
    assert!(
        setup["uri"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/molcajete:bob?")
    );
    assert!(setup["qrSvg"].as_str().unwrap().contains("<svg"));
    let wrong = app
        .post(
            "/api/auth/totp/confirm",
            Some(&bob),
            json!({ "code": wrong_code(secret) }),
        )
        .await;
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
    // Steps from here on are counted from this one, in case the clock
    // moves on to the next during the test.
    let base = now_step();
    let confirmed = app
        .post(
            "/api/auth/totp/confirm",
            Some(&bob),
            json!({ "code": code_at(secret, base) }),
        )
        .await;
    assert_eq!(confirmed.status(), StatusCode::OK);
    let recovery: Vec<String> =
        serde_json::from_value(body_json(confirmed).await["recoveryCodes"].clone()).unwrap();
    assert_eq!(recovery.len(), 10);
    let me = body_json(app.get("/api/auth/me", Some(&bob)).await).await;
    assert_eq!(me["totpEnabled"], true);
    let again = app
        .post("/api/auth/totp/setup", Some(&bob), json!({}))
        .await;
    assert_eq!(again.status(), StatusCode::CONFLICT);

    // The password alone opens no session.
    let (pending, step) = app.password_step("bob", "bob-password").await;
    assert_eq!(step, "verify");
    assert_eq!(
        app.get("/api/auth/me", Some(&pending)).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let wrong = app
        .post(
            "/api/auth/login/totp",
            Some(&pending),
            json!({ "code": wrong_code(secret) }),
        )
        .await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    // That step's code was used to confirm; the next one is fine.
    let used = app
        .post(
            "/api/auth/login/totp",
            Some(&pending),
            json!({ "code": code_at(secret, base) }),
        )
        .await;
    assert_eq!(used.status(), StatusCode::UNAUTHORIZED);
    let signed_in = app
        .post(
            "/api/auth/login/totp",
            Some(&pending),
            json!({ "code": code_at(secret, base + 1) }),
        )
        .await;
    assert_eq!(signed_in.status(), StatusCode::OK);
    let session = set_cookie(&signed_in, auth::SESSION_COOKIE).unwrap();
    assert_eq!(body_json(signed_in).await["username"], "bob");
    let me = body_json(app.get("/api/auth/me", Some(&session)).await).await;
    assert_eq!(me["username"], "bob");
    // The pending sign-in is gone.
    let reused = app
        .post(
            "/api/auth/login/totp",
            Some(&pending),
            json!({ "code": code_at(secret, base + 1) }),
        )
        .await;
    assert_eq!(reused.status(), StatusCode::UNAUTHORIZED);

    // A recovery code works once, in any case and spacing.
    let (pending, _) = app.password_step("bob", "bob-password").await;
    let typed = recovery[0].to_uppercase().replace('-', " ");
    let signed_in = app
        .post(
            "/api/auth/login/totp",
            Some(&pending),
            json!({ "code": typed }),
        )
        .await;
    assert_eq!(signed_in.status(), StatusCode::OK);
    let (pending, _) = app.password_step("bob", "bob-password").await;
    let reused = app
        .post(
            "/api/auth/login/totp",
            Some(&pending),
            json!({ "code": recovery[0] }),
        )
        .await;
    assert_eq!(reused.status(), StatusCode::UNAUTHORIZED);
    let status = body_json(app.get("/api/auth/totp", Some(&bob)).await).await;
    assert_eq!(status["recoveryCodesLeft"], 9);

    // New recovery codes replace the old ones.
    let renewed = app
        .post(
            "/api/auth/totp/recovery-codes",
            Some(&bob),
            json!({ "code": recovery[1] }),
        )
        .await;
    assert_eq!(renewed.status(), StatusCode::OK);
    let renewed: Vec<String> =
        serde_json::from_value(body_json(renewed).await["recoveryCodes"].clone()).unwrap();
    let old = app
        .post(
            "/api/auth/totp/disable",
            Some(&bob),
            json!({ "code": recovery[2] }),
        )
        .await;
    assert_eq!(old.status(), StatusCode::BAD_REQUEST);

    // Turning it off takes a code; then the password is enough again.
    let off = app
        .post(
            "/api/auth/totp/disable",
            Some(&bob),
            json!({ "code": renewed[0] }),
        )
        .await;
    assert_eq!(off.status(), StatusCode::NO_CONTENT);
    app.login("bob", "bob-password").await;

    let audit = app
        .state
        .db
        .list_audit_entries(&Default::default(), 100, 0)
        .await
        .unwrap();
    let actions: Vec<&str> = audit.iter().map(|e| e.action.as_str()).collect();
    for action in [
        audit::action::MFA_ENABLE,
        audit::action::MFA_RECOVERY_USE,
        audit::action::MFA_RECOVERY_CODES,
        audit::action::MFA_DISABLE,
    ] {
        assert!(actions.contains(&action), "{action} in {actions:?}");
    }
}

#[tokio::test]
async fn a_pending_sign_in_takes_five_codes() {
    let app = app().await;
    let bob = app.login("bob", "bob-password").await;
    let (secret, _) = app.enable_totp(&bob).await;
    let (pending, _) = app.password_step("bob", "bob-password").await;
    for _ in 0..5 {
        let wrong = app
            .post(
                "/api/auth/login/totp",
                Some(&pending),
                json!({ "code": wrong_code(&secret) }),
            )
            .await;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    }
    let late = app
        .post(
            "/api/auth/login/totp",
            Some(&pending),
            json!({ "code": code(&secret, 1) }),
        )
        .await;
    assert_eq!(late.status(), StatusCode::UNAUTHORIZED);
    assert!(
        body_json(late).await["error"]
            .as_str()
            .unwrap()
            .contains("expired")
    );
}

#[tokio::test]
async fn too_many_wrong_codes_lock_the_user_out() {
    // Only the database's count, not the per-replica counters.
    let app = app_with("[auth.throttle]\naddress_failures = 0\nusername_failures = 0\n").await;
    let bob = app.login("bob", "bob-password").await;
    let (secret, _) = app.enable_totp(&bob).await;
    let mut last = StatusCode::OK;
    for _ in 0..2 {
        let (pending, _) = app.password_step("bob", "bob-password").await;
        for _ in 0..5 {
            last = app
                .post(
                    "/api/auth/login/totp",
                    Some(&pending),
                    json!({ "code": wrong_code(&secret) }),
                )
                .await
                .status();
        }
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    let (pending, _) = app.password_step("bob", "bob-password").await;
    let locked = app
        .post(
            "/api/auth/login/totp",
            Some(&pending),
            json!({ "code": code(&secret, 1) }),
        )
        .await;
    assert_eq!(locked.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(locked.headers().contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn required_users_set_it_up_while_signing_in() {
    let app = app_with("[auth.mfa]\nrequired = true\nissuer = \"Lab gateway\"\n").await;
    let (pending, step) = app.password_step("bob", "bob-password").await;
    assert_eq!(step, "enroll");
    // Nothing to check a code against yet.
    let early = app
        .post(
            "/api/auth/login/totp",
            Some(&pending),
            json!({ "code": "123456" }),
        )
        .await;
    assert_eq!(early.status(), StatusCode::CONFLICT);
    let setup = app
        .post("/api/auth/login/totp/setup", Some(&pending), json!({}))
        .await;
    assert_eq!(setup.status(), StatusCode::OK);
    let setup = body_json(setup).await;
    let secret = setup["secret"].as_str().unwrap();
    assert!(
        setup["uri"]
            .as_str()
            .unwrap()
            .starts_with("otpauth://totp/Lab%20gateway:bob?")
    );
    let wrong = app
        .post(
            "/api/auth/login/totp/confirm",
            Some(&pending),
            json!({ "code": wrong_code(secret) }),
        )
        .await;
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
    let enrolled = app
        .post(
            "/api/auth/login/totp/confirm",
            Some(&pending),
            json!({ "code": code(secret, 0) }),
        )
        .await;
    assert_eq!(enrolled.status(), StatusCode::OK);
    let session = set_cookie(&enrolled, auth::SESSION_COOKIE).unwrap();
    let body = body_json(enrolled).await;
    assert_eq!(body["username"], "bob");
    assert_eq!(body["totpEnabled"], true);
    assert_eq!(body["recoveryCodes"].as_array().unwrap().len(), 10);

    // Required: it cannot be turned off.
    let status = body_json(app.get("/api/auth/totp", Some(&session)).await).await;
    assert_eq!(status["required"], true);
    let off = app
        .post(
            "/api/auth/totp/disable",
            Some(&session),
            json!({ "code": code(secret, 1) }),
        )
        .await;
    assert_eq!(off.status(), StatusCode::CONFLICT);
    // Next time a code is asked for.
    let (_, step) = app.password_step("bob", "bob-password").await;
    assert_eq!(step, "verify");
}

#[tokio::test]
async fn groups_require_it_of_their_members() {
    let app = app().await;
    let admin = app.login("admin", "admin-password").await;
    let bob_id = app.user_id(&admin, "bob").await;
    let created = app
        .post(
            "/api/groups",
            Some(&admin),
            json!({ "name": "ops", "mfaRequired": true, "members": [bob_id] }),
        )
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    assert_eq!(body_json(created).await["mfaRequired"], true);
    let (_, step) = app.password_step("bob", "bob-password").await;
    assert_eq!(step, "enroll");
    // Others are not affected.
    app.login("admin", "admin-password").await;
}

#[tokio::test]
async fn administrators_reset_it_and_tokens_cannot() {
    let app = app().await;
    let admin = app.login("admin", "admin-password").await;
    let bob = app.login("bob", "bob-password").await;
    let (secret, _) = app.enable_totp(&bob).await;
    let bob_id = app.user_id(&admin, "bob").await;
    let users = body_json(app.get("/api/users", Some(&admin)).await).await;
    assert!(
        users
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["username"] == "bob" && u["totpEnabled"] == true)
    );

    // An API token of bob's cannot turn it off.
    let token = app
        .post(
            "/api/tokens",
            Some(&bob),
            json!({ "name": "ci", "expiresAt": db::now_millis() + 3_600_000 }),
        )
        .await;
    assert_eq!(token.status(), StatusCode::CREATED);
    let token = body_json(token).await["token"].as_str().unwrap().to_owned();
    let with_token = Request::post("/api/auth/totp/disable")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "code": code(&secret, 1) }).to_string()))
        .unwrap();
    assert_eq!(app.send(with_token).await.status(), StatusCode::FORBIDDEN);

    // Only administrators reset others.
    let path = format!("/api/users/{bob_id}/totp");
    let by_bob = app.json(Method::DELETE, &path, Some(&bob), json!({})).await;
    assert_eq!(by_bob.status(), StatusCode::FORBIDDEN);
    let reset = app
        .json(Method::DELETE, &path, Some(&admin), json!({}))
        .await;
    assert_eq!(reset.status(), StatusCode::NO_CONTENT);
    app.login("bob", "bob-password").await;
}
