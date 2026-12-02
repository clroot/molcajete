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
