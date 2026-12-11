//! The first operator from `ADMIN_EMAIL` / `ADMIN_PASSWORD` (`server::admin::ensure_first_admin`).

mod common;

use std::collections::HashMap;

use common::TestDb;
use server::Config;
use server::admin::{FirstAdmin, ensure_first_admin};
use store::Role;

fn config(vars: &[(&str, &str)]) -> Config {
    let map: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    Config::from_lookup(|k| map.get(k).cloned()).unwrap()
}

#[tokio::test]
async fn creates_the_operator_once_and_never_overwrites_its_password() {
    let db = TestDb::new().await;
    let store = db.store().await;
    store.migrate().await.unwrap();

    let first = config(&[
        ("ADMIN_EMAIL", "Jefe@Nextlog.example"),
        ("ADMIN_PASSWORD", "clave-inicial-1"),
    ]);
    let created = match ensure_first_admin(&store, &first).await.unwrap() {
        FirstAdmin::Created(user) => user,
        other => panic!("expected Created, got {other:?}"),
    };
    assert_eq!(created.email, "jefe@nextlog.example");
    assert_eq!(created.role, Role::Operator);

    // The password is changed from the web; the next start keeps it, even with another
    // ADMIN_PASSWORD in the environment.
    let new_hash = api::hash_password("cambiada-en-la-web").unwrap();
    store
        .update_user(created.id, Some(&new_hash), None)
        .await
        .unwrap();
    let second = config(&[
        ("ADMIN_EMAIL", "jefe@nextlog.example"),
        ("ADMIN_PASSWORD", "otra-clave-distinta"),
    ]);
    assert_eq!(
        ensure_first_admin(&store, &second).await.unwrap(),
        FirstAdmin::Exists
    );
    let users = store.list_users().await.unwrap();
    assert_eq!(users, vec![created.clone()]);
    let creds = store
        .user_credentials("jefe@nextlog.example")
        .await
        .unwrap()
        .unwrap();
    assert!(api::verify_password(
        &creds.password_hash,
        "cambiada-en-la-web"
    ));
    assert!(!api::verify_password(
        &creds.password_hash,
        "otra-clave-distinta"
    ));

    // Another e-mail creates another operator even though users exist.
    let other = config(&[
        ("ADMIN_EMAIL", "otro@nextlog.example"),
        ("ADMIN_PASSWORD", "clave-del-otro-1"),
    ]);
    assert!(matches!(
        ensure_first_admin(&store, &other).await.unwrap(),
        FirstAdmin::Created(_)
    ));
    assert_eq!(store.count_users().await.unwrap(), 2);
}

#[tokio::test]
async fn skips_when_only_one_variable_or_none_is_set() {
    let db = TestDb::new().await;
    let store = db.store().await;
    store.migrate().await.unwrap();

    assert_eq!(
        ensure_first_admin(&store, &config(&[])).await.unwrap(),
        FirstAdmin::NotConfigured
    );
    assert_eq!(
        ensure_first_admin(&store, &config(&[("ADMIN_EMAIL", "jefe@nextlog.example")]))
            .await
            .unwrap(),
        FirstAdmin::Incomplete {
            missing: "ADMIN_PASSWORD"
        }
    );
    assert_eq!(
        ensure_first_admin(
            &store,
            &config(&[("ADMIN_PASSWORD", "clave-inicial-1"), ("ADMIN_EMAIL", " ")])
        )
        .await
        .unwrap(),
        FirstAdmin::Incomplete {
            missing: "ADMIN_EMAIL"
        }
    );
    assert_eq!(store.count_users().await.unwrap(), 0);
}

#[tokio::test]
async fn invalid_values_stop_the_start_and_name_the_variable() {
    let db = TestDb::new().await;
    let store = db.store().await;
    store.migrate().await.unwrap();

    let err = ensure_first_admin(
        &store,
        &config(&[
            ("ADMIN_EMAIL", "jefe"),
            ("ADMIN_PASSWORD", "clave-inicial-1"),
        ]),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("ADMIN_EMAIL"), "{err}");
    let err = ensure_first_admin(
        &store,
        &config(&[
            ("ADMIN_EMAIL", "jefe@nextlog.example"),
            ("ADMIN_PASSWORD", "corta"),
        ]),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("ADMIN_PASSWORD"), "{err}");
    assert!(err.to_string().contains("at least 8 characters"), "{err}");
    assert_eq!(store.count_users().await.unwrap(), 0);
}
