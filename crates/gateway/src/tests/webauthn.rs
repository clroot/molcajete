//! Passkeys end to end, with an authenticator in software: a P-256 key
//! that answers the gateway's options as a browser and an authenticator
//! would, with `none` attestation.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair as _};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::*;

const ORIGIN: &str = "https://molcajete.test";
const HOST: &str = "molcajete.test";

/// User present and user verified.
const UP_UV: u8 = 0x01 | 0x04;
/// … with attested credential data.
const UP_UV_AT: u8 = UP_UV | 0x40;

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn unb64(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).unwrap()
}

// A little CBOR: what attestation objects and COSE keys need.
fn head(major: u8, len: usize) -> Vec<u8> {
    match len {
        0..=23 => vec![(major << 5) | len as u8],
        24..=255 => vec![(major << 5) | 24, len as u8],
        _ => vec![(major << 5) | 25, (len >> 8) as u8, len as u8],
    }
}
fn cbor_text(text: &str) -> Vec<u8> {
    [head(3, text.len()), text.as_bytes().to_vec()].concat()
}
fn cbor_bytes(bytes: &[u8]) -> Vec<u8> {
    [head(2, bytes.len()), bytes.to_vec()].concat()
}
fn cbor_int(n: i64) -> Vec<u8> {
    if n >= 0 {
        head(0, n as usize)
    } else {
        head(1, (-1 - n) as usize)
    }
}

/// A passkey in software.
struct SoftKey {
    key: EcdsaKeyPair,
    credential_id: Vec<u8>,
    counter: u32,
    user_handle: Option<Vec<u8>>,
}

impl SoftKey {
    fn new() -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        let mut credential_id = vec![0u8; 16];
        ring::rand::SecureRandom::fill(&rng, &mut credential_id).unwrap();
        Self {
            key,
            credential_id,
            counter: 0,
            user_handle: None,
        }
    }

    fn cose_key(&self) -> Vec<u8> {
        let point = self.key.public_key().as_ref();
        [
            head(5, 5),
            cbor_int(1),
            cbor_int(2),
            cbor_int(3),
            cbor_int(-7),
            cbor_int(-1),
            cbor_int(1),
            cbor_int(-2),
            cbor_bytes(&point[1..33]),
            cbor_int(-3),
            cbor_bytes(&point[33..65]),
        ]
        .concat()
    }

    fn client_data(kind: &str, challenge: &str, origin: &str) -> Vec<u8> {
        json!({ "type": kind, "challenge": challenge, "origin": origin, "crossOrigin": false })
            .to_string()
            .into_bytes()
    }

    /// The answer to `navigator.credentials.create(options)` at `origin`.
    fn create(&mut self, options: &Value, origin: &str) -> Value {
        let public_key = &options["publicKey"];
        let rp_id = public_key["rp"]["id"].as_str().unwrap();
        self.user_handle = Some(unb64(public_key["user"]["id"].as_str().unwrap()));
        let client_data = Self::client_data(
            "webauthn.create",
            public_key["challenge"].as_str().unwrap(),
            origin,
        );
        self.counter += 1;
        let auth_data = [
            Sha256::digest(rp_id.as_bytes()).to_vec(),
            vec![UP_UV_AT],
            self.counter.to_be_bytes().to_vec(),
            vec![0u8; 16],
            (self.credential_id.len() as u16).to_be_bytes().to_vec(),
            self.credential_id.clone(),
            self.cose_key(),
        ]
        .concat();
        let attestation = [
            head(5, 3),
            cbor_text("fmt"),
            cbor_text("none"),
            cbor_text("attStmt"),
            head(5, 0),
            cbor_text("authData"),
            cbor_bytes(&auth_data),
        ]
        .concat();
        json!({
            "id": b64(&self.credential_id),
            "rawId": b64(&self.credential_id),
            "type": "public-key",
            "response": {
                "attestationObject": b64(&attestation),
                "clientDataJSON": b64(&client_data),
            },
            "extensions": {},
        })
    }

    /// The answer to `navigator.credentials.get(options)` at `origin`.
    fn get(&mut self, options: &Value, origin: &str, flags: u8) -> Value {
        let public_key = &options["publicKey"];
        let rp_id = public_key["rpId"].as_str().unwrap();
        let client_data = Self::client_data(
            "webauthn.get",
            public_key["challenge"].as_str().unwrap(),
            origin,
        );
        self.counter += 1;
        let auth_data = [
            Sha256::digest(rp_id.as_bytes()).to_vec(),
            vec![flags],
            self.counter.to_be_bytes().to_vec(),
        ]
        .concat();
        let signed = [auth_data.clone(), Sha256::digest(&client_data).to_vec()].concat();
        let signature = self.key.sign(&SystemRandom::new(), &signed).unwrap();
        json!({
            "id": b64(&self.credential_id),
            "rawId": b64(&self.credential_id),
            "type": "public-key",
            "response": {
                "authenticatorData": b64(&auth_data),
                "clientDataJSON": b64(&client_data),
                "signature": b64(signature.as_ref()),
                "userHandle": self.user_handle.as_deref().map(b64),
            },
            "extensions": {},
        })
    }
}

async fn passkeys_app(extra: &str) -> TestApp {
    app_with(&format!("public_url = \"{ORIGIN}\"\n{extra}")).await
}

impl TestApp {
    /// A request from the site, as a browser sends it.
    async fn site(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&str>,
        body: Value,
    ) -> Response {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        self.send(request.body(Body::from(body.to_string())).unwrap())
            .await
    }

    /// Registers `key` for the signed-in user; the answer's body.
    async fn add_passkey(&self, cookie: &str, key: &mut SoftKey, name: &str) -> Value {
        let started = self
            .site(
                Method::POST,
                "/api/auth/passkeys/register/start",
                Some(cookie),
                json!({}),
            )
            .await;
        assert_eq!(started.status(), StatusCode::OK);
        let started = body_json(started).await;
        assert_eq!(
            started["options"]["publicKey"]["authenticatorSelection"]["residentKey"],
            "preferred"
        );
        let credential = key.create(&started["options"], ORIGIN);
        let finished = self
            .site(
                Method::POST,
                "/api/auth/passkeys/register/finish",
                Some(cookie),
                json!({ "ceremonyId": started["ceremonyId"], "name": name, "credential": credential }),
            )
            .await;
        assert_eq!(finished.status(), StatusCode::OK);
        body_json(finished).await
    }

    /// The password step; the pending cookie and the answer.
    async fn password(&self, username: &str, password: &str) -> (String, Value) {
        let response = self
            .site(
                Method::POST,
                "/api/auth/login",
                None,
                json!({ "username": username, "password": password }),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_owned())
            .find(|c| c.starts_with("molcajete_mfa="))
            .unwrap_or_default();
        (cookie, body_json(response).await)
    }

    async fn passkey_audit(&self) -> Vec<(String, Value)> {
        self.state
            .db
            .list_audit_entries(&Default::default(), 200, 0)
            .await
            .unwrap()
            .into_iter()
            .map(|e| (e.action.clone(), serde_json::to_value(&e).unwrap()))
            .collect()
    }
}

fn session_cookie(response: &Response) -> Option<String> {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_owned())
        .find(|c| c.starts_with("molcajete_session=") && c.len() > "molcajete_session=".len())
}

#[tokio::test]
async fn a_passkey_as_the_second_step() {
    let app = passkeys_app("").await;
    let bob = app.login("bob", "bob-password").await;
    let mut key = SoftKey::new();
    let added = app.add_passkey(&bob, &mut key, "Laptop").await;
    assert_eq!(added["passkey"]["name"], "Laptop");
    assert_eq!(added["passkey"]["rpId"], HOST);
    let codes = added["recoveryCodes"].as_array().unwrap().clone();
    assert_eq!(
        codes.len(),
        10,
        "the first second factor brings recovery codes"
    );
    let me = body_json(app.get("/api/auth/me", Some(&bob)).await).await;
    assert_eq!(me["passkeyCount"], 1);

    // The password alone is not enough any more; the passkey is offered.
    let (pending, step) = app.password("bob", "bob-password").await;
    assert_eq!(step["mfa"], "verify");
    assert_eq!(step["methods"]["passkey"], true);
    assert_eq!(step["methods"]["totp"], false);
    assert_eq!(step["methods"]["recoveryCode"], true);
    let started = body_json(
        app.site(
            Method::POST,
            "/api/auth/login/passkey/start",
            Some(&pending),
            json!({}),
        )
        .await,
    )
    .await;
    // A tampered signature is refused.
    let mut forged = key.get(&started["options"], ORIGIN, UP_UV);
    forged["response"]["signature"] = json!(b64(&[0x30, 0x06, 0x02, 0x01, 0x01, 0x02, 0x01, 0x01]));
    let refused = app
        .site(
            Method::POST,
            "/api/auth/login/passkey/finish",
            Some(&pending),
            json!({ "ceremonyId": started["ceremonyId"], "credential": forged }),
        )
        .await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    // The ceremony was used up; a new one with the real answer works.
    let started = body_json(
        app.site(
            Method::POST,
            "/api/auth/login/passkey/start",
            Some(&pending),
            json!({}),
        )
        .await,
    )
    .await;
    let answer = key.get(&started["options"], ORIGIN, UP_UV);
    let signed_in = app
        .site(
            Method::POST,
            "/api/auth/login/passkey/finish",
            Some(&pending),
            json!({ "ceremonyId": started["ceremonyId"], "credential": answer }),
        )
        .await;
    assert_eq!(signed_in.status(), StatusCode::OK);
    assert!(session_cookie(&signed_in).is_some());
    // The same answer cannot be used again.
    let replayed = app
        .site(
            Method::POST,
            "/api/auth/login/passkey/finish",
            Some(&pending),
            json!({ "ceremonyId": started["ceremonyId"], "credential": answer }),
        )
        .await;
    assert_ne!(replayed.status(), StatusCode::OK);

    // Without user verification, a passkey is not a second factor.
    let (pending, _) = app.password("bob", "bob-password").await;
    let started = body_json(
        app.site(
            Method::POST,
            "/api/auth/login/passkey/start",
            Some(&pending),
            json!({}),
        )
        .await,
    )
    .await;
    let unverified = key.get(&started["options"], ORIGIN, 0x01);
    let refused = app
        .site(
            Method::POST,
            "/api/auth/login/passkey/finish",
            Some(&pending),
            json!({ "ceremonyId": started["ceremonyId"], "credential": unverified }),
        )
        .await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);

    // A recovery code still works for a passkey-only user.
    let (pending, _) = app.password("bob", "bob-password").await;
    let by_code = app
        .site(
            Method::POST,
            "/api/auth/login/totp",
            Some(&pending),
            json!({ "code": codes[0] }),
        )
        .await;
    assert_eq!(by_code.status(), StatusCode::OK);

    let actions = app.passkey_audit().await;
    assert!(actions.iter().any(|(a, _)| a == "mfa.passkey.add"));
    assert!(
        actions
            .iter()
            .any(|(a, e)| a == "login.failure" && e["changes"]["reason"] == "wrong_passkey")
    );
    assert!(
        actions
            .iter()
            .any(|(a, e)| a == "login.success" && e["changes"]["secondFactor"] == "passkey")
    );
}

#[tokio::test]
async fn a_passkey_alone_signs_local_users_in() {
    let app = passkeys_app("").await;
    let providers = body_json(
        app.site(Method::GET, "/api/auth/providers", None, Value::Null)
            .await,
    )
    .await;
    assert_eq!(providers["passkeys"], true);
    let bob = app.login("bob", "bob-password").await;
    let mut key = SoftKey::new();
    app.add_passkey(&bob, &mut key, "Phone").await;

    let sign_in = || {
        let app = &app;
        let started = app.site(Method::POST, "/api/auth/passkey/start", None, json!({}));
        async move {
            let started = body_json(started.await).await;
            assert!(
                started["options"]["publicKey"]["allowCredentials"]
                    .as_array()
                    .is_none_or(Vec::is_empty)
            );
            started
        }
    };
    let started = sign_in().await;
    let answer = key.get(&started["options"], ORIGIN, UP_UV);
    let signed_in = app
        .site(
            Method::POST,
            "/api/auth/passkey/finish",
            None,
            json!({ "ceremonyId": started["ceremonyId"], "credential": answer }),
        )
        .await;
    assert_eq!(signed_in.status(), StatusCode::OK);
    let session = session_cookie(&signed_in).unwrap();
    assert_eq!(body_json(signed_in).await["username"], "bob");
    assert_eq!(
        body_json(app.get("/api/auth/me", Some(&session)).await).await["username"],
        "bob"
    );
    assert!(
        app.passkey_audit()
            .await
            .iter()
            .any(|(a, e)| a == "login.success" && e["changes"]["source"] == "passkey")
    );

    // Someone else's passkey answering for bob's user handle is refused.
    let mut stranger = SoftKey::new();
    stranger.user_handle = key.user_handle.clone();
    let started = sign_in().await;
    let answer = stranger.get(&started["options"], ORIGIN, UP_UV);
    let refused = app
        .site(
            Method::POST,
            "/api/auth/passkey/finish",
            None,
            json!({ "ceremonyId": started["ceremonyId"], "credential": answer }),
        )
        .await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);

    // Only users with a local password: without one, they sign in where
    // their account comes from first.
    let bob_id = body_json(app.get("/api/auth/me", Some(&bob)).await).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    app.state
        .db
        .update_user(
            &bob_id,
            db::UserUpdate {
                password_hash: Some(auth::NO_PASSWORD),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let started = sign_in().await;
    let answer = key.get(&started["options"], ORIGIN, UP_UV);
    let refused = app
        .site(
            Method::POST,
            "/api/auth/passkey/finish",
            None,
            json!({ "ceremonyId": started["ceremonyId"], "credential": answer }),
        )
        .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn passkeys_work_only_at_their_address() {
    let app = passkeys_app(
        "[auth.webauthn]\norigins = [\"https://molcajete.test\", \"https://other.test\"]",
    )
    .await;
    let bob = app.login("bob", "bob-password").await;
    let mut key = SoftKey::new();
    app.add_passkey(&bob, &mut key, "Laptop").await;
    // At the other address the password step offers no passkey.
    let response = app
        .send(
            Request::post("/api/auth/login")
                .header(header::HOST, "other.test")
                .header(header::ORIGIN, "https://other.test")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "username": "bob", "password": "bob-password" }).to_string(),
                ))
                .unwrap(),
        )
        .await;
    let step = body_json(response).await;
    assert_eq!(step["methods"]["passkey"], false);
    assert_eq!(step["methods"]["passkeySetup"], true);
    // An answer made for one site is refused at the other.
    let started = body_json(
        app.site(Method::POST, "/api/auth/passkey/start", None, json!({}))
            .await,
    )
    .await;
    let answer = key.get(&started["options"], "https://other.test", UP_UV);
    let refused = app
        .site(
            Method::POST,
            "/api/auth/passkey/finish",
            None,
            json!({ "ceremonyId": started["ceremonyId"], "credential": answer }),
        )
        .await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    // A GET has no Origin: its Referer says where the page is, even when
    // a proxy rewrote Host.
    let status = app
        .send(
            Request::get("/api/auth/providers")
                .header(header::HOST, "internal.test")
                .header(header::REFERER, "https://other.test/#/connections")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(body_json(status).await["passkeys"], true);
    // Nowhere else at all.
    let elsewhere = app
        .send(
            Request::post("/api/auth/passkey/start")
                .header(header::HOST, "unknown.test")
                .header(header::ORIGIN, "https://unknown.test")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await;
    assert_eq!(elsewhere.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn required_users_can_set_up_a_passkey_while_signing_in() {
    let app = passkeys_app("[auth.mfa]\nrequired = true").await;
    let (pending, step) = app.password("bob", "bob-password").await;
    assert_eq!(step["mfa"], "enroll");
    assert_eq!(step["methods"]["passkeySetup"], true);
    let started = body_json(
        app.site(
            Method::POST,
            "/api/auth/login/passkey/register/start",
            Some(&pending),
            json!({}),
        )
        .await,
    )
    .await;
    let mut key = SoftKey::new();
    let credential = key.create(&started["options"], ORIGIN);
    let enrolled = app
        .site(
            Method::POST,
            "/api/auth/login/passkey/register/finish",
            Some(&pending),
            json!({ "ceremonyId": started["ceremonyId"], "name": "Phone", "credential": credential }),
        )
        .await;
    assert_eq!(enrolled.status(), StatusCode::OK);
    let session = session_cookie(&enrolled).unwrap();
    let body = body_json(enrolled).await;
    assert_eq!(body["passkeyCount"], 1);
    assert_eq!(body["recoveryCodes"].as_array().unwrap().len(), 10);

    // Required: the last passkey cannot be removed, but TOTP can be added
    // and turned off again while the passkey stays.
    let passkeys = body_json(app.get("/api/auth/passkeys", Some(&session)).await).await;
    let id = passkeys[0]["id"].as_str().unwrap().to_owned();
    let removed = app
        .site(
            Method::POST,
            &format!("/api/auth/passkeys/{id}/remove"),
            Some(&session),
            json!({}),
        )
        .await;
    assert_eq!(removed.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn totp_and_passkeys_share_the_recovery_codes() {
    let app = passkeys_app("").await;
    let bob = app.login("bob", "bob-password").await;
    let mut key = SoftKey::new();
    let codes = app.add_passkey(&bob, &mut key, "Laptop").await["recoveryCodes"].clone();

    // TOTP added later keeps the codes.
    let setup = body_json(
        app.site(Method::POST, "/api/auth/totp/setup", Some(&bob), json!({}))
            .await,
    )
    .await;
    let secret = crate::totp::base32_decode(setup["secret"].as_str().unwrap()).unwrap();
    let code = crate::totp::code_at(&secret, crate::totp::step_at(db::now_millis() / 1000));
    let confirmed = body_json(
        app.site(
            Method::POST,
            "/api/auth/totp/confirm",
            Some(&bob),
            json!({ "code": code }),
        )
        .await,
    )
    .await;
    assert_eq!(confirmed["recoveryCodes"], json!([]));
    // Turning TOTP off keeps the passkey and the codes.
    let off = app
        .site(
            Method::POST,
            "/api/auth/totp/disable",
            Some(&bob),
            json!({ "code": codes[0] }),
        )
        .await;
    assert_eq!(off.status(), StatusCode::NO_CONTENT);
    let status = body_json(app.get("/api/auth/totp", Some(&bob)).await).await;
    assert_eq!(status["enabled"], false);
    assert_eq!(status["passkeyCount"], 1);
    assert_eq!(status["recoveryCodesLeft"], 9);

    // Removing the last passkey takes a code, and turns two-step sign-in
    // off.
    let passkeys = body_json(app.get("/api/auth/passkeys", Some(&bob)).await).await;
    let path = format!(
        "/api/auth/passkeys/{}/remove",
        passkeys[0]["id"].as_str().unwrap()
    );
    let without = app.site(Method::POST, &path, Some(&bob), json!({})).await;
    assert_eq!(without.status(), StatusCode::BAD_REQUEST);
    let with = app
        .site(Method::POST, &path, Some(&bob), json!({ "code": codes[1] }))
        .await;
    assert_eq!(with.status(), StatusCode::NO_CONTENT);
    let status = body_json(app.get("/api/auth/totp", Some(&bob)).await).await;
    assert_eq!(status["passkeyCount"], 0);
    assert_eq!(status["recoveryCodesLeft"], 0);
    app.login("bob", "bob-password").await;
}

#[tokio::test]
async fn administrators_see_and_remove_passkeys() {
    let app = passkeys_app("").await;
    let admin = app.login("admin", "admin-password").await;
    let bob = app.login("bob", "bob-password").await;
    let mut first = SoftKey::new();
    let mut second = SoftKey::new();
    app.add_passkey(&bob, &mut first, "Laptop").await;
    app.add_passkey(&bob, &mut second, "Key").await;
    let bob_id = body_json(app.get("/api/auth/me", Some(&bob)).await).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let listed = body_json(
        app.get(&format!("/api/users/{bob_id}/passkeys"), Some(&admin))
            .await,
    )
    .await;
    assert_eq!(listed.as_array().unwrap().len(), 2);
    // bob cannot list someone else's.
    assert_eq!(
        app.get(&format!("/api/users/{bob_id}/passkeys"), Some(&bob))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let path = format!(
        "/api/users/{bob_id}/passkeys/{}",
        listed[0]["id"].as_str().unwrap()
    );
    let removed = app
        .json(Method::DELETE, &path, Some(&admin), json!({}))
        .await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    // Resetting removes the rest, and the recovery codes.
    let reset = app
        .json(
            Method::DELETE,
            &format!("/api/users/{bob_id}/totp"),
            Some(&admin),
            json!({}),
        )
        .await;
    assert_eq!(reset.status(), StatusCode::NO_CONTENT);
    let me = body_json(app.get("/api/auth/me", Some(&bob)).await).await;
    assert_eq!(me["passkeyCount"], 0);
    app.login("bob", "bob-password").await;
    assert!(
        app.passkey_audit()
            .await
            .iter()
            .any(|(a, e)| a == "mfa.passkey.remove" && e["targetName"] == "bob")
    );
}

#[tokio::test]
async fn passkeys_need_https_and_can_be_off() {
    let config: Config =
        ::toml::from_str("[server]\npublic_url = \"http://molcajete.test\"\n").unwrap();
    assert!(crate::webauthn::RelyingParties::new(&config).is_err());
    let off: Config = ::toml::from_str(
        "[server]\npublic_url = \"https://molcajete.test\"\n[auth.webauthn]\norigins = []\n",
    )
    .unwrap();
    assert!(
        crate::webauthn::RelyingParties::new(&off)
            .unwrap()
            .is_none()
    );
    let local: Config =
        ::toml::from_str("[auth.webauthn]\norigins = [\"http://localhost:8080\"]\n").unwrap();
    assert!(
        crate::webauthn::RelyingParties::new(&local)
            .unwrap()
            .is_some()
    );
}
