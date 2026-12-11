//! Sessions, roles, rate limiting, users and the router-level behaviour.

mod common;

use axum::http::{Method, StatusCode};
use common::{OPERATOR_EMAIL, PASSWORD, TestApp, cookie_pair};
use serde_json::json;
use store::Role;

/// Every route except login and health, with a plausible body.
fn protected_routes() -> Vec<(Method, &'static str, Option<serde_json::Value>)> {
    vec![
        (Method::POST, "/api/auth/logout", None),
        (Method::GET, "/api/auth/me", None),
        (Method::GET, "/api/devices", None),
        (
            Method::POST,
            "/api/devices",
            Some(json!({"imei": "860000000000009", "name": "X"})),
        ),
        (Method::GET, "/api/devices/1", None),
        (Method::PATCH, "/api/devices/1", Some(json!({"name": "Y"}))),
        (Method::DELETE, "/api/devices/1", None),
        (Method::GET, "/api/devices/1/setup-sms", None),
        (
            Method::GET,
            "/api/devices/1/positions?from=2026-12-01T00:00:00Z&to=2026-12-02T00:00:00Z",
            None,
        ),
        (
            Method::GET,
            "/api/devices/1/trips?from=2026-12-01T00:00:00Z&to=2026-12-02T00:00:00Z",
            None,
        ),
        (
            Method::GET,
            "/api/devices/1/stops?from=2026-12-01T00:00:00Z&to=2026-12-02T00:00:00Z",
            None,
        ),
        (
            Method::POST,
            "/api/devices/1/commands",
            Some(json!({"type": "status_query", "params": {}})),
        ),
        (Method::GET, "/api/devices/1/commands", None),
        (Method::GET, "/api/commands/1", None),
        (
            Method::GET,
            "/api/events?from=2026-12-01T00:00:00Z&to=2026-12-02T00:00:00Z",
            None,
        ),
        (Method::POST, "/api/events/1/ack", None),
        (Method::GET, "/api/geofences", None),
        (
            Method::POST,
            "/api/geofences",
            Some(
                json!({"name": "G", "kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 100}),
            ),
        ),
        (
            Method::PATCH,
            "/api/geofences/1",
            Some(json!({"name": "H"})),
        ),
        (Method::DELETE, "/api/geofences/1", None),
        (
            Method::GET,
            "/api/reports/summary?from=2026-12-01T00:00:00Z&to=2026-12-02T00:00:00Z",
            None,
        ),
        (Method::GET, "/api/settings", None),
        (
            Method::PATCH,
            "/api/settings",
            Some(json!({"apn": "internet.tigo.bo"})),
        ),
        (Method::GET, "/api/users", None),
        (
            Method::POST,
            "/api/users",
            Some(json!({"email": "nuevo@example.com", "password": "12345678", "role": "viewer"})),
        ),
        (
            Method::PATCH,
            "/api/users/1",
            Some(json!({"role": "viewer"})),
        ),
        (Method::DELETE, "/api/users/1", None),
        (Method::GET, "/api/push/vapid-public-key", None),
        (
            Method::POST,
            "/api/push/subscribe",
            Some(
                json!({"endpoint": "https://push.example/x", "keys": {"p256dh": "a", "auth": "b"}}),
            ),
        ),
        (
            Method::DELETE,
            "/api/push/subscribe",
            Some(json!({"endpoint": "https://push.example/x"})),
        ),
        (Method::GET, "/api/ws", None),
    ]
}

#[tokio::test]
async fn every_route_needs_a_session() {
    let app = TestApp::new().await;
    for (method, path, body) in protected_routes() {
        let res = app.call(method.clone(), path, None, body.clone()).await;
        res.assert_error(StatusCode::UNAUTHORIZED, "unauthorized");
        // A forged or expired cookie is no better.
        let res = app
            .call(method.clone(), path, Some("fleet_session=forged"), body)
            .await;
        res.assert_error(StatusCode::UNAUTHORIZED, "unauthorized");
        assert_eq!(res.header("cache-control"), "no-store", "{method} {path}");
    }
    // Nothing was written.
    assert!(app.store().list_devices().await.unwrap().is_empty());
    assert_eq!(app.store().count_users().await.unwrap(), 0);
}

#[tokio::test]
async fn health_needs_no_session_and_counts_connected_devices() {
    let app = TestApp::new().await;
    app.gateway
        .extra_count
        .store(3, std::sync::atomic::Ordering::Relaxed);
    let res = app.call(Method::GET, "/api/health", None, None).await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json(), json!({"status": "ok", "connected_devices": 3}));
    assert_eq!(res.header("cache-control"), "no-store");
}

#[tokio::test]
async fn login_sets_the_session_cookie_and_me_works() {
    let app = TestApp::new().await;
    let user = app.user("admin@example.com", Role::Operator).await;

    // The e-mail is matched without regard to case or surrounding spaces.
    let res = app
        .call(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"email": " Admin@Example.COM ", "password": PASSWORD})),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(
        res.json(),
        json!({"id": user.id, "email": "admin@example.com", "role": "operator",
               "created_at": user.created_at.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)})
    );
    let set_cookie = res.header("set-cookie");
    let attrs: Vec<&str> = set_cookie.split(';').map(str::trim).collect();
    let token = attrs[0]
        .strip_prefix("fleet_session=")
        .expect("cookie name");
    assert_eq!(token.len(), 43, "32 random bytes, base64url");
    for attr in [
        "HttpOnly",
        "SameSite=Strict",
        "Secure",
        "Path=/",
        "Max-Age=2592000",
    ] {
        assert!(attrs.contains(&attr), "{attr} in {set_cookie}");
    }
    // Only the SHA-256 hash of the token is stored.
    let stored: Vec<String> = sqlx::query_scalar("SELECT token_hash FROM sessions")
        .fetch_all(app.store().pool())
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].len(), 64);
    assert!(!stored[0].contains(token));

    let cookie = cookie_pair(&res.headers);
    let me = app.get("/api/auth/me", &cookie).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.json()["email"], "admin@example.com");
    assert_eq!(me.header("cache-control"), "no-store");
    assert!(app.audit_actions().await.contains(&"auth.login".to_owned()));

    let out = app
        .call(Method::POST, "/api/auth/logout", Some(&cookie), None)
        .await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    assert!(out.header("set-cookie").contains("Max-Age=0"));
    app.get("/api/auth/me", &cookie)
        .await
        .assert_error(StatusCode::UNAUTHORIZED, "unauthorized");
}

#[tokio::test]
async fn sessions_slide_their_expiry() {
    let app = TestApp::new().await;
    let cookie = app.operator().await;
    // Age the session: 10 days left.
    sqlx::query("UPDATE sessions SET expires_at = now() + interval '10 days'")
        .execute(app.store().pool())
        .await
        .unwrap();
    let res = app.get("/api/auth/me", &cookie).await;
    assert_eq!(res.status, StatusCode::OK);
    assert!(
        res.header("set-cookie").contains("Max-Age=2592000"),
        "cookie refreshed"
    );
    let days: f64 = sqlx::query_scalar(
        "SELECT extract(epoch FROM expires_at - now())::float8 / 86400 FROM sessions",
    )
    .fetch_one(app.store().pool())
    .await
    .unwrap();
    assert!(days > 29.9, "expiry moved to 30 days: {days}");
}

#[tokio::test]
async fn wrong_password_is_401_and_repeated_attempts_are_rate_limited() {
    let app = TestApp::new().await;
    app.user("admin@example.com", Role::Operator).await;
    app.user("otro@example.com", Role::Viewer).await;
    let attempt = |email: &'static str, password: &'static str| {
        let app = &app;
        async move {
            app.call(
                Method::POST,
                "/api/auth/login",
                None,
                Some(json!({"email": email, "password": password})),
            )
            .await
        }
    };

    // Attempts count per IP + lower-cased e-mail, whatever the letter case.
    for email in [
        "admin@example.com",
        "ADMIN@example.com",
        "Admin@Example.com",
        "admin@EXAMPLE.com",
        "admin@example.com",
    ] {
        let res = attempt(email, "wrong password").await;
        res.assert_error(StatusCode::UNAUTHORIZED, "invalid_credentials");
        assert!(res.header("set-cookie").is_empty());
    }
    // Unknown users get the same answer.
    attempt("nadie@example.com", "whatever")
        .await
        .assert_error(StatusCode::UNAUTHORIZED, "invalid_credentials");

    let limited = attempt("admin@example.com", PASSWORD).await;
    limited.assert_error(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    assert!(limited.header("retry-after").parse::<u64>().unwrap() >= 1);
    assert!(limited.header("set-cookie").is_empty(), "no session");

    // The limit is per IP + e-mail.
    assert_eq!(
        attempt("otro@example.com", PASSWORD).await.status,
        StatusCode::OK
    );
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(app.store().pool())
        .await
        .unwrap();
    assert_eq!(sessions, 1);
    assert!(
        app.audit_actions()
            .await
            .contains(&"auth.login_failed".to_owned())
    );
}

#[tokio::test]
async fn viewers_get_403_on_every_write() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;
    let settings_before = app.store().settings().await.unwrap();
    let res = app
        .post(
            "/api/geofences",
            &op,
            json!({"name": "G", "kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 100}),
        )
        .await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    let viewer = app.viewer().await;

    let writes = [
        (
            Method::POST,
            "/api/devices".to_owned(),
            Some(json!({"imei": "860000000000009", "name": "X"})),
        ),
        (
            Method::PATCH,
            format!("/api/devices/{dev}"),
            Some(json!({"name": "Y"})),
        ),
        (Method::DELETE, format!("/api/devices/{dev}"), None),
        (Method::GET, format!("/api/devices/{dev}/setup-sms"), None),
        (
            Method::POST,
            format!("/api/devices/{dev}/commands"),
            Some(json!({"type": "engine_cut", "params": {"confirm": true}})),
        ),
        (
            Method::POST,
            format!("/api/devices/{dev}/commands"),
            Some(json!({"type": "raw", "params": {"text": "PARAM#"}})),
        ),
        (Method::POST, "/api/events/1/ack".to_owned(), None),
        (
            Method::POST,
            "/api/geofences".to_owned(),
            Some(
                json!({"name": "G", "kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 100}),
            ),
        ),
        (
            Method::PATCH,
            "/api/geofences/1".to_owned(),
            Some(json!({"name": "H"})),
        ),
        (Method::DELETE, "/api/geofences/1".to_owned(), None),
        (
            Method::PATCH,
            "/api/settings".to_owned(),
            Some(json!({"engine_cut_max_speed_kmh": 90})),
        ),
        (Method::GET, "/api/users".to_owned(), None),
        (
            Method::POST,
            "/api/users".to_owned(),
            Some(json!({"email": "nuevo@example.com", "password": "12345678", "role": "operator"})),
        ),
        (
            Method::PATCH,
            "/api/users/1".to_owned(),
            Some(json!({"role": "viewer"})),
        ),
        (Method::DELETE, "/api/users/1".to_owned(), None),
    ];
    for (method, path, body) in writes {
        let res = app.call(method.clone(), &path, Some(&viewer), body).await;
        assert_eq!(
            res.status,
            StatusCode::FORBIDDEN,
            "{method} {path}: {}",
            res.text()
        );
        res.assert_error(StatusCode::FORBIDDEN, "forbidden");
    }

    // Nothing changed.
    let devices = app.store().list_devices().await.unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].name, "Camión 01");
    assert!(
        app.store()
            .list_device_commands(dev, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(app.bus.texts().is_empty());
    assert_eq!(app.store().settings().await.unwrap(), settings_before);
    assert_eq!(app.store().list_geofences().await.unwrap()[0].name, "G");
    assert_eq!(app.store().count_users().await.unwrap(), 2);
    // Reads still work.
    assert_eq!(
        app.get("/api/devices", &viewer).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn users_crud_and_the_last_operator_is_protected() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let me = app.get("/api/auth/me", &op).await.json();
    let my_id = me["id"].as_i64().unwrap();

    app.delete(&format!("/api/users/{my_id}"), &op)
        .await
        .assert_error(StatusCode::CONFLICT, "cannot_delete_self");
    app.patch(
        &format!("/api/users/{my_id}"),
        &op,
        json!({"role": "viewer"}),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "last_operator");
    let users = app.store().list_users().await.unwrap();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].role, Role::Operator, "still the operator");

    // Validation.
    for bad in [
        "",
        "maria",
        "maria@",
        "@example.com",
        "maria@example",
        "maria lopez@example.com",
        "maria@@example.com",
    ] {
        app.post(
            "/api/users",
            &op,
            json!({"email": bad, "password": "12345678", "role": "viewer"}),
        )
        .await
        .assert_validation("email");
    }
    app.post(
        "/api/users",
        &op,
        json!({"password": "12345678", "role": "viewer"}),
    )
    .await
    .assert_validation("email");
    app.post(
        "/api/users",
        &op,
        json!({"email": "maria@example.com", "password": "1234567", "role": "viewer"}),
    )
    .await
    .assert_validation("password");
    app.post(
        "/api/users",
        &op,
        json!({"email": "maria@example.com", "password": "12345678", "role": "admin"}),
    )
    .await
    .assert_validation("role");
    assert_eq!(
        app.store().count_users().await.unwrap(),
        1,
        "nothing created"
    );

    let created = app
        .post(
            "/api/users",
            &op,
            json!({"email": " Maria@Example.com ", "password": "12345678", "role": "operator"}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED);
    let maria = created.json();
    assert_eq!(maria["role"], "operator");
    assert_eq!(
        maria["email"], "maria@example.com",
        "trimmed and lower-cased"
    );
    assert!(maria.get("password_hash").is_none());
    assert!(maria.get("username").is_none());
    for taken in ["maria@example.com", "MARIA@example.com"] {
        app.post(
            "/api/users",
            &op,
            json!({"email": taken, "password": "12345678", "role": "viewer"}),
        )
        .await
        .assert_error(StatusCode::CONFLICT, "email_taken");
    }
    assert_eq!(app.store().count_users().await.unwrap(), 2);

    let maria_id = maria["id"].as_i64().unwrap();
    let maria_cookie = app.login("maria@example.com", "12345678").await;
    let patched = app
        .patch(
            &format!("/api/users/{maria_id}"),
            &op,
            json!({"password": "nueva-clave-9", "role": "viewer"}),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK);
    assert_eq!(patched.json()["role"], "viewer");
    // A password change ends that user's sessions.
    app.get("/api/auth/me", &maria_cookie)
        .await
        .assert_error(StatusCode::UNAUTHORIZED, "unauthorized");
    app.login("maria@example.com", "nueva-clave-9").await;

    let list = app.get("/api/users", &op).await.json();
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(
        app.delete(&format!("/api/users/{maria_id}"), &op)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    app.delete(&format!("/api/users/{maria_id}"), &op)
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");

    // With two operators one may step down; the last one may not.
    let second = app
        .post(
            "/api/users",
            &op,
            json!({"email": "pedro@example.com", "password": "12345678", "role": "operator"}),
        )
        .await
        .json();
    let res = app
        .patch(
            &format!("/api/users/{my_id}"),
            &op,
            json!({"role": "viewer"}),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    let pedro = app.login("pedro@example.com", "12345678").await;
    app.patch(
        &format!("/api/users/{}", second["id"]),
        &pedro,
        json!({"role": "viewer"}),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "last_operator");
    app.delete(&format!("/api/users/{}", second["id"]), &pedro)
        .await
        .assert_error(StatusCode::CONFLICT, "cannot_delete_self");
    let actions = app.audit_actions().await;
    for action in ["user.create", "user.update", "user.delete"] {
        assert!(
            actions.contains(&action.to_owned()),
            "{action} in {actions:?}"
        );
    }
    let audit = app
        .store()
        .list_audit(
            chrono::Utc::now() - chrono::Duration::hours(1),
            chrono::Utc::now() + chrono::Duration::hours(1),
            100,
        )
        .await
        .unwrap();
    let create = audit
        .iter()
        .find(|a| a.action == "user.create" && a.details["email"] == "maria@example.com")
        .expect("creation audited with the e-mail");
    assert_eq!(create.username.as_deref(), Some(OPERATOR_EMAIL));
    assert_eq!(create.details["role"], "operator");
}

#[tokio::test]
async fn bootstrap_admin_creates_the_operator_when_its_email_is_missing() {
    let app = TestApp::new().await;
    let created = api::bootstrap_admin(app.store(), "Jefe@Example.com", "clave-segura-1")
        .await
        .unwrap()
        .expect("created");
    assert_eq!(created.role, Role::Operator);
    assert_eq!(created.email, "jefe@example.com");
    // An existing e-mail (any letter case) is left alone: the password is not overwritten.
    assert!(
        api::bootstrap_admin(app.store(), "JEFE@example.com", "clave-segura-2")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(app.store().count_users().await.unwrap(), 1);
    app.login("jefe@example.com", "clave-segura-1").await;
    // Invalid values are refused and create nothing.
    let err = api::bootstrap_admin(app.store(), "jefe", "clave-segura-1")
        .await
        .unwrap_err();
    assert_eq!(err.code, "validation_failed");
    let err = api::bootstrap_admin(app.store(), "otro@example.com", "corta")
        .await
        .unwrap_err();
    assert_eq!(err.code, "validation_failed");
    assert_eq!(app.store().count_users().await.unwrap(), 1);
    assert!(
        app.audit_actions()
            .await
            .contains(&"user.bootstrap".to_owned())
    );
}

#[tokio::test]
async fn unknown_api_paths_are_json_404_and_other_paths_serve_the_spa() {
    let app = TestApp::new().await;
    let op = app.operator().await;

    for cookie in [None, Some(op.as_str())] {
        let res = app
            .call(Method::GET, "/api/does-not-exist", cookie, None)
            .await;
        res.assert_error(StatusCode::NOT_FOUND, "not_found");
        assert!(res.header("content-type").starts_with("application/json"));
        let res = app
            .call(Method::GET, "/api/devices/1/unknown", cookie, None)
            .await;
        res.assert_error(StatusCode::NOT_FOUND, "not_found");
    }
    app.get("/api/devices/abc", &op)
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");

    let page = app.call(Method::GET, "/vehicles/7", None, None).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.header("content-type").starts_with("text/html"));
    assert_eq!(page.text(), common::INDEX_HTML);
    let root = app.call(Method::GET, "/", None, None).await;
    assert_eq!(root.text(), common::INDEX_HTML);
    let asset = app.call(Method::GET, "/assets/app.js", None, None).await;
    assert_eq!(asset.status, StatusCode::OK);
    assert_eq!(asset.text(), "console.log('app');");
}

#[tokio::test]
async fn malformed_bodies_are_400_in_the_error_shape() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let res = app
        .call(
            Method::POST,
            "/api/devices",
            Some(&op),
            Some(json!(["not", "an", "object"])),
        )
        .await;
    res.assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    let res = app
        .call(
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"email": 5, "password": "x"})),
        )
        .await;
    res.assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    let res = app
        .call(Method::PUT, "/api/settings", Some(&op), None)
        .await;
    res.assert_error(StatusCode::NOT_FOUND, "not_found");
}
