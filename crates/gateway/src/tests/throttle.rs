//! Failed sign-ins shared by replicas (`[auth.throttle] store =
//! "database"`), and administrators lifting lockouts.

use serde_json::{Value, json};

use super::*;

const SHARED: &str = "[auth.throttle]\nstore = \"database\"\nusername_failures = 3\n";

/// Another gateway on the same database and configuration, as a second
/// replica or the same one after a restart.
fn replica(app: &TestApp) -> Router {
    let config = app.state.config.clone();
    let db = app.state.db.clone();
    router(Arc::new(AppState {
        throttle: crate::throttle::LoginThrottle::new(&config.auth.throttle, Some(db.clone())),
        header_auth: None,
        webauthn: None,
        ironrdp: crate::ironrdp::Grants::default(),
        plugins: Default::default(),
        config,
        db,
        client_reports: false,
        tunnels: Default::default(),
        sessions: Default::default(),
        oidc: None,
        ldap: None,
    }))
}

async fn sign_in(router: &Router, username: &str, password: &str) -> StatusCode {
    let request = Request::post("/api/auth/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "username": username, "password": password }).to_string(),
        ))
        .unwrap();
    router.clone().oneshot(request).await.unwrap().status()
}

async fn throttled_entries(app: &TestApp) -> Vec<Value> {
    app.state
        .db
        .list_audit_entries(&Default::default(), 200, 0)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.action == "login.throttled")
        .map(|e| serde_json::to_value(&e).unwrap())
        .collect()
}

#[tokio::test]
async fn replicas_share_failures_and_lockouts() {
    let app = app_with(SHARED).await;
    let other = replica(&app);
    // Three failures, spread over the two replicas.
    assert_eq!(
        sign_in(&app.router, "bob", "wrong").await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        sign_in(&other, "bob", "wrong").await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        sign_in(&app.router, "Bob", "wrong").await,
        StatusCode::UNAUTHORIZED
    );
    // Both refuse now, even with the right password.
    assert_eq!(
        sign_in(&other, "bob", "bob-password").await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        sign_in(&app.router, "bob", "bob-password").await,
        StatusCode::TOO_MANY_REQUESTS
    );
    // The lockout is recorded once, whichever refused first.
    assert_eq!(throttled_entries(&app).await.len(), 1);
    // A restart forgets nothing.
    let restarted = replica(&app);
    assert_eq!(
        sign_in(&restarted, "bob", "bob-password").await,
        StatusCode::TOO_MANY_REQUESTS
    );
    // Others are not affected.
    assert_eq!(
        sign_in(&other, "admin", "admin-password").await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn in_memory_each_replica_counts_alone() {
    let app = app_with("[auth.throttle]\nusername_failures = 3\n").await;
    let other = replica(&app);
    assert!(!app.state.throttle.is_shared());
    // Four failures in all, two on each: over the limit together, but
    // each replica saw only two.
    for router in [&app.router, &other, &app.router, &other] {
        sign_in(router, "bob", "wrong").await;
    }
    assert_eq!(
        sign_in(&app.router, "bob", "bob-password").await,
        StatusCode::OK
    );
    assert_eq!(sign_in(&other, "bob", "bob-password").await, StatusCode::OK);
}

#[tokio::test]
async fn administrators_see_and_lift_lockouts() {
    for store in ["memory", "database"] {
        let app = app_with(&format!(
            "[auth.throttle]\nstore = \"{store}\"\nusername_failures = 3\n"
        ))
        .await;
        let admin = app.login("admin", "admin-password").await;
        for _ in 0..3 {
            sign_in(&app.router, "bob", "wrong").await;
        }
        assert_eq!(
            sign_in(&app.router, "bob", "bob-password").await,
            StatusCode::TOO_MANY_REQUESTS
        );
        let listed = body_json(app.get("/api/throttle", Some(&admin)).await).await;
        assert_eq!(listed["shared"], store == "database", "{store}");
        let lockouts = listed["lockouts"].as_array().unwrap();
        assert_eq!(lockouts.len(), 1, "{store}: {listed}");
        assert_eq!(lockouts[0]["kind"], "username");
        assert_eq!(lockouts[0]["key"], "bob");
        assert!(lockouts[0]["until"].as_i64().unwrap() > db::now_millis());

        // Only administrators.
        let bob_cookie = {
            let other = app_with("").await;
            other.login("bob", "bob-password").await
        };
        assert_eq!(
            app.get("/api/throttle", Some(&bob_cookie)).await.status(),
            StatusCode::UNAUTHORIZED
        );
        for bad in [
            json!({}),
            json!({ "username": "bob", "all": true }),
            json!({ "address": "nope" }),
        ] {
            let refused = app
                .json(Method::POST, "/api/throttle/clear", Some(&admin), bad)
                .await;
            assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{store}");
        }

        let cleared = app
            .json(
                Method::POST,
                "/api/throttle/clear",
                Some(&admin),
                json!({ "username": "BOB" }),
            )
            .await;
        assert_eq!(cleared.status(), StatusCode::OK);
        assert_eq!(body_json(cleared).await["failures"], 3, "{store}");
        assert_eq!(
            sign_in(&app.router, "bob", "bob-password").await,
            StatusCode::OK
        );
        let listed = body_json(app.get("/api/throttle", Some(&admin)).await).await;
        assert_eq!(listed["lockouts"], json!([]), "{store}");

        let all = app
            .json(
                Method::POST,
                "/api/throttle/clear",
                Some(&admin),
                json!({ "all": true }),
            )
            .await;
        assert_eq!(all.status(), StatusCode::OK);
        let unlocks: Vec<Value> = app
            .state
            .db
            .list_audit_entries(&Default::default(), 200, 0)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.action == "login.unlock")
            .map(|e| serde_json::to_value(&e).unwrap())
            .collect();
        assert_eq!(unlocks.len(), 2, "{store}");
        assert!(unlocks.iter().any(|e| e["changes"]["kind"] == "username"
            && e["changes"]["key"] == "bob"
            && e["actorName"] == "admin"));
    }
}
