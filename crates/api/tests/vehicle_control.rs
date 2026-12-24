//! Vehicle control is manual only (odd/tasks/manual-vehicle-control.md, L3): no
//! anti-jamming setting, no vehicle-control raw texts, engine commands only for online
//! devices and only with `{"confirm": true}`.

mod common;

use axum::http::StatusCode;
use chrono::{Duration, Utc};
use common::{OPERATOR_EMAIL, TestApp};
use serde_json::{Value, json};
use store::{CommandStatus, NewCommand};

const DEVICE_IMEI: &str = "860000000000001";

async fn commands(app: &TestApp, dev: i64) -> Vec<store::Command> {
    app.store().list_device_commands(dev, 1000).await.unwrap()
}

async fn raw_profile(app: &TestApp, dev: i64) -> Value {
    sqlx::query_scalar("SELECT profile FROM devices WHERE id = $1")
        .bind(dev)
        .fetch_one(app.store().pool())
        .await
        .unwrap()
}

fn online(app: &TestApp, imei: &str) {
    app.gateway.online.lock().unwrap().insert(imei.to_owned());
}

/// `command.create` audit entries.
async fn created_audits(app: &TestApp) -> usize {
    app.audit_actions()
        .await
        .iter()
        .filter(|a| *a == "command.create")
        .count()
}

const PROFILE_KEYS: [&str; 9] = [
    "alarms",
    "center_numbers",
    "ext_voltage_report",
    "iccid_report",
    "overspeed_kmh",
    "timer_acc_off_secs",
    "timer_acc_on_secs",
    "timezone",
    "v3_protocol",
];

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().expect("object").keys().cloned().collect();
    k.sort();
    k
}

// ------------------------------------------------------------------ L3.1 profile

#[tokio::test]
async fn profile_json_has_no_jammer_and_a_patched_jammer_is_ignored() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device(DEVICE_IMEI).await;

    let got = app.get(&format!("/api/devices/{dev}"), &op).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.text());
    assert_eq!(keys(&got.json()["profile"]), PROFILE_KEYS);
    let profile = got.json()["profile"].clone();

    // Never applied: the unknown `jammer` key is ignored like any unknown profile key.
    let before = app.store().device(dev).await.unwrap().unwrap();
    let mut with_jammer = profile.clone();
    with_jammer["jammer"] = json!(true);
    let res = app
        .patch(
            &format!("/api/devices/{dev}"),
            &op,
            json!({"profile": with_jammer}),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(res.json()["profile"], profile);
    let after = app.store().device(dev).await.unwrap().unwrap();
    assert_eq!(after.profile_updated_at, before.profile_updated_at);
    assert_eq!(raw_profile(&app, dev).await, profile);
    assert!(commands(&app, dev).await.is_empty());

    // Applied: still nothing changes and nothing is queued.
    app.store()
        .mark_profile_applied(dev, Utc::now())
        .await
        .unwrap();
    let res = app
        .patch(
            &format!("/api/devices/{dev}"),
            &op,
            json!({"profile": with_jammer}),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(res.json()["profile"], profile);
    let device = app.store().device(dev).await.unwrap().unwrap();
    assert!(!device.profile_pending());
    assert_eq!(device.profile_updated_at, before.profile_updated_at);
    assert_eq!(raw_profile(&app, dev).await, profile);
    assert!(commands(&app, dev).await.is_empty());
    assert!(app.bus.texts().is_empty());

    // A new device with `jammer` in its profile stores no `jammer` either.
    let res = app
        .post(
            "/api/devices",
            &op,
            json!({"imei": "860000000000002", "name": "Camión 02", "profile": with_jammer}),
        )
        .await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    assert_eq!(res.json()["profile"], profile);
    let id = res.json()["id"].as_i64().unwrap();
    assert_eq!(raw_profile(&app, id).await, profile);
}

#[tokio::test]
async fn set_jammer_is_not_a_command_type() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device(DEVICE_IMEI).await;
    online(&app, DEVICE_IMEI);
    for params in [json!({"enabled": true}), json!({"enabled": false})] {
        app.post(
            &format!("/api/devices/{dev}/commands"),
            &op,
            json!({"type": "set_jammer", "params": params}),
        )
        .await
        .assert_validation("type");
    }
    assert!(commands(&app, dev).await.is_empty());
    assert!(app.bus.texts().is_empty());
    assert_eq!(created_audits(&app).await, 0);
}

#[tokio::test]
async fn applying_a_profile_always_turns_anti_jamming_off() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device(DEVICE_IMEI).await;
    let res = app
        .post(
            &format!("/api/devices/{dev}/commands"),
            &op,
            json!({"type": "apply_profile"}),
        )
        .await;
    assert_eq!(res.status, StatusCode::ACCEPTED, "{}", res.text());
    let mut stored = commands(&app, dev).await;
    stored.reverse();
    assert_eq!(stored.len(), 12);
    let jammer: Vec<_> = stored
        .iter()
        .filter(|c| c.text.to_ascii_uppercase().starts_with("JAMMER"))
        .collect();
    assert_eq!(jammer.len(), 1);
    assert_eq!(jammer[0].kind, "set_jammer");
    assert_eq!(jammer[0].text, "JAMMER,OFF#");
    assert_eq!(jammer[0].params, json!({"enabled": false}));
    assert_eq!(stored[10].text, "JAMMER,OFF#");

    // The pipeline's profile queueing too.
    let other = app.device("860000000000002").await;
    let device = app.store().device(other).await.unwrap().unwrap();
    let queued = api::queue_profile(&app.state, &device, "system")
        .await
        .unwrap();
    assert_eq!(queued[10].kind, "set_jammer");
    assert_eq!(queued[10].text, "JAMMER,OFF#");
    assert!(!app.bus.texts().contains(&"JAMMER,ON#".to_owned()));
}

#[tokio::test]
async fn old_set_jammer_commands_still_list() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device(DEVICE_IMEI).await;
    let now = Utc::now();
    app.store()
        .create_command(&NewCommand {
            device_id: dev,
            kind: "set_jammer".into(),
            params: json!({"enabled": true}),
            text: "JAMMER,ON#".into(),
            requested_by: "system".into(),
            requested_at: now,
            expires_at: now + Duration::hours(24),
        })
        .await
        .unwrap();
    let list = app.get(&format!("/api/devices/{dev}/commands"), &op).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text());
    assert_eq!(list.json()[0]["type"], "set_jammer");
    assert_eq!(list.json()[0]["text"], "JAMMER,ON#");
}

// ------------------------------------------------------------------ L3.2 raw

#[tokio::test]
async fn raw_refuses_vehicle_control_texts() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device(DEVICE_IMEI).await;
    online(&app, DEVICE_IMEI);
    let url = format!("/api/devices/{dev}/commands");
    for text in [
        "RELAY,1#",
        "RELAY,0#",
        "relay,1#",
        "Relay#",
        "RELAY",
        "  RELAY,1#  ",
        "DYD,000000#",
        "dyd,123456#",
        "DYD#",
        "dyd",
        " DYD,000000# ",
        "HFYD,000000#",
        "hfyd,000000",
        "HFYD",
        "\tHFYD#\n",
        "JAMMER,ON#",
        "jammer,on#",
        "JAMMER,OFF#",
        "JAMMER",
        "  jammer,on  ",
    ] {
        let res = app
            .post(&url, &op, json!({"type": "raw", "params": {"text": text}}))
            .await;
        res.assert_validation("text");
        let message = res.json()["error"]["message"].as_str().unwrap().to_owned();
        assert!(
            message.contains("engine_cut") && message.contains("engine_restore"),
            "{text:?}: {message}"
        );
    }
    assert!(commands(&app, dev).await.is_empty());
    assert!(app.bus.texts().is_empty());
    assert_eq!(created_audits(&app).await, 0);
}

#[tokio::test]
async fn other_raw_texts_are_queued_as_before() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device(DEVICE_IMEI).await;
    for text in ["PARAM#", "RELAYS?#", "STATUS#"] {
        let res = app
            .post(
                &format!("/api/devices/{dev}/commands"),
                &op,
                json!({"type": "raw", "params": {"text": text}}),
            )
            .await;
        assert_eq!(res.status, StatusCode::ACCEPTED, "{text}: {}", res.text());
        let body = res.json();
        assert_eq!(body["type"], "raw");
        assert_eq!(body["text"], text);
        assert_eq!(body["params"], json!({"text": text}));
        assert_eq!(body["status"], "pending");
    }
    assert_eq!(app.bus.texts(), ["PARAM#", "RELAYS?#", "STATUS#"]);
    assert_eq!(created_audits(&app).await, 3);
}

// ------------------------------------------------------------------ L3.3 / L3.4 engine

#[tokio::test]
async fn engine_commands_for_offline_devices_are_refused() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device(DEVICE_IMEI).await;
    let url = format!("/api/devices/{dev}/commands");
    for kind in ["engine_cut", "engine_restore"] {
        let res = app
            .post(
                &url,
                &op,
                json!({"type": kind, "params": {"confirm": true}}),
            )
            .await;
        res.assert_error(StatusCode::CONFLICT, "device_offline");
    }
    assert!(commands(&app, dev).await.is_empty());
    assert!(app.bus.texts().is_empty());
    assert_eq!(created_audits(&app).await, 0);
}

#[tokio::test]
async fn engine_commands_for_online_devices_expire_after_the_command_timeout() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device(DEVICE_IMEI).await;
    online(&app, DEVICE_IMEI);
    let url = format!("/api/devices/{dev}/commands");
    for (kind, text) in [
        ("engine_cut", "DYD,000000#"),
        ("engine_restore", "HFYD,000000#"),
    ] {
        let res = app
            .post(
                &url,
                &op,
                json!({"type": kind, "params": {"confirm": true}}),
            )
            .await;
        assert_eq!(res.status, StatusCode::ACCEPTED, "{kind}: {}", res.text());
        let body = res.json();
        assert_eq!(body["status"], "pending");
        assert_eq!(body["text"], text);
        assert_eq!(body["params"], json!({"confirm": true}));
        assert_eq!(body["requested_by"], OPERATOR_EMAIL);
        let stored = app
            .store()
            .command(body["id"].as_i64().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.status, CommandStatus::Pending);
        // ApiConfig::command_timeout defaults to FLEET_COMMAND_TIMEOUT_SECS' 60 s.
        assert_eq!(
            stored.expires_at - stored.requested_at,
            Duration::seconds(60)
        );
    }
    assert_eq!(app.bus.texts(), ["DYD,000000#", "HFYD,000000#"]);
}

#[tokio::test]
async fn other_commands_for_offline_devices_stay_pending_for_the_expiry() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device(DEVICE_IMEI).await;
    let res = app
        .post(
            &format!("/api/devices/{dev}/commands"),
            &op,
            json!({"type": "status_query"}),
        )
        .await;
    assert_eq!(res.status, StatusCode::ACCEPTED, "{}", res.text());
    let stored = app
        .store()
        .command(res.json()["id"].as_i64().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.status, CommandStatus::Pending);
    assert_eq!(stored.expires_at - stored.requested_at, Duration::hours(24));
    assert_eq!(app.bus.texts(), ["STATUS#"]);
}

#[tokio::test]
async fn engine_restore_requires_confirmation() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device(DEVICE_IMEI).await;
    online(&app, DEVICE_IMEI);
    let url = format!("/api/devices/{dev}/commands");
    for params in [json!({}), json!({"confirm": false}), Value::Null] {
        app.post(
            &url,
            &op,
            json!({"type": "engine_restore", "params": params}),
        )
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "confirmation_required");
    }
    app.post(&url, &op, json!({"type": "engine_restore"}))
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "confirmation_required");
    assert!(commands(&app, dev).await.is_empty());
    assert!(app.bus.texts().is_empty());
    assert_eq!(created_audits(&app).await, 0);
}
