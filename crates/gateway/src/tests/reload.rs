use serde_json::Value;

use super::*;

async fn read_settings(router: &Router) -> Value {
    let response = router
        .clone()
        .oneshot(Request::get("/api/settings").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn reload_updates_runtime_preserves_cli_overrides_and_reports_restart_fields() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("gateway.toml");
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(
        &cfg_path,
        format!(
            "[server]\n\
             listen = \"127.0.0.1:8080\"\n\
             data_dir = {:?}\n\
             [guacd]\n\
             host = \"file-guacd\"\n\
             port = 4822\n\
             [recordings]\n\
             enabled = true\n\
             [telemetry]\n\
             client_reports = false\n",
            data_dir.display().to_string()
        ),
    )
    .unwrap();

    let cli = Cli::try_parse_from([
        "molcajete-gateway",
        "--config",
        cfg_path.to_str().unwrap(),
        "--guacd-host",
        "cli-guacd",
    ])
    .unwrap();
    let (startup_config, _, startup_telemetry, client_reports) =
        load_config_with_overrides(&cli).unwrap();
    assert_eq!(startup_config.guacd.host, "cli-guacd");

    let (db, _db_dir) = db::tests::sqlite().await;
    let throttle = crate::throttle::LoginThrottle::new(&startup_config.auth.throttle, None);
    let runtime = Runtime::build(startup_config.clone(), client_reports).unwrap();
    let state = Arc::new(AppState::new(runtime, db, throttle));
    let router = router(state.clone());

    let initial = read_settings(&router).await;
    assert_eq!(initial["clientReports"], false);
    assert_eq!(initial["recordings"], true);

    // Rewrite gateway.toml with both reloadable and restart-only changes.
    let other_data_dir = dir.path().join("other-data");
    std::fs::write(
        &cfg_path,
        format!(
            "[server]\n\
             listen = \"0.0.0.0:9090\"\n\
             data_dir = {:?}\n\
             binary_tunnel = false\n\
             trusted_proxies = [\"10.0.0.0/8\"]\n\
             public_url = \"https://gw.example\"\n\
             [guacd]\n\
             host = \"other-file-guacd\"\n\
             port = 4999\n\
             [database]\n\
             url = \"sqlite://other.db\"\n\
             [auth.throttle]\n\
             store = \"database\"\n\
             [auth.mfa]\n\
             required = true\n\
             issuer = \"corp\"\n\
             [auth.webauthn]\n\
             origins = [\"https://gw.example\"]\n\
             [sharing]\n\
             links = false\n\
             [recordings]\n\
             enabled = false\n\
             [telemetry]\n\
             telemetry_listen = \"127.0.0.1:9100\"\n\
             client_reports = true\n",
            other_data_dir.display().to_string()
        ),
    )
    .unwrap();

    let changed = reload_runtime(
        &state,
        &cli,
        &startup_config,
        &startup_telemetry,
        &molcajete_telemetry::TelemetryHandle::default(),
    )
    .await
    .unwrap();
    for expected in [
        "server.listen",
        "server.data_dir",
        "database",
        "auth.throttle",
        "telemetry.telemetry_listen",
    ] {
        assert!(
            changed.contains(&expected),
            "missing {expected} in {changed:?}"
        );
    }

    let updated = read_settings(&router).await;
    assert_eq!(updated["clientReports"], true);
    assert_eq!(updated["recordings"], false);

    let rt = state.runtime();
    // CLI override remains in effect over the updated file.
    assert_eq!(rt.config.guacd.host, "cli-guacd");
    assert_eq!(rt.config.guacd.port, 4999);
    assert!(!rt.config.sharing.links);
    assert!(!rt.config.server.binary_tunnel);
    assert_eq!(
        rt.config.server.public_url.as_deref(),
        Some("https://gw.example")
    );
    assert!(rt.config.auth.mfa.required);
    assert_eq!(rt.config.auth.mfa.issuer, "corp");
    assert!(rt.webauthn.is_some());
    // Startup-bound fields stay pinned to their startup values.
    assert_eq!(rt.config.server.listen, startup_config.server.listen);
    assert_eq!(rt.config.server.data_dir, startup_config.server.data_dir);
    assert_eq!(rt.config.database, startup_config.database);
    assert_eq!(rt.config.auth.throttle, startup_config.auth.throttle);

    // Invalid TOML leaves the previous runtime active.
    std::fs::write(&cfg_path, "[unknown_section]\nfoo = 1\n").unwrap();
    assert!(
        reload_runtime(
            &state,
            &cli,
            &startup_config,
            &startup_telemetry,
            &molcajete_telemetry::TelemetryHandle::default(),
        )
        .await
        .is_err()
    );
    let after_error = read_settings(&router).await;
    assert_eq!(after_error["clientReports"], true);
    assert_eq!(state.runtime().config.guacd.port, 4999);
}

#[test]
fn gateway_example_toml_parses_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gateway.example.toml");
    std::fs::write(&path, include_str!("../../../../gateway.example.toml")).unwrap();
    let config = Config::load(&path).unwrap();
    assert_eq!(config.guacd.port, 4822);
}
