//! Users named by an authenticating proxy (`[header_auth]`), end to end.

use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

use super::*;

const PROXY: &str = "10.0.0.2:40000";
const STRANGER: &str = "192.0.2.50:40000";

async fn proxied(extra: &str) -> TestApp {
    app_with(&format!(
        "[header_auth]\ntrusted_proxies = [\"10.0.0.2\", \"127.0.0.1\"]\n\
         groups_header = \"Remote-Groups\"\n\
         logout_url = \"https://auth.example/logout\"\n{extra}\n"
    ))
    .await
}

/// A request from `peer` with `headers`.
fn request(
    method: Method,
    path: &str,
    peer: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let mut request = match body {
        Some(body) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => builder.body(Body::empty()),
    }
    .unwrap();
    let peer: SocketAddr = peer.parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(peer));
    request
}

impl TestApp {
    async fn me_as(&self, peer: &str, headers: &[(&str, &str)]) -> Response {
        self.send(request(Method::GET, "/api/auth/me", peer, headers, None))
            .await
    }

    async fn actions(&self) -> Vec<(String, Value)> {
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

#[tokio::test]
async fn the_proxy_names_the_user() {
    let app =
        proxied("admin_groups = [\"ops-admins\"]\nsync_groups = true\ncreate_groups = true").await;
    let me = app
        .me_as(
            PROXY,
            &[
                ("remote-user", "carol"),
                ("remote-groups", "ops-admins, staff"),
            ],
        )
        .await;
    assert_eq!(me.status(), StatusCode::OK);
    let me = body_json(me).await;
    assert_eq!(me["username"], "carol");
    assert_eq!(me["role"], "admin");
    assert_eq!(me["hasPassword"], false);
    // Two-step sign-in is the proxy's.
    assert_eq!(me["passwordSignIn"], false);

    // Later requests: the same user, signed in once.
    for _ in 0..3 {
        let again = body_json(
            app.me_as(
                PROXY,
                &[
                    ("remote-user", "carol"),
                    ("remote-groups", "staff,ops-admins"),
                ],
            )
            .await,
        )
        .await;
        assert_eq!(again["id"], me["id"]);
    }
    let actions = app.actions().await;
    let sign_ins: Vec<&Value> = actions
        .iter()
        .filter(|(a, _)| a == "login.success")
        .map(|(_, e)| e)
        .collect();
    assert_eq!(sign_ins.len(), 1, "{sign_ins:?}");
    assert_eq!(sign_ins[0]["changes"]["source"], "header");
    assert!(actions.iter().any(|(a, _)| a == "header.user.create"));

    // Other groups at the proxy apply at once.
    let demoted = body_json(
        app.me_as(
            PROXY,
            &[("remote-user", "carol"), ("remote-groups", "staff")],
        )
        .await,
    )
    .await;
    assert_eq!(demoted["role"], "user");
    assert!(
        app.actions()
            .await
            .iter()
            .any(|(a, _)| a == "header.user.role")
    );
}

#[tokio::test]
async fn only_the_trusted_proxies_are_believed() {
    let app = proxied("").await;
    // Anyone else's header is ignored: no cookie, no user.
    assert_eq!(
        app.me_as(STRANGER, &[("remote-user", "admin")])
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    // From the proxy without the header, the cookie applies.
    let bob = app.login("bob", "bob-password").await;
    let me = app.me_as(PROXY, &[("cookie", &bob)]).await;
    assert_eq!(body_json(me).await["username"], "bob");
    // With it, the header wins over the cookie.
    let me = app
        .me_as(PROXY, &[("cookie", &bob), ("remote-user", "admin")])
        .await;
    let me = body_json(me).await;
    assert_eq!(me["username"], "admin");
    // The local admin was linked: the proxy vouched for them.
    assert!(
        app.actions()
            .await
            .iter()
            .any(|(a, _)| a == "header.user.link")
    );
    // An empty header is no header.
    let me = app
        .me_as(PROXY, &[("cookie", &bob), ("remote-user", " ")])
        .await;
    assert_eq!(body_json(me).await["username"], "bob");
}

#[tokio::test]
async fn disabled_and_unknown_users_are_refused() {
    let app = proxied("auto_create_users = false").await;
    let unknown = app.me_as(PROXY, &[("remote-user", "mallory")]).await;
    assert_eq!(unknown.status(), StatusCode::FORBIDDEN);
    // bob exists here.
    assert_eq!(
        app.me_as(PROXY, &[("remote-user", "bob")]).await.status(),
        StatusCode::OK
    );
    let admin = app.login("admin", "admin-password").await;
    let users = body_json(app.get("/api/users", Some(&admin)).await).await;
    let bob_id = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "bob")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let disabled = app
        .json(
            Method::PUT,
            &format!("/api/users/{bob_id}"),
            Some(&admin),
            json!({ "disabled": true }),
        )
        .await;
    assert_eq!(disabled.status(), StatusCode::OK);
    // Refused at once, although bob was seen a moment ago.
    assert_eq!(
        app.me_as(PROXY, &[("remote-user", "bob")]).await.status(),
        StatusCode::FORBIDDEN
    );
    let invalid = app.me_as(PROXY, &[("remote-user", "a/b")]).await;
    assert_eq!(invalid.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn signing_out_goes_to_the_proxy_and_changes_stay_same_origin() {
    let app = proxied("").await;
    let logout = app
        .send(request(
            Method::POST,
            "/api/auth/logout",
            PROXY,
            &[("remote-user", "carol")],
            None,
        ))
        .await;
    assert_eq!(logout.status(), StatusCode::OK);
    assert_eq!(
        body_json(logout).await["logoutUrl"],
        "https://auth.example/logout"
    );
    // The proxy's cookie authenticates the browser on its own, so another
    // site's form must not act as the user.
    let forged = app
        .send(request(
            Method::POST,
            "/api/tokens",
            PROXY,
            &[
                ("remote-user", "carol"),
                ("host", "molcajete.example"),
                ("origin", "https://evil.example"),
            ],
            Some(json!({ "name": "x", "expiresAt": db::now_millis() + 60_000 })),
        ))
        .await;
    assert_eq!(forged.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_tunnel_takes_the_proxys_user() {
    let app = proxied("").await;
    let addr = app.serve().await;
    let open = |user: Option<&'static str>| async move {
        let mut request = format!("ws://{addr}/websocket-tunnel?connection=granted")
            .into_client_request()
            .unwrap();
        let headers = request.headers_mut();
        headers.insert("sec-websocket-protocol", "guacamole".parse().unwrap());
        if let Some(user) = user {
            headers.insert("remote-user", user.parse().unwrap());
        }
        tokio_tungstenite::connect_async(request).await
    };
    // The gateway's peer here is 127.0.0.1, one of the trusted proxies.
    assert!(open(Some("bob")).await.is_ok());
    let refused = open(None).await.unwrap_err();
    assert!(refused.to_string().contains("401"), "{refused}");
}

// ---------------------------------------------------------------------------
// A signed JWT, as Cloudflare Access sends it.

mod jwt {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::routing::get;
    use jsonwebtoken::{EncodingKey, Header};
    use openidconnect::core::{CoreJsonWebKeySet, CoreRsaPrivateSigningKey};
    use openidconnect::{JsonWebKeyId, PrivateSigningKey as _};

    use super::*;

    const KEY_PEM: &str = include_str!("../oidc/test-signing-key.pem");
    const TEAM: &str = "https://team.cloudflareaccess.com";
    const AUD: &str = "32eafc7626e974616deaf0dc3ce63d7bcbed58a2731e84d06bc3cdf1b53c4228";
    const HEADER: &str = "cf-access-jwt-assertion";

    /// Serves the signing key as a JWK set; counts the fetches.
    async fn jwks() -> (String, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/cdn-cgi/access/certs",
            listener.local_addr().unwrap()
        );
        let key = CoreRsaPrivateSigningKey::from_pem(KEY_PEM, Some(JsonWebKeyId::new("k1".into())))
            .unwrap();
        let set = CoreJsonWebKeySet::new(vec![key.as_verification_key()]);
        let fetches = Arc::new(AtomicUsize::new(0));
        let counter = fetches.clone();
        let app = Router::new().route(
            "/cdn-cgi/access/certs",
            get(move || {
                counter.fetch_add(1, Ordering::Relaxed);
                let set = set.clone();
                async move { axum::Json(set) }
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, fetches)
    }

    fn token(kid: &str, claims: Value) -> String {
        let mut header = Header::new(jsonwebtoken::Algorithm::RS256);
        header.kid = Some(kid.into());
        let key = EncodingKey::from_rsa_pem(KEY_PEM.as_bytes()).unwrap();
        jsonwebtoken::encode(&header, &claims, &key).unwrap()
    }

    fn claims(sub: &str, email: &str) -> Value {
        let now = db::now_millis() / 1000;
        json!({
            "aud": [AUD],
            "email": email,
            "exp": now + 600,
            "iat": now,
            "nbf": now,
            "iss": TEAM,
            "type": "app",
            "identity_nonce": "nonce",
            "sub": sub,
            "country": "KR",
            "custom": { "groups": ["molcajete-admins", "staff"] },
        })
    }

    async fn cloudflare(extra: &str) -> (TestApp, Arc<AtomicUsize>) {
        let (url, fetches) = jwks().await;
        let app = app_with(&format!(
            "[header_auth]\nlogout_url = \"{TEAM}/cdn-cgi/access/logout\"\n\
             admin_groups = [\"molcajete-admins\"]\n{extra}\n\
             [header_auth.jwt]\njwks_url = \"{url}\"\nissuer = \"{TEAM}\"\n\
             audience = \"{AUD}\"\ngroups_claim = \"custom.groups\"\n"
        ))
        .await;
        (app, fetches)
    }

    #[tokio::test]
    async fn a_valid_token_names_the_user_from_anywhere() {
        let (app, fetches) = cloudflare("").await;
        let ada = token("k1", claims("sub-ada", "ada@example.com"));
        // No trusted_proxies: the signature is the proof, whatever the peer.
        let me = app.me_as(STRANGER, &[(HEADER, &ada)]).await;
        assert_eq!(me.status(), StatusCode::OK);
        let me = body_json(me).await;
        assert_eq!(me["username"], "ada@example.com");
        assert_eq!(me["role"], "admin");
        // The same person with another address keeps the account.
        let renamed = token("k1", claims("sub-ada", "ada@new.example.com"));
        let again = body_json(app.me_as(PROXY, &[(HEADER, &renamed)]).await).await;
        assert_eq!(again["id"], me["id"]);
        assert_eq!(again["username"], "ada@new.example.com");
        // Keys are fetched once.
        assert_eq!(fetches.load(Ordering::Relaxed), 1);
        let created = app
            .actions()
            .await
            .into_iter()
            .find(|(a, _)| a == "header.user.create")
            .unwrap()
            .1;
        assert_eq!(created["changes"]["issuer"], TEAM);
        assert_eq!(created["changes"]["subject"], "sub-ada");
        // Without the header, the cookie applies.
        let bob = app.login("bob", "bob-password").await;
        let me = app.me_as(STRANGER, &[("cookie", &bob)]).await;
        assert_eq!(body_json(me).await["username"], "bob");
        // A plain user header means nothing in JWT mode.
        assert_eq!(
            app.me_as(STRANGER, &[("remote-user", "admin")])
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn tokens_that_do_not_check_out_are_refused() {
        let (app, fetches) = cloudflare("").await;
        let refused = |token: String| {
            let app = &app;
            async move { app.me_as(STRANGER, &[(HEADER, &token)]).await.status() }
        };
        let mut wrong_aud = claims("s", "a@example.com");
        wrong_aud["aud"] = json!(["another-application"]);
        let mut wrong_iss = claims("s", "a@example.com");
        wrong_iss["iss"] = json!("https://evil.cloudflareaccess.com");
        let mut expired = claims("s", "a@example.com");
        expired["exp"] = json!(db::now_millis() / 1000 - 3600);
        let mut service = claims("", "");
        service.as_object_mut().unwrap().remove("email");
        for token in [
            token("k1", wrong_aud),
            token("k1", wrong_iss),
            token("k1", expired),
            token("k1", service),
            "not.a.token".to_owned(),
        ] {
            assert_eq!(refused(token).await, StatusCode::UNAUTHORIZED);
        }
        // Signed with another key.
        let other = jsonwebtoken::encode(
            &{
                let mut h = Header::new(jsonwebtoken::Algorithm::HS256);
                h.kid = Some("k1".into());
                h
            },
            &claims("s", "a@example.com"),
            &EncodingKey::from_secret(b"guess"),
        )
        .unwrap();
        assert_eq!(refused(other).await, StatusCode::UNAUTHORIZED);
        // An unknown key id fetches the keys again, but not more than once
        // a minute.
        let before = fetches.load(Ordering::Relaxed);
        for _ in 0..3 {
            assert_eq!(
                refused(token("k2", claims("s", "a@example.com"))).await,
                StatusCode::UNAUTHORIZED
            );
        }
        assert!(fetches.load(Ordering::Relaxed) <= before + 1);
    }

    #[tokio::test]
    async fn trusted_proxies_still_apply_when_given() {
        let (app, _) = cloudflare("trusted_proxies = [\"10.0.0.2\"]").await;
        let ada = token("k1", claims("sub-ada", "ada@example.com"));
        assert_eq!(
            app.me_as(STRANGER, &[(HEADER, &ada)]).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            app.me_as(PROXY, &[(HEADER, &ada)]).await.status(),
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn the_proxys_keys_being_unreachable_is_not_the_users_fault() {
        let app = app_with(&format!(
            "[header_auth]\n[header_auth.jwt]\njwks_url = \"http://127.0.0.1:1/certs\"\n\
             issuer = \"{TEAM}\"\naudience = \"{AUD}\"\n"
        ))
        .await;
        let ada = token("k1", claims("sub-ada", "ada@example.com"));
        assert_eq!(
            app.me_as(STRANGER, &[(HEADER, &ada)]).await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
}
