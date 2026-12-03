//! LDAP sign-in: the client against real directories (OpenLDAP and Samba
//! Active Directory from docker/ldap/compose.yml, when
//! `MOLCAJETE_TEST_OPENLDAP` / `MOLCAJETE_TEST_AD` point at the
//! repository's docker/ldap directory), and the sign-in flows end to end
//! against a directory in memory.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use super::*;
use crate::config::LdapConfig;
use crate::ldap::fake::{Entry, Fake};
use crate::ldap::{Directory, Found, Ldap, Outcome};

fn ldap_config(toml: &str) -> LdapConfig {
    #[derive(serde::Deserialize)]
    struct Wrapper {
        ldap: LdapConfig,
    }
    ::toml::from_str::<Wrapper>(&format!("[ldap]\n{toml}"))
        .unwrap()
        .ldap
}

/// The docker/ldap directory, when the test directories are running.
fn docker_dir(var: &str) -> Option<PathBuf> {
    std::env::var(var).ok().map(PathBuf::from)
}

async fn check(directory: &Directory, username: &str, password: &str) -> Outcome {
    directory.authenticate(username, password).await.unwrap()
}

fn accepted(outcome: Outcome) -> Found {
    match outcome {
        Outcome::Accepted(found) => found,
        other => panic!("expected an accepted sign-in, got {other:?}"),
    }
}

#[tokio::test]
async fn openldap_search_then_bind() {
    let Some(dir) = docker_dir("MOLCAJETE_TEST_OPENLDAP") else {
        return;
    };
    let ca = dir.join("certs/openldap/ca.pem");
    for urls in [
        r#"urls = ["ldaps://localhost:13636"]"#,
        // StartTLS, after a URL that does not answer.
        "urls = [\"ldap://localhost:1\", \"ldap://localhost:13389\"]\nstart_tls = true",
    ] {
        let config = ldap_config(&format!(
            "{urls}\nca_file = {ca:?}\n\
             bind_dn = \"cn=molcajete,ou=services,dc=example,dc=org\"\n\
             bind_password = \"search-password\"\n\
             user_base_dn = \"ou=people,dc=example,dc=org\"\n\
             group_base_dn = \"ou=groups,dc=example,dc=org\"\n"
        ));
        let directory = Directory::Ldap(Ldap::new(config).unwrap());
        let alice = accepted(check(&directory, "alice", "alice-password").await);
        assert_eq!(alice.username, "alice");
        assert_eq!(alice.groups, ["molcajete-admins", "staff"]);
        assert_eq!(alice.subject.len(), 36, "entryUUID {}", alice.subject);
        let bob = accepted(check(&directory, "bob", "bob-password").await);
        assert_eq!(bob.groups, ["staff"]);
        assert_ne!(bob.subject, alice.subject);
        // Characters that mean something in filters and DNs.
        let carol = accepted(check(&directory, "carol (ops)", "carol-password").await);
        assert!(carol.groups.is_empty());
        assert_eq!(
            check(&directory, "alice", "wrong").await,
            Outcome::WrongPassword
        );
        assert_eq!(check(&directory, "nobody", "x").await, Outcome::UnknownUser);
        assert_eq!(check(&directory, "*", "x").await, Outcome::UnknownUser);
        // An unauthenticated bind would succeed: never sent.
        assert_eq!(check(&directory, "alice", "").await, Outcome::WrongPassword);
    }
}

#[tokio::test]
async fn openldap_dn_template_without_a_search_account() {
    let Some(dir) = docker_dir("MOLCAJETE_TEST_OPENLDAP") else {
        return;
    };
    let config = ldap_config(&format!(
        "urls = [\"ldaps://localhost:13636\"]\nca_file = {:?}\n\
         user_dn_template = \"uid={{username}},ou=people,dc=example,dc=org\"\n\
         group_base_dn = \"ou=groups,dc=example,dc=org\"\n",
        dir.join("certs/openldap/ca.pem")
    ));
    let directory = Directory::Ldap(Ldap::new(config).unwrap());
    let alice = accepted(check(&directory, "alice", "alice-password").await);
    assert_eq!(alice.groups, ["molcajete-admins", "staff"]);
    let carol = accepted(check(&directory, "carol (ops)", "carol-password").await);
    assert_eq!(carol.username, "carol (ops)");
    assert_eq!(
        check(&directory, "bob", "wrong").await,
        Outcome::WrongPassword
    );
    assert_eq!(
        check(&directory, "alice,ou=people", "x").await,
        Outcome::WrongPassword
    );
}

#[tokio::test]
async fn openldap_untrusted_certificate_is_refused() {
    if docker_dir("MOLCAJETE_TEST_OPENLDAP").is_none() {
        return;
    }
    // No ca_file: the test CA is not trusted.
    let config = ldap_config(
        "urls = [\"ldaps://localhost:13636\"]\n\
         user_dn_template = \"uid={username},ou=people,dc=example,dc=org\"\n",
    );
    let directory = Directory::Ldap(Ldap::new(config).unwrap());
    let err = directory
        .authenticate("alice", "alice-password")
        .await
        .unwrap_err();
    assert_eq!(err.reason(), "directory_unavailable", "{err}");
}

#[tokio::test]
async fn active_directory_with_nested_groups() {
    let Some(dir) = docker_dir("MOLCAJETE_TEST_AD") else {
        return;
    };
    let config = ldap_config(&format!(
        "urls = [\"ldaps://localhost:23636\"]\nca_file = {:?}\n\
         bind_dn = \"molcajete@example.test\"\n\
         bind_password = \"search-password\"\n\
         user_base_dn = \"CN=Users,DC=example,DC=test\"\n\
         user_filter = \"(&(objectClass=user)(sAMAccountName={{username}}))\"\n\
         username_attribute = \"sAMAccountName\"\n\
         id_attribute = \"objectGUID\"\n\
         group_base_dn = \"CN=Users,DC=example,DC=test\"\n\
         group_filter = \"(&(objectClass=group)(member:1.2.840.113556.1.4.1941:={{dn}}))\"\n",
        dir.join("certs/samba/ca.pem")
    ));
    let directory = Directory::Ldap(Ldap::new(config).unwrap());
    let alice = accepted(check(&directory, "alice", "alice-password").await);
    assert_eq!(alice.username, "alice");
    assert!(alice.groups.contains(&"molcajete-admins".to_owned()));
    assert!(alice.groups.contains(&"staff".to_owned()));
    // objectGUID as a GUID.
    assert_eq!(alice.subject.len(), 36);
    assert_eq!(alice.subject.matches('-').count(), 4);
    // The name typed in another case finds the same entry, with the
    // directory's spelling.
    let bob = accepted(check(&directory, "BOB", "bob-password").await);
    assert_eq!(bob.username, "bob");
    // staff through ops.
    assert!(bob.groups.contains(&"ops".to_owned()));
    assert!(bob.groups.contains(&"staff".to_owned()));
    assert_eq!(
        check(&directory, "alice", "wrong").await,
        Outcome::WrongPassword
    );
    // A disabled account cannot bind.
    assert_eq!(
        check(&directory, "dave", "dave-password").await,
        Outcome::WrongPassword
    );
    assert_eq!(check(&directory, "nobody", "x").await, Outcome::UnknownUser);
}

// ---------------------------------------------------------------------------
// Sign-in flows against a directory in memory.

fn found(subject: &str, username: &str, groups: &[&str]) -> Found {
    Found {
        subject: subject.into(),
        username: username.into(),
        groups: groups.iter().map(|g| (*g).to_owned()).collect(),
    }
}

/// [`app`] with `[ldap]` set from `extra` (keys inside `[ldap]`) and a
/// directory in memory holding `entries`.
async fn app_with_directory(extra: &str, entries: Vec<Entry>) -> TestApp {
    let app = app().await;
    let config = ldap_config(&format!(
        "urls = [\"ldaps://directory.invalid\"]\n\
         user_dn_template = \"uid={{username}},dc=example\"\n{extra}"
    ));
    let mut runtime = Runtime::build(app.state.runtime().config.clone(), false).unwrap();
    runtime.ldap = Some(Directory::Fake(Fake {
        config,
        entries: Mutex::new(entries),
        unavailable: AtomicBool::new(false),
    }));
    app.state.swap_runtime(Arc::new(runtime));
    app
}

struct FakeDirectory(Arc<Runtime>);

impl std::ops::Deref for FakeDirectory {
    type Target = Fake;

    fn deref(&self) -> &Self::Target {
        match self.0.ldap.as_ref().unwrap() {
            Directory::Fake(fake) => fake,
            Directory::Ldap(_) => unreachable!(),
        }
    }
}

fn entry(username: &str, password: &str, found: Found) -> Entry {
    Entry {
        username: username.into(),
        password: password.into(),
        found,
    }
}

impl TestApp {
    async fn sign_in(&self, username: &str, password: &str) -> Response {
        self.json(
            Method::POST,
            "/api/auth/login",
            None,
            json!({ "username": username, "password": password }),
        )
        .await
    }

    fn directory(&self) -> FakeDirectory {
        FakeDirectory(self.state.runtime())
    }

    async fn audit_actions(&self) -> Vec<(String, Value)> {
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
async fn directory_users_are_created_and_follow_the_directory() {
    let app = app_with_directory(
        "admin_groups = [\"molcajete-admins\"]\nsync_groups = true\ncreate_groups = true\n",
        vec![entry(
            "alice",
            "alice-password",
            found("uuid-a", "alice", &["molcajete-admins", "staff"]),
        )],
    )
    .await;
    let response = app.sign_in("alice", "alice-password").await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let me = body_json(response).await;
    assert_eq!(me["username"], "alice");
    assert_eq!(me["role"], "admin");
    assert_eq!(me["hasPassword"], false);
    // Two-step sign-in applies to directory users.
    assert_eq!(me["passwordSignIn"], true);
    let groups = body_json(app.get("/api/groups", Some(&cookie)).await).await;
    let names: Vec<&str> = groups
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["molcajete-admins", "staff"]);

    // Renamed and moved out of the administrators in the directory.
    *app.directory().entries.lock().unwrap() = vec![entry(
        "alice2",
        "alice-password",
        found("uuid-a", "alice2", &["staff"]),
    )];
    let me = body_json(app.sign_in("alice2", "alice-password").await).await;
    assert_eq!(me["username"], "alice2");
    assert_eq!(
        me["id"],
        body_json(app.get("/api/auth/me", Some(&cookie)).await).await["id"]
    );
    assert_eq!(me["role"], "user");

    let actions: Vec<String> = app
        .audit_actions()
        .await
        .into_iter()
        .map(|(a, _)| a)
        .collect();
    for action in [
        "ldap.user.create",
        "ldap.user.groups",
        "ldap.user.role",
        "ldap.user.rename",
    ] {
        assert!(
            actions.iter().any(|a| a == action),
            "{action} in {actions:?}"
        );
    }
}

#[tokio::test]
async fn local_passwords_stay_local() {
    // The directory has an `admin` and a `bob` with other passwords.
    let app = app_with_directory(
        "",
        vec![
            entry(
                "admin",
                "directory-password",
                found("uuid-admin", "admin", &[]),
            ),
            entry("bob", "directory-password", found("uuid-bob", "bob", &[])),
        ],
    )
    .await;
    // Local users are checked against their local password only.
    assert_eq!(
        app.sign_in("admin", "directory-password").await.status(),
        StatusCode::UNAUTHORIZED
    );
    app.login("admin", "admin-password").await;
    // The directory being down does not stop them.
    app.directory().unavailable.store(true, Ordering::Relaxed);
    app.login("bob", "bob-password").await;
    // It stops directory users, without counting it against them.
    let down = app.sign_in("carol", "carol-password").await;
    assert_eq!(down.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn directory_sign_ins_are_refused_and_counted() {
    let app = app_with_directory(
        "auto_create_users = false\n",
        vec![entry("erin", "erin-password", found("uuid-e", "erin", &[]))],
    )
    .await;
    assert_eq!(
        app.sign_in("erin", "wrong").await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.sign_in("nobody", "x").await.status(),
        StatusCode::UNAUTHORIZED
    );
    // Right password, but not created here and auto_create_users is off.
    assert_eq!(
        app.sign_in("erin", "erin-password").await.status(),
        StatusCode::UNAUTHORIZED
    );
    // An empty password never reaches the directory.
    assert_eq!(
        app.sign_in("erin", "").await.status(),
        StatusCode::UNAUTHORIZED
    );
    let reasons: Vec<String> = app
        .audit_actions()
        .await
        .into_iter()
        .filter(|(action, _)| action == "login.failure")
        .map(|(_, e)| {
            assert_eq!(e["changes"]["source"], "ldap", "{e}");
            e["changes"]["reason"].as_str().unwrap().to_owned()
        })
        .collect();
    for reason in ["wrong_password", "unknown_user", "not_allowed"] {
        assert!(
            reasons.iter().any(|r| r == reason),
            "{reason} in {reasons:?}"
        );
    }

    // An administrator creates erin; now she gets in, linked to the entry.
    let admin = app.login("admin", "admin-password").await;
    let created = app
        .json(
            Method::POST,
            "/api/users",
            Some(&admin),
            json!({ "username": "erin" }),
        )
        .await;
    assert_eq!(
        created.status(),
        StatusCode::CREATED,
        "{}",
        body_json(created).await
    );
    assert_eq!(
        app.sign_in("erin", "erin-password").await.status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn directory_users_use_two_step_sign_in() {
    let app = app_with_directory(
        "",
        vec![entry(
            "frank",
            "frank-password",
            found("uuid-f", "frank", &[]),
        )],
    )
    .await;
    let mut config = app.state.runtime().config.clone();
    config.auth.mfa.required = true;
    let mut runtime = Runtime::build(config, false).unwrap();
    runtime.ldap = Some(Directory::Fake(Fake {
        config: app.directory().config.clone(),
        entries: Mutex::new(vec![entry(
            "frank",
            "frank-password",
            found("uuid-f", "frank", &[]),
        )]),
        unavailable: AtomicBool::new(false),
    }));
    app.state.swap_runtime(Arc::new(runtime));
    let response = app.sign_in("frank", "frank-password").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await["mfa"], "enroll");
}

#[tokio::test]
async fn administrators_move_users_to_the_directory() {
    let app = app_with_directory(
        "",
        vec![entry(
            "bob",
            "directory-password",
            found("uuid-bob", "bob", &[]),
        )],
    )
    .await;
    let admin = app.login("admin", "admin-password").await;
    let bob_id = body_json(app.get("/api/users", Some(&admin)).await)
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "bob")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = format!("/api/users/{bob_id}");
    let both = app
        .json(
            Method::PUT,
            &path,
            Some(&admin),
            json!({ "password": "new-password", "removePassword": true }),
        )
        .await;
    assert_eq!(both.status(), StatusCode::BAD_REQUEST);
    let providers = body_json(app.get("/api/auth/providers", None).await).await;
    assert_eq!(providers["ldap"], true);
    assert_eq!(
        body_json(app.get(&path, Some(&admin)).await).await["hasPassword"],
        true
    );
    let removed = app
        .json(
            Method::PUT,
            &path,
            Some(&admin),
            json!({ "removePassword": true }),
        )
        .await;
    assert_eq!(removed.status(), StatusCode::OK);
    assert_eq!(body_json(removed).await["hasPassword"], false);
    // Now bob is checked against the directory, and linked to his entry.
    assert_eq!(
        app.sign_in("bob", "bob-password").await.status(),
        StatusCode::UNAUTHORIZED
    );
    let me = body_json(app.sign_in("bob", "directory-password").await).await;
    assert_eq!(me["id"], bob_id.as_str());
    let actions: Vec<String> = app
        .audit_actions()
        .await
        .into_iter()
        .map(|(a, _)| a)
        .collect();
    assert!(actions.iter().any(|a| a == "ldap.user.link"), "{actions:?}");
}

#[tokio::test]
async fn passwords_cannot_be_removed_without_another_way_in() {
    let app = app().await;
    let admin = app.login("admin", "admin-password").await;
    let users = body_json(app.get("/api/users", Some(&admin)).await).await;
    let bob = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "bob")
        .unwrap();
    let path = format!("/api/users/{}", bob["id"].as_str().unwrap());
    let removed = app
        .json(
            Method::PUT,
            &path,
            Some(&admin),
            json!({ "removePassword": true }),
        )
        .await;
    assert_eq!(removed.status(), StatusCode::BAD_REQUEST);
    app.login("bob", "bob-password").await;
}
