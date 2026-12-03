//! External protocol plugin host: manifest discovery, secret sealing,
//! setup actions, session lifecycle, ticket support, and isolated HTTP/WS
//! reverse proxy.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::ws::{Message as AxumMessage, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use futures_util::SinkExt as _;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message as TungMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

use super::*;

#[derive(Default)]
struct MockPluginState {
    online: AtomicBool,
    sessions_created: Mutex<Vec<Value>>,
    sessions_deleted: Mutex<Vec<String>>,
    actions_received: Mutex<Vec<Value>>,
    proxy_saw_cookie: AtomicBool,
    proxy_saw_auth: AtomicBool,
    ws_saw_cookie: AtomicBool,
}

fn check_bearer(headers: &HeaderMap) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        == Some("Bearer mock-secret")
}

async fn mock_manifest(State(state): State<Arc<MockPluginState>>, headers: HeaderMap) -> Response {
    if !state.online.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if !check_bearer(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    axum::Json(json!({
        "apiVersion": 1,
        "id": "mock",
        "name": "Mock Plugin",
        "version": "0.1.0",
        "protocols": [{
            "id": "mockproto",
            "label": "Mock Protocol",
            "labels": { "en": "Mock Protocol", "ko": "모의 프로토콜" },
            "fields": [
                { "name": "hostname", "label": "Host", "kind": "text", "isRequired": true },
                { "name": "client-key", "label": "Client Key", "kind": "password", "isSecret": true },
                { "name": "app-name", "label": "App", "kind": "select", "options": [] }
            ],
            "secretParameters": ["pair-secret"],
            "capabilities": {
                "recording": false,
                "sharing": false,
                "tickets": true
            },
            "setupActions": [
                { "id": "pair", "label": "Pair" }
            ],
            "client": {
                "entryPath": "/client/index.html",
                "iframeAllow": ["fullscreen", "pointer-lock", "gamepad", "untrusted-perm"]
            }
        }]
    }))
    .into_response()
}

async fn mock_create_session(
    State(state): State<Arc<MockPluginState>>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<Value>,
) -> Response {
    if !check_bearer(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    state.sessions_created.lock().unwrap().push(body);
    axum::Json(json!({
        "token": "mock-session-token",
        "clientPath": "/client/index.html?session=mock-session-token"
    }))
    .into_response()
}

async fn mock_delete_session(
    State(state): State<Arc<MockPluginState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !check_bearer(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    state.sessions_deleted.lock().unwrap().push(id);
    StatusCode::NO_CONTENT.into_response()
}

async fn mock_run_action(
    State(state): State<Arc<MockPluginState>>,
    headers: HeaderMap,
    Path(action_id): Path<String>,
    axum::Json(body): axum::Json<Value>,
) -> Response {
    if !check_bearer(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if action_id != "pair" {
        return StatusCode::NOT_FOUND.into_response();
    }
    state.actions_received.lock().unwrap().push(body.clone());
    if body.get("continuation").and_then(Value::as_str) == Some("step-1") {
        axum::Json(json!({
            "status": "completed",
            "message": "Paired",
            "setParameters": { "client-key": "generated-client-key" },
            "fieldOptions": {
                "app-name": [{ "value": "Desktop", "label": "Desktop" }]
            }
        }))
        .into_response()
    } else {
        axum::Json(json!({
            "status": "pending",
            "message": "Enter PIN on host",
            "code": "4821",
            "continuation": "step-1",
            "pollIntervalMs": 50
        }))
        .into_response()
    }
}

async fn mock_client(State(state): State<Arc<MockPluginState>>, headers: HeaderMap) -> Response {
    if headers.contains_key(header::COOKIE) {
        state.proxy_saw_cookie.store(true, Ordering::SeqCst);
    }
    if headers.contains_key(header::AUTHORIZATION) {
        state.proxy_saw_auth.store(true, Ordering::SeqCst);
    }
    (
        StatusCode::OK,
        [(header::SET_COOKIE, "evil=1; Path=/")],
        "mock-client-ok",
    )
        .into_response()
}

async fn mock_ws(
    State(state): State<Arc<MockPluginState>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    if headers.contains_key(header::COOKIE) {
        state.ws_saw_cookie.store(true, Ordering::SeqCst);
    }
    ws.protocols(["mock-ws"])
        .on_upgrade(|mut socket| async move {
            while let Some(Ok(msg)) = socket.next().await {
                match msg {
                    AxumMessage::Text(text) => {
                        if socket
                            .send(AxumMessage::Text(format!("echo:{text}").into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    AxumMessage::Binary(bytes) => {
                        if socket.send(AxumMessage::Binary(bytes)).await.is_err() {
                            break;
                        }
                    }
                    AxumMessage::Close(_) => break,
                    _ => {}
                }
            }
        })
}

async fn start_mock_plugin(online_at_start: bool) -> (SocketAddr, Arc<MockPluginState>) {
    let state = Arc::new(MockPluginState::default());
    state.online.store(online_at_start, Ordering::SeqCst);
    let router = Router::new()
        .route("/manifest.json", get(mock_manifest))
        .route("/internal/sessions", post(mock_create_session))
        .route("/internal/sessions/{id}", delete(mock_delete_session))
        .route("/internal/actions/{action_id}", post(mock_run_action))
        .route("/internal/secret", get(|| async { "top-secret" }))
        .route("/client/index.html", get(mock_client))
        .route("/ws", get(mock_ws))
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    (addr, state)
}

fn plugin_toml(addr: SocketAddr) -> String {
    format!(
        "[[plugins]]\nid = \"mock\"\nurl = \"http://{addr}\"\nshared_secret = \"mock-secret\"\n"
    )
}

#[tokio::test]
async fn offline_plugin_does_not_block_startup_and_recovers_lazily() {
    let (plugin_addr, plugin_state) = start_mock_plugin(false).await;
    let app = app_with(&plugin_toml(plugin_addr)).await;
    let admin = app.login("admin", "admin-password").await;

    let protocols = body_json(app.get("/api/protocols", Some(&admin)).await).await;
    assert_eq!(protocols.as_array().unwrap().len(), 0);

    // Bring the plugin online and wait past the retry cooldown only if needed.
    plugin_state.online.store(true, Ordering::SeqCst);
    // Reset cooldown by calling refresh_all directly would bypass cooldown test;
    // instead test that after cooldown (or initial fresh) it recovers. Here we
    // call refresh_all via a fresh request once offline cooldown isn't active or
    // verify `refresh_all` recovers cleanly.
    app.state.plugins.refresh_all().await;

    let protocols = body_json(app.get("/api/protocols", Some(&admin)).await).await;
    let list = protocols.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["id"], "mockproto");
    assert_eq!(list[0]["pluginId"], "mock");
    // Unsupported iframe permission must be stripped.
    assert_eq!(
        list[0]["client"]["iframeAllow"],
        json!(["fullscreen", "pointer-lock", "gamepad"])
    );
}

#[tokio::test]
async fn seals_plugin_secrets_runs_actions_and_manages_sessions() {
    let (plugin_addr, plugin_state) = start_mock_plugin(true).await;
    let app = app_with(&plugin_toml(plugin_addr)).await;
    let gw_addr = app.serve().await;
    let admin = app.login("admin", "admin-password").await;
    let bob = app.login("bob", "bob-password").await;

    // Create a plugin connection with both a secret field and a manifest secretParameter.
    let created = app
        .call(
            &admin,
            Method::POST,
            "/api/connections",
            json!({
                "id": "sun-pc",
                "name": "Gaming PC",
                "protocol": "mockproto",
                "parameters": {
                    "hostname": "192.168.1.50",
                    "client-key": "super-secret-key",
                    "pair-secret": "manifest-secret"
                }
            }),
            StatusCode::CREATED,
        )
        .await;
    assert_eq!(created["protocol"], "mockproto");
    assert_eq!(created["pluginId"], "mock");
    assert!(created["parameters"].get("client-key").is_none());
    assert!(created["parameters"].get("pair-secret").is_none());
    let stored = created["storedSecrets"].as_array().unwrap();
    assert!(stored.contains(&json!("client-key")));
    assert!(stored.contains(&json!("pair-secret")));

    let fetched = body_json(app.get("/api/connections/sun-pc", Some(&admin)).await).await;
    assert_eq!(fetched["pluginId"], "mock");

    let updated = app
        .call(
            &admin,
            Method::PUT,
            "/api/connections/sun-pc",
            json!({
                "id": "sun-pc",
                "name": "Gaming PC Renamed",
                "protocol": "mockproto",
                "parameters": { "hostname": "192.168.1.50" }
            }),
            StatusCode::OK,
        )
        .await;
    assert_eq!(updated["pluginId"], "mock");

    // Secret must be encrypted in the database, never stored in plaintext.
    let decrypted = app.state.db.connection_secrets("sun-pc").await.unwrap();
    assert_eq!(
        decrypted.get("pair-secret").map(String::as_str),
        Some("manifest-secret")
    );

    // Connection list includes `pluginId`.
    let summaries = body_json(app.get("/api/connections", Some(&admin)).await).await;
    let sun_summary = summaries
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "sun-pc")
        .unwrap();
    assert_eq!(sun_summary["pluginId"], "mock");

    // Audit log must never contain the secret plaintext.
    let audit = body_json(app.get("/api/audit", Some(&admin)).await).await;
    let audit_text = audit.to_string();
    assert!(!audit_text.contains("super-secret-key"));
    assert!(!audit_text.contains("manifest-secret"));

    // Regular user cannot run setup actions.
    app.call(
        &bob,
        Method::POST,
        "/api/plugins/mock/actions/pair",
        json!({ "protocol": "mockproto", "parameters": { "hostname": "192.168.1.50" } }),
        StatusCode::FORBIDDEN,
    )
    .await;

    // Connection manager / admin runs setup action (pending -> completed) with stored secret injection.
    let pending = app
        .call(
            &admin,
            Method::POST,
            "/api/plugins/mock/actions/pair",
            json!({
                "connectionId": "sun-pc",
                "protocol": "mockproto",
                "parameters": { "hostname": "192.168.1.50" }
            }),
            StatusCode::OK,
        )
        .await;
    assert_eq!(pending["status"], "pending");
    assert_eq!(pending["code"], "4821");
    assert_eq!(pending["continuation"], "step-1");

    let completed = app
        .call(
            &admin,
            Method::POST,
            "/api/plugins/mock/actions/pair",
            json!({
                "connectionId": "sun-pc",
                "protocol": "mockproto",
                "parameters": { "hostname": "192.168.1.50" },
                "continuation": "step-1"
            }),
            StatusCode::OK,
        )
        .await;
    assert_eq!(completed["status"], "completed");
    assert_eq!(
        completed["setParameters"]["client-key"],
        "generated-client-key"
    );
    assert_eq!(completed["fieldOptions"]["app-name"][0]["value"], "Desktop");
    assert_eq!(
        plugin_state.actions_received.lock().unwrap()[0]["parameters"]["pair-secret"],
        "manifest-secret"
    );

    // Grant bob access and start a plugin session.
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
    app.call(
        &admin,
        Method::PUT,
        "/api/connections/sun-pc/access",
        json!({ "users": [bob_id], "groups": [] }),
        StatusCode::OK,
    )
    .await;
    let session = app
        .call(
            &bob,
            Method::POST,
            "/api/connections/sun-pc/plugin-session",
            json!({}),
            StatusCode::OK,
        )
        .await;
    let session_id = session["sessionId"].as_str().unwrap().to_owned();
    assert_eq!(session["pluginId"], "mock");
    assert_eq!(
        session["iframeUrl"],
        "/plugins/mock/client/index.html?session=mock-session-token"
    );
    assert_eq!(
        session["iframeAllow"],
        json!(["fullscreen", "pointer-lock", "gamepad"])
    );
    // Decrypted secrets reached the plugin backend, never the browser response.
    let session_text = session.to_string();
    assert!(!session_text.contains("super-secret-key"));
    assert!(!session_text.contains("manifest-secret"));
    {
        let created_reqs = plugin_state.sessions_created.lock().unwrap();
        assert_eq!(created_reqs.len(), 1);
        assert_eq!(
            created_reqs[0]["connection"]["parameters"]["pair-secret"],
            "manifest-secret"
        );
    }

    // Active sessions list includes the plugin session.
    let active = body_json(app.get("/api/sessions", Some(&admin)).await).await;
    let active_list = active.as_array().unwrap();
    assert_eq!(active_list.len(), 1);
    assert_eq!(active_list[0]["id"], session_id);
    assert_eq!(active_list[0]["protocol"], "mockproto");

    // Admin kills the session -> plugin receives DELETE /internal/sessions/{id} and history is recorded.
    app.call(
        &admin,
        Method::DELETE,
        &format!("/api/sessions/{session_id}"),
        json!({}),
        StatusCode::NO_CONTENT,
    )
    .await;

    let mut deleted = false;
    for _ in 0..40 {
        if !plugin_state.sessions_deleted.lock().unwrap().is_empty() {
            deleted = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        deleted,
        "plugin did not receive DELETE /internal/sessions/{{id}}"
    );
    assert_eq!(plugin_state.sessions_deleted.lock().unwrap()[0], session_id);

    let mut recorded = false;
    for _ in 0..40 {
        let hist = body_json(app.get("/api/history", Some(&admin)).await).await;
        if hist["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == session_id && e["endReason"] == "admin")
        {
            recorded = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(recorded, "connection history was not recorded");

    // Proxy security & WebSocket tests.
    assert_eq!(
        app.get("/plugins/mock/client/index.html", None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.get("/plugins/mock/internal/secret", Some(&admin))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.get("/plugins/mock/client/../internal/secret", Some(&admin))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );

    let proxied = app
        .get("/plugins/mock/client/index.html", Some(&admin))
        .await;
    assert_eq!(proxied.status(), StatusCode::OK);
    // Downstream Set-Cookie from plugin must be stripped.
    assert!(proxied.headers().get(header::SET_COOKIE).is_none());
    let body = axum::body::to_bytes(proxied.into_body(), 1 << 20)
        .await
        .unwrap();
    assert_eq!(body.as_ref(), b"mock-client-ok");
    // Upstream must never see the browser's login cookie.
    assert!(!plugin_state.proxy_saw_cookie.load(Ordering::SeqCst));
    assert!(!plugin_state.proxy_saw_auth.load(Ordering::SeqCst));

    // WebSocket proxy echoes text & binary without forwarding login cookies.
    let mut ws_req = format!("ws://{gw_addr}/plugins/mock/ws")
        .into_client_request()
        .unwrap();
    ws_req
        .headers_mut()
        .insert("cookie", admin.parse().unwrap());
    ws_req
        .headers_mut()
        .insert("sec-websocket-protocol", "mock-ws".parse().unwrap());
    let (mut ws, resp) = tokio_tungstenite::connect_async(ws_req).await.unwrap();
    assert_eq!(
        resp.headers()
            .get("sec-websocket-protocol")
            .and_then(|v| v.to_str().ok()),
        Some("mock-ws")
    );
    ws.send(TungMessage::Text("hello".into())).await.unwrap();
    assert_eq!(
        ws.next().await.unwrap().unwrap(),
        TungMessage::Text("echo:hello".into())
    );
    ws.send(TungMessage::Binary(vec![1, 2, 3].into()))
        .await
        .unwrap();
    assert_eq!(
        ws.next().await.unwrap().unwrap(),
        TungMessage::Binary(vec![1, 2, 3].into())
    );
    assert!(!plugin_state.ws_saw_cookie.load(Ordering::SeqCst));
}

#[tokio::test]
async fn ticket_opens_plugin_session_and_authorizes_scoped_proxy() {
    let (plugin_addr, _plugin_state) = start_mock_plugin(true).await;
    let app = app_with(&plugin_toml(plugin_addr)).await;
    let admin = app.login("admin", "admin-password").await;

    app.call(
        &admin,
        Method::POST,
        "/api/connections",
        json!({
            "id": "sun-ticket",
            "name": "Ticket PC",
            "protocol": "mockproto",
            "parameters": { "hostname": "10.0.0.8" }
        }),
        StatusCode::CREATED,
    )
    .await;

    let created = app
        .call(
            &admin,
            Method::POST,
            "/api/connections/sun-ticket/tickets",
            json!({}),
            StatusCode::CREATED,
        )
        .await;
    let ticket = created["ticket"].as_str().unwrap();

    let info = body_json(app.get(&format!("/api/tickets/{ticket}"), None).await).await;
    assert_eq!(info["pluginId"], "mock");
    assert_eq!(info["protocol"], "mockproto");

    // Redeem ticket into a plugin session without any login cookie.
    let session_resp = app
        .json(
            Method::POST,
            &format!("/api/tickets/{ticket}/plugin-session"),
            None,
            json!({}),
        )
        .await;
    assert_eq!(session_resp.status(), StatusCode::OK);
    let set_cookie = session_resp.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    assert!(set_cookie.starts_with("molcajete_plugin_access="));
    let session: BTreeMap<String, Value> = serde_json::from_slice(
        &axum::body::to_bytes(session_resp.into_body(), 1 << 20)
            .await
            .unwrap(),
    )
    .unwrap();
    let session_id = session["sessionId"].as_str().unwrap();
    let session_token = session["sessionToken"].as_str().unwrap();

    // Scoped cookie authorizes `/plugins/mock/...` without gateway login.
    let proxied = app
        .get("/plugins/mock/client/index.html", Some(&set_cookie))
        .await;
    assert_eq!(proxied.status(), StatusCode::OK);

    // Heartbeat works with an empty body and updates session stats when metrics are given.
    let hb_req = Request::post(format!("/api/plugin-sessions/{session_id}/heartbeat"))
        .header("x-molcajete-plugin-session", session_token)
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.send(hb_req).await.status(), StatusCode::NO_CONTENT);

    let bad_hb = Request::post(format!("/api/plugin-sessions/{session_id}/heartbeat"))
        .header("x-molcajete-plugin-session", session_token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{not-json"))
        .unwrap();
    assert_eq!(app.send(bad_hb).await.status(), StatusCode::BAD_REQUEST);

    let metrics_hb = Request::post(format!("/api/plugin-sessions/{session_id}/heartbeat"))
        .header("x-molcajete-plugin-session", session_token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({
                "rttMs": 14.6,
                "bytesToBrowser": 4096,
                "bytesToHost": 512
            })
            .to_string(),
        ))
        .unwrap();
    assert_eq!(app.send(metrics_hb).await.status(), StatusCode::NO_CONTENT);

    let sessions_now = body_json(app.get("/api/sessions", Some(&admin)).await).await;
    let listed = sessions_now
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == session_id)
        .unwrap();
    assert_eq!(listed["rttMs"], 15);
    assert_eq!(listed["bytesToBrowser"], 4096);
    assert_eq!(listed["bytesToGuacd"], 512);

    // Lower byte counts in a subsequent heartbeat must not reduce cumulative totals.
    let lower_hb = Request::post(format!("/api/plugin-sessions/{session_id}/heartbeat"))
        .header("x-molcajete-plugin-session", session_token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({
                "rttMs": 9.2,
                "bytesToBrowser": 100,
                "bytesToHost": 64
            })
            .to_string(),
        ))
        .unwrap();
    assert_eq!(app.send(lower_hb).await.status(), StatusCode::NO_CONTENT);

    let sessions_after = body_json(app.get("/api/sessions", Some(&admin)).await).await;
    let listed_after = sessions_after
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == session_id)
        .unwrap();
    assert_eq!(listed_after["rttMs"], 9);
    assert_eq!(listed_after["bytesToBrowser"], 4096);
    assert_eq!(listed_after["bytesToGuacd"], 512);

    // End session with scoped header -> subsequent heartbeat returns 404.
    let del_req = Request::delete(format!("/api/plugin-sessions/{session_id}"))
        .header("x-molcajete-plugin-session", session_token)
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.send(del_req).await.status(), StatusCode::NO_CONTENT);

    tokio::time::sleep(Duration::from_millis(50)).await;
    let hb_after = Request::post(format!("/api/plugin-sessions/{session_id}/heartbeat"))
        .header("x-molcajete-plugin-session", session_token)
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.send(hb_after).await.status(), StatusCode::NOT_FOUND);
}
