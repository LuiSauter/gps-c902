//! Devices, positions, trips, events, geofences, reports and settings.

mod common;

use std::collections::BTreeSet;

use axum::http::StatusCode;
use common::{TestApp, position, q, t};
use rules::ReportRow;
use serde_json::{Value, json};
use store::{EventType, NewEvent};

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object().unwrap().keys().cloned().collect()
}

#[tokio::test]
async fn device_crud_with_contract_json() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let mut live = app.state.live.subscribe();

    let res = app
        .post(
            "/api/devices",
            &op,
            json!({"imei": "860000000000001", "name": "Camión 01", "plate": "1234-ABC",
                   "sim_phone": "+59170000000", "operator": "Entel", "notes": ""}),
        )
        .await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    let dev = res.json();
    let expected: BTreeSet<String> = [
        "id",
        "imei",
        "name",
        "plate",
        "sim_phone",
        "iccid",
        "operator",
        "notes",
        "online",
        "last_seen_at",
        "last_position",
        "status",
        "profile",
        "profile_applied_at",
        "created_at",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(keys(&dev), expected);
    assert_eq!(
        dev["profile"],
        serde_json::to_value(store::ConfigProfile::default()).unwrap()
    );
    assert_eq!(dev["online"], false);
    let id = dev["id"].as_i64().unwrap();
    match live.recv().await.unwrap() {
        api::LiveMessage::DeviceUpdated(d) => assert_eq!(d.id, id),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        serde_json::to_value(api::LiveMessage::DeviceDeleted(api::DeviceDeleted {
            device_id: 7
        }))
        .unwrap(),
        json!({"type": "device_deleted", "data": {"device_id": 7}})
    );
    assert_eq!(
        serde_json::to_value(api::LiveMessage::Resync).unwrap(),
        json!({"type": "resync"})
    );

    // Online comes from the gateway.
    app.gateway
        .online
        .lock()
        .unwrap()
        .insert("860000000000001".into());
    let one = app.get(&format!("/api/devices/{id}"), &op).await.json();
    assert_eq!(one["online"], true);
    let list = app.get("/api/devices", &op).await.json();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["online"], true);

    app.post(
        "/api/devices",
        &op,
        json!({"imei": "860000000000001", "name": "Otro"}),
    )
    .await
    .assert_error(StatusCode::CONFLICT, "imei_taken");
    app.post("/api/devices", &op, json!({"imei": "1234", "name": "Otro"}))
        .await
        .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "invalid_imei");
    app.post(
        "/api/devices",
        &op,
        json!({"imei": "860000000000002", "name": "  "}),
    )
    .await
    .assert_validation("name");
    assert_eq!(
        app.store().list_devices().await.unwrap().len(),
        1,
        "nothing created"
    );

    let patched = app
        .patch(
            &format!("/api/devices/{id}"),
            &op,
            json!({"name": "Camión 1", "plate": "999-XYZ"}),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK);
    assert_eq!(
        (
            patched.json()["name"].clone(),
            patched.json()["plate"].clone()
        ),
        (json!("Camión 1"), json!("999-XYZ"))
    );
    match live.recv().await.unwrap() {
        api::LiveMessage::DeviceUpdated(d) => {
            assert_eq!((d.name.as_str(), d.online), ("Camión 1", true))
        }
        other => panic!("{other:?}"),
    }
    app.patch("/api/devices/999", &op, json!({"name": "X"}))
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");
    app.get("/api/devices/999", &op)
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");

    let actions = app.audit_actions().await;
    assert!(actions.contains(&"device.create".to_owned()));
    assert!(actions.contains(&"device.update".to_owned()));
}

#[tokio::test]
async fn deleting_a_device_with_history_is_a_conflict() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let with_history = app.device("860000000000001").await;
    let empty = app.device("860000000000002").await;
    app.store()
        .insert_position(&position(with_history, t(0), 1, 0))
        .await
        .unwrap();

    app.delete(&format!("/api/devices/{with_history}"), &op)
        .await
        .assert_error(StatusCode::CONFLICT, "device_has_history");
    assert!(app.store().device(with_history).await.unwrap().is_some());

    let mut live = app.state.live.subscribe();
    assert_eq!(
        app.delete(&format!("/api/devices/{empty}"), &op)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    assert!(app.store().device(empty).await.unwrap().is_none());
    match live.recv().await.unwrap() {
        api::LiveMessage::DeviceDeleted(d) => assert_eq!(d.device_id, empty),
        other => panic!("{other:?}"),
    }
    app.delete(&format!("/api/devices/{empty}"), &op)
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");
    assert!(
        app.audit_actions()
            .await
            .contains(&"device.delete".to_owned())
    );
}

#[tokio::test]
async fn setup_sms_uses_the_settings() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;
    app.get(&format!("/api/devices/{dev}/setup-sms"), &op)
        .await
        .assert_validation("apn");
    let res = app
        .patch("/api/settings", &op, json!({"apn": "internet.tigo.bo"}))
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    let res = app.get(&format!("/api/devices/{dev}/setup-sms"), &op).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    assert_eq!(
        res.json(),
        json!({"phone": "+59170000000",
               "messages": ["APN,internet.tigo.bo,,#", "SERVER,1,gps.nextlogsrl.com,5023,0#"]})
    );
}

async fn setup_server_sms(server_domain: &str) -> Value {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;
    let res = app
        .patch(
            "/api/settings",
            &op,
            json!({"apn": "internet.entel.bo", "server_domain": server_domain, "server_port": 5023}),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    let res = app.get(&format!("/api/devices/{dev}/setup-sms"), &op).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    res.json()["messages"][1].clone()
}

#[tokio::test]
async fn setup_sms_uses_server_0_for_an_ip_address() {
    assert_eq!(
        setup_server_sms("181.115.20.7").await,
        json!("SERVER,0,181.115.20.7,5023,0#")
    );
}

#[tokio::test]
async fn setup_sms_uses_server_1_for_a_domain() {
    assert_eq!(
        setup_server_sms("gps.example.bo").await,
        json!("SERVER,1,gps.example.bo,5023,0#")
    );
}

#[tokio::test]
async fn positions_are_ordered_by_device_time_in_a_half_open_capped_range() {
    let app = TestApp::new().await;
    let viewer = app.viewer().await;
    let dev = app.device("860000000000001").await;
    // Arrival order differs from device order (re-uploads).
    for (secs, serial) in [(300, 3), (100, 1), (200, 2), (400, 4), (0, 9)] {
        let mut p = position(dev, t(secs), serial, 10);
        p.reupload = secs < 300;
        if secs == 100 {
            p.upload_mode = Some(2);
        }
        app.store().insert_position(&p).await.unwrap();
    }
    let url = |from, to| format!("/api/devices/{dev}/positions?from={}&to={}", q(from), q(to));

    let res = app.get(&url(t(100), t(400)), &viewer).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    let times: Vec<String> = res
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["device_time"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        times,
        vec![
            "2026-12-01T12:01:40Z",
            "2026-12-01T12:03:20Z",
            "2026-12-01T12:05:00Z"
        ],
        "from inclusive, to exclusive, by device time"
    );
    assert_eq!(res.json()[0]["reupload"], true);
    assert_eq!(res.json()[0]["upload_mode"], 2, "report reason is exposed");
    assert!(
        res.json()[1]["upload_mode"].is_null(),
        "unknown reason is null"
    );

    app.get(
        &url(
            t(0),
            t(0) + chrono::Duration::days(31) + chrono::Duration::seconds(1),
        ),
        &viewer,
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "range_too_long");
    assert_eq!(
        app.get(&url(t(0), t(0) + chrono::Duration::days(31)), &viewer)
            .await
            .status,
        StatusCode::OK,
        "exactly 31 days is allowed"
    );
    // `to` defaults to now.
    let recent = chrono::Utc::now() - chrono::Duration::hours(1);
    app.store()
        .insert_position(&position(dev, recent, 50, 10))
        .await
        .unwrap();
    let open = app
        .get(
            &format!("/api/devices/{dev}/positions?from={}", q(recent)),
            &viewer,
        )
        .await;
    assert_eq!(open.status, StatusCode::OK, "{}", open.text());
    assert_eq!(open.json().as_array().unwrap().len(), 1);
    let long_ago = chrono::Utc::now() - chrono::Duration::days(32);
    app.get(
        &format!("/api/devices/{dev}/positions?from={}", q(long_ago)),
        &viewer,
    )
    .await
    .assert_error(StatusCode::UNPROCESSABLE_ENTITY, "range_too_long");
    app.get(
        &format!("/api/devices/{dev}/positions?to={}", q(t(0))),
        &viewer,
    )
    .await
    .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    app.get(
        &format!("/api/devices/{dev}/positions?from=yesterday&to={}", q(t(0))),
        &viewer,
    )
    .await
    .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    app.get(&url(t(10), t(10)), &viewer)
        .await
        .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    app.get(
        &format!(
            "/api/devices/999/positions?from={}&to={}",
            q(t(0)),
            q(t(10))
        ),
        &viewer,
    )
    .await
    .assert_error(StatusCode::NOT_FOUND, "not_found");
}

/// 10 min parked, 10 min driving east at 36 km/h, 10 min parked; one point a minute.
async fn seed_day(app: &TestApp, dev: i64) {
    for minute in 0..=30i64 {
        let serial = minute as i32;
        let driving = (10..20).contains(&minute);
        let moved = (minute.clamp(10, 20) - 10) as f64;
        let mut p = position(dev, t(minute * 60), serial, if driving { 36 } else { 0 });
        p.lon = -68.15 + moved * 0.0056;
        p.acc = Some(driving);
        if minute == 0 {
            p.address = Some("Depósito".into());
        }
        app.store().insert_position(&p).await.unwrap();
    }
}

#[tokio::test]
async fn trips_and_stops_are_computed_from_positions() {
    let app = TestApp::new().await;
    let viewer = app.viewer().await;
    let dev = app.device("860000000000001").await;
    seed_day(&app, dev).await;
    let range = format!("from={}&to={}", q(t(0)), q(t(3600)));

    let trips = app
        .get(&format!("/api/devices/{dev}/trips?{range}"), &viewer)
        .await;
    assert_eq!(trips.status, StatusCode::OK, "{}", trips.text());
    let trips = trips.json();
    assert_eq!(trips.as_array().unwrap().len(), 1, "{trips}");
    let trip = &trips[0];
    assert_eq!(
        keys(trip),
        [
            "device_id",
            "start_time",
            "end_time",
            "start",
            "end",
            "distance_km",
            "duration_s",
            "max_speed_kmh",
            "avg_speed_kmh"
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    );
    assert_eq!(trip["max_speed_kmh"], 36.0);
    assert!(
        (trip["distance_km"].as_f64().unwrap() - 5.97).abs() < 0.1,
        "{trip}"
    );
    assert_eq!(trip["start"]["address"], "Depósito");

    let stops = app
        .get(&format!("/api/devices/{dev}/stops?{range}"), &viewer)
        .await
        .json();
    assert_eq!(stops.as_array().unwrap().len(), 2, "{stops}");
    assert_eq!(stops[0]["start_time"], "2026-12-01T12:00:00Z");
    assert_eq!(stops[0]["engine_on"], false);
    assert_eq!(stops[0]["address"], "Depósito");
}

async fn event(app: &TestApp, dev: i64, secs: i64, kind: EventType, details: Value) -> i64 {
    app.store()
        .insert_event(&NewEvent {
            device_id: dev,
            time: t(secs),
            event_type: kind,
            lat: Some(-16.5),
            lon: Some(-68.15),
            details,
            dedup_key: None,
        })
        .await
        .unwrap()
        .unwrap()
        .id
}

#[tokio::test]
async fn events_filter_and_acknowledge() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let a = app.device("860000000000001").await;
    let b = app.device("860000000000002").await;
    let sos = event(&app, a, 10, EventType::Sos, json!({})).await;
    event(
        &app,
        a,
        20,
        EventType::Overspeed,
        json!({"speed_kmh": 95, "limit_kmh": 80}),
    )
    .await;
    event(&app, b, 30, EventType::PowerCut, json!({})).await;
    let range = format!("from={}&to={}", q(t(0)), q(t(3600)));

    let all = app.get(&format!("/api/events?{range}"), &op).await.json();
    let ids: Vec<i64> = all
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(all[0]["type"], "power_cut", "newest first");
    assert_eq!(all[0]["severity"], "critical");
    let by_device = app
        .get(&format!("/api/events?{range}&device_id={a}"), &op)
        .await
        .json();
    assert_eq!(by_device.as_array().unwrap().len(), 2);
    let by_type = app
        .get(&format!("/api/events?{range}&type=sos"), &op)
        .await
        .json();
    assert_eq!(by_type.as_array().unwrap().len(), 1);
    app.get(&format!("/api/events?{range}&type=nope"), &op)
        .await
        .assert_error(StatusCode::BAD_REQUEST, "invalid_request");

    let mut live = app.state.live.subscribe();
    let acked = app
        .call(
            axum::http::Method::POST,
            &format!("/api/events/{sos}/ack"),
            Some(&op),
            None,
        )
        .await;
    assert_eq!(acked.status, StatusCode::OK, "{}", acked.text());
    assert_eq!(acked.json()["acknowledged_by"], common::OPERATOR_EMAIL);
    assert!(acked.json()["acknowledged_at"].is_string());
    match live.recv().await.unwrap() {
        api::LiveMessage::Event(e) => assert_eq!(e.id, sos),
        other => panic!("{other:?}"),
    }
    let open = app
        .get(&format!("/api/events?{range}&unacknowledged=true"), &op)
        .await
        .json();
    assert_eq!(open.as_array().unwrap().len(), 2);
    app.call(
        axum::http::Method::POST,
        "/api/events/999/ack",
        Some(&op),
        None,
    )
    .await
    .assert_error(StatusCode::NOT_FOUND, "not_found");
    assert!(app.audit_actions().await.contains(&"event.ack".to_owned()));
}

#[tokio::test]
async fn geofences_are_validated_and_audited() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;

    // An open ring is accepted and stored closed.
    let polygon = json!({"name": "Depósito", "kind": "polygon",
        "coordinates": [[-68.15, -16.5], [-68.14, -16.5], [-68.14, -16.49]], "device_ids": [dev]});
    let res = app.post("/api/geofences", &op, polygon).await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    let g = res.json();
    assert_eq!(
        g["coordinates"],
        json!([
            [-68.15, -16.5],
            [-68.14, -16.5],
            [-68.14, -16.49],
            [-68.15, -16.5]
        ])
    );
    let closed = json!({"name": "Cerrada", "kind": "polygon",
        "coordinates": [[-68.15, -16.5], [-68.14, -16.5], [-68.14, -16.49], [-68.15, -16.5]]});
    let res = app.post("/api/geofences", &op, closed).await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text());
    assert_eq!(res.json()["coordinates"].as_array().unwrap().len(), 4);
    app.delete(&format!("/api/geofences/{}", res.json()["id"]), &op)
        .await;
    assert_eq!(g["color"], "#3b82f6");
    assert_eq!(g["center"], Value::Null);
    assert_eq!(g["device_ids"], json!([dev]));
    let id = g["id"].as_i64().unwrap();

    let invalid = [
        (
            json!({"name": "X", "kind": "polygon", "coordinates": [[-68.15, -16.5], [-68.14, -16.5]]}),
            "coordinates",
        ),
        (
            json!({"name": "X", "kind": "polygon", "coordinates": [[-200.0, -16.5], [-68.14, -16.5], [-68.1, -16.4]]}),
            "coordinates",
        ),
        (
            json!({"name": "X", "kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 0}),
            "radius_m",
        ),
        (
            json!({"name": "X", "kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 9.9}),
            "radius_m",
        ),
        (
            json!({"name": "X", "kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 100001}),
            "radius_m",
        ),
        (
            json!({"name": "X", "kind": "circle", "radius_m": 50}),
            "center",
        ),
        (
            json!({"name": "X", "kind": "square", "radius_m": 50}),
            "kind",
        ),
        (
            json!({"name": " ", "kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 50}),
            "name",
        ),
        (
            json!({"name": "X", "kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 50, "color": "red"}),
            "color",
        ),
        (
            json!({"name": "X", "kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 50, "device_ids": [999]}),
            "device_ids",
        ),
    ];
    for (body, field) in invalid {
        app.post("/api/geofences", &op, body)
            .await
            .assert_validation(field);
    }
    let ok_circle = json!({"name": "C", "kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 10});
    let res = app.post("/api/geofences", &op, ok_circle).await;
    assert_eq!(
        res.status,
        StatusCode::CREATED,
        "10 m is allowed: {}",
        res.text()
    );
    app.delete(&format!("/api/geofences/{}", res.json()["id"]), &op)
        .await;

    // Switch to a circle: the polygon ring is dropped.
    let res = app
        .patch(&format!("/api/geofences/{id}"), &op,
               json!({"kind": "circle", "center": {"lat": -16.5, "lon": -68.1}, "radius_m": 250, "color": "#ff0000"}))
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    let g = res.json();
    assert_eq!(
        (
            g["kind"].clone(),
            g["radius_m"].clone(),
            g["coordinates"].clone()
        ),
        (json!("circle"), json!(250.0), json!([]))
    );
    assert_eq!(g["name"], "Depósito", "unchanged fields kept");
    app.patch(
        &format!("/api/geofences/{id}"),
        &op,
        json!({"radius_m": -1}),
    )
    .await
    .assert_validation("radius_m");
    app.patch("/api/geofences/999", &op, json!({"name": "X"}))
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");

    let list = app.get("/api/geofences", &op).await.json();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(
        app.delete(&format!("/api/geofences/{id}"), &op)
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    app.delete(&format!("/api/geofences/{id}"), &op)
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");
    let actions = app.audit_actions().await;
    for action in ["geofence.create", "geofence.update", "geofence.delete"] {
        assert!(actions.contains(&action.to_owned()), "{action}");
    }
}

#[tokio::test]
async fn reports_as_json_csv_and_xlsx() {
    let app = TestApp::new().await;
    let viewer = app.viewer().await;
    let dev = app.device("860000000000001").await;
    seed_day(&app, dev).await;
    event(
        &app,
        dev,
        900,
        EventType::Overspeed,
        json!({"speed_kmh": 95, "limit_kmh": 80}),
    )
    .await;
    let range = format!("from={}&to={}", q(t(0)), q(t(3600)));

    let summary = app
        .get(&format!("/api/reports/summary?{range}"), &viewer)
        .await;
    assert_eq!(summary.status, StatusCode::OK, "{}", summary.text());
    let rows = summary.json();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(
        keys(&rows[0]),
        [
            "device_id",
            "distance_km",
            "engine_hours",
            "trips",
            "stops",
            "max_speed_kmh",
            "overspeed_count",
            "alarm_count"
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    );
    assert_eq!(
        (rows[0]["trips"].clone(), rows[0]["overspeed_count"].clone()),
        (json!(1), json!(1))
    );

    let csv = app
        .get(
            &format!("/api/reports/trips?{range}&format=csv&device_id={dev}"),
            &viewer,
        )
        .await;
    assert_eq!(csv.status, StatusCode::OK, "{}", csv.text());
    assert_eq!(csv.header("content-type"), "text/csv; charset=utf-8");
    assert_eq!(
        csv.header("content-disposition"),
        "attachment; filename=\"trips_2026-12-01_2026-12-01.csv\""
    );
    let text = csv.text();
    let first_line = text
        .trim_start_matches('\u{feff}')
        .lines()
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(first_line, <rules::Trip as ReportRow>::HEADERS.join(","));
    assert_eq!(text.lines().count(), 2, "header + one trip");

    let xlsx = app
        .get(
            &format!("/api/reports/overspeed?{range}&format=xlsx"),
            &viewer,
        )
        .await;
    assert_eq!(xlsx.status, StatusCode::OK);
    assert_eq!(
        xlsx.header("content-type"),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    );
    assert_eq!(
        xlsx.header("content-disposition"),
        "attachment; filename=\"overspeed_2026-12-01_2026-12-01.xlsx\""
    );
    assert_eq!(&xlsx.body[..2], b"PK", "zip container");

    for kind in ["stops", "events", "geofence_visits", "overspeed"] {
        let res = app
            .get(&format!("/api/reports/{kind}?{range}"), &viewer)
            .await;
        assert_eq!(res.status, StatusCode::OK, "{kind}: {}", res.text());
        assert!(res.json().is_array());
    }
    app.get(&format!("/api/reports/nope?{range}"), &viewer)
        .await
        .assert_error(StatusCode::NOT_FOUND, "not_found");
    app.get(&format!("/api/reports/trips?{range}&format=pdf"), &viewer)
        .await
        .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
    app.get(
        &format!("/api/reports/trips?{range}&device_id=999"),
        &viewer,
    )
    .await
    .assert_error(StatusCode::NOT_FOUND, "not_found");
    app.get("/api/reports/trips", &viewer)
        .await
        .assert_error(StatusCode::BAD_REQUEST, "invalid_request");
}

#[tokio::test]
async fn settings_hide_the_command_password_from_viewers() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let viewer = app.viewer().await;

    let full = app.get("/api/settings", &op).await.json();
    assert_eq!(
        full,
        json!({"engine_cut_max_speed_kmh": 20, "command_password": "000000", "apn": "",
               "server_domain": "gps.nextlogsrl.com", "server_port": 5023,
               "harsh_accel_kmh_per_s": 8, "harsh_brake_kmh_per_s": 10, "stop_speed_kmh": 3,
               "min_stop_minutes": 3, "idle_minutes": 5, "continuous_driving_minutes": 240,
               "maintenance_interval_km": 5000})
    );
    let seen = app.get("/api/settings", &viewer).await.json();
    assert!(seen.get("command_password").is_none(), "{seen}");
    assert_eq!(seen["engine_cut_max_speed_kmh"], 20);

    let res = app
        .patch(
            "/api/settings",
            &op,
            json!({"engine_cut_max_speed_kmh": 15, "apn": "internet.tigo.bo"}),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json()["engine_cut_max_speed_kmh"], 15);
    assert_eq!(res.json()["command_password"], "000000");

    for (body, field) in [
        (
            json!({"engine_cut_max_speed_kmh": -1}),
            "engine_cut_max_speed_kmh",
        ),
        (
            json!({"engine_cut_max_speed_kmh": 121}),
            "engine_cut_max_speed_kmh",
        ),
        (json!({"command_password": "12-ab"}), "command_password"),
        (json!({"command_password": ""}), "command_password"),
        (
            json!({"command_password": "12345678901234567"}),
            "command_password",
        ),
        (json!({"server_port": 0}), "server_port"),
        (json!({"server_port": 65536}), "server_port"),
        (json!({"server_domain": "bad domain"}), "server_domain"),
        (json!({"apn": "a,b"}), "apn"),
    ] {
        app.patch("/api/settings", &op, body.clone())
            .await
            .assert_validation(field);
    }
    // Boundaries that are allowed.
    for body in [
        json!({"engine_cut_max_speed_kmh": 0}),
        json!({"engine_cut_max_speed_kmh": 120}),
        json!({"command_password": "Ab12"}),
        json!({"server_port": 65535}),
    ] {
        assert_eq!(
            app.patch("/api/settings", &op, body.clone()).await.status,
            StatusCode::OK,
            "{body}"
        );
    }
    app.patch(
        "/api/settings",
        &op,
        json!({"engine_cut_max_speed_kmh": 15, "command_password": "000000", "server_port": 5023}),
    )
    .await;
    let after = app.store().settings().await.unwrap();
    assert_eq!(
        (after.engine_cut_max_speed_kmh, after.apn.as_str()),
        (15, "internet.tigo.bo")
    );
    let audit = app
        .store()
        .list_audit(
            chrono::Utc::now() - chrono::Duration::hours(1),
            chrono::Utc::now() + chrono::Duration::hours(1),
            10,
        )
        .await
        .unwrap();
    // Newest first: the first update is the last entry.
    let entry = audit
        .iter()
        .rev()
        .find(|a| a.action == "settings.update")
        .unwrap();
    assert_eq!(
        entry.details["fields"],
        json!(["engine_cut_max_speed_kmh", "apn"])
    );
}
