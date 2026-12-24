//! Commands (T5): validation, device texts, the engine-cut guard and profiles.

mod common;

use api::LiveMessage;
use axum::http::StatusCode;
use chrono::{Duration, Utc};
use common::{TestApp, position};
use serde_json::{Value, json};
use store::{CommandStatus, DevicePatch};

fn online(app: &TestApp, imei: &str) {
    app.gateway.online.lock().unwrap().insert(imei.to_owned());
}

async fn command_count(app: &TestApp, dev: i64) -> usize {
    app.store()
        .list_device_commands(dev, 1000)
        .await
        .unwrap()
        .len()
}

#[tokio::test]
async fn engine_cut_requires_confirmation() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;
    let url = format!("/api/devices/{dev}/commands");

    for params in [json!({}), json!({"confirm": false}), Value::Null] {
        app.post(&url, &op, json!({"type": "engine_cut", "params": params}))
            .await
            .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "confirmation_required");
    }
    app.post(&url, &op, json!({"type": "engine_cut"}))
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "confirmation_required");
    assert_eq!(command_count(&app, dev).await, 0);
    assert!(app.bus.texts().is_empty());
}

#[tokio::test]
async fn engine_cut_is_refused_while_driving_fast() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;
    online(&app, "860000000000001");
    app.store()
        .insert_position(&position(dev, Utc::now() - Duration::seconds(10), 1, 50))
        .await
        .unwrap();

    let res = app
        .post(
            &format!("/api/devices/{dev}/commands"),
            &op,
            json!({"type": "engine_cut", "params": {"confirm": true}}),
        )
        .await;
    res.assert_error(StatusCode::CONFLICT, "speed_too_high");
    let details = &res.json()["error"]["details"];
    assert_eq!(
        (details["speed_kmh"].as_f64(), details["limit_kmh"].as_f64()),
        (Some(50.0), Some(20.0))
    );
    assert_eq!(command_count(&app, dev).await, 0);
    assert!(app.bus.texts().is_empty());
    let audit = app
        .store()
        .list_audit(
            Utc::now() - Duration::hours(1),
            Utc::now() + Duration::hours(1),
            10,
        )
        .await
        .unwrap();
    let refused = audit
        .iter()
        .find(|a| a.action == "command.refused")
        .expect("refusal audited");
    assert_eq!(refused.username.as_deref(), Some(common::OPERATOR_EMAIL));
    assert_eq!(refused.details["speed_kmh"].as_f64(), Some(50.0));
    assert_eq!(refused.details["max_speed_kmh"].as_f64(), Some(20.0));
}

#[tokio::test]
async fn engine_cut_with_a_stale_or_slow_position_is_queued() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let res = app
        .patch("/api/settings", &op, json!({"command_password": "123456"}))
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    let stale = app.device("860000000000001").await;
    let slow = app.device("860000000000002").await;
    online(&app, "860000000000001");
    online(&app, "860000000000002");
    app.store()
        .insert_position(&position(stale, Utc::now() - Duration::minutes(10), 1, 50))
        .await
        .unwrap();
    app.store()
        .insert_position(&position(slow, Utc::now() - Duration::seconds(5), 1, 5))
        .await
        .unwrap();
    let mut live = app.state.live.subscribe();

    for dev in [stale, slow] {
        let res = app
            .post(
                &format!("/api/devices/{dev}/commands"),
                &op,
                json!({"type": "engine_cut", "params": {"confirm": true}}),
            )
            .await;
        assert_eq!(res.status, StatusCode::ACCEPTED, "{}", res.text());
        let body = res.json();
        assert_eq!(body["text"], "DYD,123456#");
        assert_eq!(body["type"], "engine_cut");
        assert_eq!(body["status"], "pending");
        assert_eq!(body["requested_by"], common::OPERATOR_EMAIL);
        assert_eq!(body["params"], json!({"confirm": true}));
        let stored = app
            .store()
            .command(body["id"].as_i64().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.status, CommandStatus::Pending);
        // Engine commands expire after the command timeout (default 60 s), never 24 h.
        assert_eq!(
            stored.expires_at - stored.requested_at,
            Duration::seconds(60)
        );
        match live.recv().await.unwrap() {
            LiveMessage::Command(c) => assert_eq!(c.id, stored.id),
            other => panic!("unexpected live message {other:?}"),
        }
    }
    assert_eq!(app.bus.texts(), vec!["DYD,123456#", "DYD,123456#"]);
    let actions = app.audit_actions().await;
    assert_eq!(
        actions.iter().filter(|a| *a == "command.create").count(),
        2,
        "{actions:?}"
    );
}

#[tokio::test]
async fn each_command_type_stores_its_device_text() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;
    online(&app, "860000000000001");
    let cases = [
        ("engine_restore", json!({"confirm": true}), "HFYD,000000#"),
        ("position_query", json!({}), "DWXX,000000#"),
        ("status_query", json!({}), "STATUS#"),
        ("param_query", json!({}), "PARAM#"),
        ("version_query", json!({}), "VERSION#"),
        ("reset", json!({}), "RESET#"),
        (
            "set_timer",
            json!({"acc_on_secs": 10, "acc_off_secs": 300}),
            "TIMER,10,300#",
        ),
        (
            "set_alarm",
            json!({"alarm": "vibration", "enabled": true, "mode": "gprs_sms"}),
            "SENALM,ON,1#",
        ),
        (
            "set_alarm",
            json!({"alarm": "power_cut", "enabled": true, "mode": "gprs"}),
            "POWERALM,ON,0,5,300#",
        ),
        (
            "set_alarm",
            json!({"alarm": "acc_on", "enabled": true, "mode": "gprs"}),
            "ACCALM,ON,0#",
        ),
        (
            "set_alarm",
            json!({"alarm": "acc_off", "enabled": false, "mode": "gprs"}),
            "ACCOFFALM,OFF#",
        ),
        (
            "set_alarm",
            json!({"alarm": "sos", "enabled": true, "mode": "gprs_sms_call"}),
            "SOSALM,ON,2#",
        ),
        (
            "set_center_numbers",
            json!({"numbers": ["+59170000000", "70000001"]}),
            "CENTER,A,+59170000000,70000001#",
        ),
        ("set_center_numbers", json!({"numbers": []}), "CENTER,D#"),
        ("set_timezone", json!({"value": "W,4,0"}), "GMT,W,4,0#"),
        ("set_v3", json!({"enabled": true}), "SZCS#GT06SEL=1"),
        (
            "set_ext_voltage_report",
            json!({"enabled": false}),
            "SZCS#GT06IEXVOL=0",
        ),
        (
            "set_iccid_report",
            json!({"enabled": true}),
            "SZCS#GT06ICCID=1",
        ),
        ("raw", json!({"text": "CXCS#GT06SEL"}), "CXCS#GT06SEL"),
    ];
    for (kind, params, text) in &cases {
        let res = app
            .post(
                &format!("/api/devices/{dev}/commands"),
                &op,
                json!({"type": kind, "params": params}),
            )
            .await;
        assert_eq!(res.status, StatusCode::ACCEPTED, "{kind}: {}", res.text());
        let id = res.json()["id"].as_i64().unwrap();
        let stored = app.store().command(id).await.unwrap().unwrap();
        assert_eq!((stored.kind.as_str(), stored.text.as_str()), (*kind, *text));
    }
    assert_eq!(app.bus.texts().len(), cases.len());
    let raw_audit = app
        .store()
        .list_audit(
            Utc::now() - Duration::hours(1),
            Utc::now() + Duration::hours(1),
            100,
        )
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.details["type"] == "raw")
        .expect("raw command audited");
    assert_eq!(raw_audit.action, "command.create");
    assert_eq!(raw_audit.details["text"], "CXCS#GT06SEL");

    // Listing: newest first, at most 100.
    let list = app
        .get(&format!("/api/devices/{dev}/commands"), &op)
        .await
        .json();
    assert_eq!(list.as_array().unwrap().len(), cases.len());
    assert_eq!(list[0]["type"], "raw");
    let one = app
        .get(&format!("/api/commands/{}", list[0]["id"]), &op)
        .await;
    assert_eq!(one.json()["text"], "CXCS#GT06SEL");
}

#[tokio::test]
async fn invalid_commands_are_rejected_without_side_effects() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;
    let url = format!("/api/devices/{dev}/commands");

    app.post(&url, &op, json!({"type": "fly", "params": {}}))
        .await
        .assert_validation("type");
    let invalid = [
        json!({"type": "set_timer", "params": {"acc_on_secs": 61, "acc_off_secs": 300}}),
        json!({"type": "set_timer", "params": {"acc_on_secs": 10}}),
        json!({"type": "set_alarm", "params": {"alarm": "door", "enabled": true, "mode": "gprs"}}),
        json!({"type": "set_center_numbers", "params": {"numbers": ["1", "2", "3", "4"]}}),
        json!({"type": "set_center_numbers", "params": {"numbers": ["+591 700"]}}),
        json!({"type": "set_timezone", "params": {"value": "X,4,0"}}),
        json!({"type": "raw", "params": {"text": ""}}),
        json!({"type": "status_query", "params": {"extra": 1}}),
        json!({"type": "status_query", "params": [1]}),
    ];
    for body in invalid {
        let res = app.post(&url, &op, body.clone()).await;
        res.assert_error(StatusCode::UNPROCESSABLE_ENTITY, "validation_failed");
        let field = res.json()["error"]["details"]["field"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(field.starts_with("params"), "{body}: {field}");
    }
    app.post(
        &url,
        &op,
        json!({"type": "set_timer", "params": {"acc_on_secs": 61, "acc_off_secs": 300}}),
    )
    .await
    .assert_validation("params.acc_on_secs");
    app.post(
        "/api/devices/999/commands",
        &op,
        json!({"type": "status_query"}),
    )
    .await
    .assert_error(StatusCode::NOT_FOUND, "not_found");
    assert_eq!(command_count(&app, dev).await, 0);
    assert!(app.bus.texts().is_empty());
}

#[tokio::test]
async fn viewers_see_command_texts_without_the_password() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let viewer = app.viewer().await;
    let dev = app.device("860000000000001").await;
    online(&app, "860000000000001");
    let res = app
        .post(
            &format!("/api/devices/{dev}/commands"),
            &op,
            json!({"type": "engine_restore", "params": {"confirm": true}}),
        )
        .await;
    let id = res.json()["id"].as_i64().unwrap();
    assert_eq!(res.json()["text"], "HFYD,000000#");

    let seen = app
        .get(&format!("/api/commands/{id}"), &viewer)
        .await
        .json();
    assert_eq!(seen["text"], "HFYD,******#");
    let list = app
        .get(&format!("/api/devices/{dev}/commands"), &viewer)
        .await
        .json();
    assert_eq!(list[0]["text"], "HFYD,******#");
    app.get("/api/commands/999", &viewer)
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");
}

const FULL_PROFILE_TEXTS: [&str; 12] = [
    "TIMER,10,300#",
    "SENALM,ON,0#",
    "POWERALM,ON,0,5,300#",
    "ACCALM,ON,0#",
    "ACCOFFALM,ON,0#",
    "SOSALM,ON,1#",
    "CENTER,A,+59170000001#",
    "SZCS#GT06SEL=1",
    "SZCS#GT06IEXVOL=1",
    "SZCS#GT06ICCID=1",
    "JAMMER,OFF#",
    "GMT,W,4,0#",
];

#[tokio::test]
async fn apply_profile_queues_one_command_per_setting() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;
    let mut profile = store::ConfigProfile {
        center_numbers: vec!["+59170000001".into()],
        ..store::ConfigProfile::default()
    };
    profile.alarms.sos.mode = store::AlarmMode::GprsSms;
    app.store()
        .update_device(
            dev,
            &DevicePatch {
                profile: Some(profile),
                ..DevicePatch::default()
            },
        )
        .await
        .unwrap();

    let res = app
        .post(
            &format!("/api/devices/{dev}/commands"),
            &op,
            json!({"type": "apply_profile", "params": {}}),
        )
        .await;
    assert_eq!(res.status, StatusCode::ACCEPTED, "{}", res.text());
    let first = res.json();
    assert_eq!(first["type"], "set_timer", "the first command is returned");
    assert_eq!(first["text"], "TIMER,10,300#");

    let mut stored = app.store().list_device_commands(dev, 100).await.unwrap();
    stored.reverse();
    let texts: Vec<&str> = stored.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, FULL_PROFILE_TEXTS);
    let kinds: Vec<&str> = stored.iter().map(|c| c.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "set_timer",
            "set_alarm",
            "set_alarm",
            "set_alarm",
            "set_alarm",
            "set_alarm",
            "set_center_numbers",
            "set_v3",
            "set_ext_voltage_report",
            "set_iccid_report",
            "set_jammer",
            "set_timezone"
        ]
    );
    assert_eq!(
        stored[5].params,
        json!({"alarm": "sos", "enabled": true, "mode": "gprs_sms"})
    );
    assert_eq!(app.bus.texts(), FULL_PROFILE_TEXTS);
    let device = app.store().device(dev).await.unwrap().unwrap();
    assert!(!device.profile_pending(), "profile marked as applied");
    assert!(device.profile_applied_at.is_some());
}

#[tokio::test]
async fn changing_an_applied_profile_queues_the_changed_settings() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;

    // Never applied: a change waits for the first login (no commands).
    let mut profile = serde_json::to_value(store::ConfigProfile::default()).unwrap();
    profile["timer_acc_on_secs"] = json!(15);
    let res = app
        .patch(
            &format!("/api/devices/{dev}"),
            &op,
            json!({"profile": profile}),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(command_count(&app, dev).await, 0);
    assert!(res.json()["profile_applied_at"].is_null());

    app.post(
        &format!("/api/devices/{dev}/commands"),
        &op,
        json!({"type": "apply_profile"}),
    )
    .await;
    assert_eq!(command_count(&app, dev).await, 12);

    profile["timer_acc_off_secs"] = json!(600);
    profile["overspeed_kmh"] = json!(90);
    let res = app
        .patch(
            &format!("/api/devices/{dev}"),
            &op,
            json!({"profile": profile}),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json()["profile"]["timer_acc_off_secs"], 600);
    let latest = app.store().list_device_commands(dev, 1).await.unwrap();
    assert_eq!(
        command_count(&app, dev).await,
        13,
        "only the timer changed on the device"
    );
    assert_eq!(latest[0].text, "TIMER,15,600#");
    assert!(
        !app.store()
            .device(dev)
            .await
            .unwrap()
            .unwrap()
            .profile_pending()
    );

    // Invalid profiles are refused.
    profile["timer_acc_on_secs"] = json!(1);
    app.patch(
        &format!("/api/devices/{dev}"),
        &op,
        json!({"profile": profile}),
    )
    .await
    .assert_validation("profile.timer_acc_on_secs");
    profile["timer_acc_on_secs"] = json!(10);
    profile["center_numbers"] = json!([
        "+59170000001",
        "+59170000002",
        "+59170000003",
        "+59170000004"
    ]);
    app.patch(
        &format!("/api/devices/{dev}"),
        &op,
        json!({"profile": profile}),
    )
    .await
    .assert_validation("profile.center_numbers");
    assert_eq!(command_count(&app, dev).await, 13, "nothing queued");
}

#[tokio::test]
async fn queue_profile_is_shared_with_the_pipeline() {
    let app = TestApp::new().await;
    let dev = app.device("860000000000001").await;
    let device = app.store().device(dev).await.unwrap().unwrap();
    assert!(device.profile_pending());
    let queued = api::queue_profile(&app.state, &device, "system")
        .await
        .unwrap();
    assert_eq!(queued.len(), 12);
    assert!(queued.iter().all(|c| c.requested_by == "system"));
    assert_eq!(queued[0].text, "TIMER,10,300#");
    assert_eq!(
        queued[6].text, "CENTER,D#",
        "default profile has no center numbers"
    );
    assert!(
        !app.store()
            .device(dev)
            .await
            .unwrap()
            .unwrap()
            .profile_pending()
    );
    assert_eq!(app.bus.texts().len(), 12);
}
