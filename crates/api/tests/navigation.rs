//! Navigation-event settings (L4 of `odd/tasks/navigation-events.md`): validation,
//! audit, the event types in the events list, and the trip/stop reports that share the
//! stop thresholds.

mod common;

use axum::http::StatusCode;
use common::{TestApp, position, q, t};
use rules::{TripConfig, detect_trips_and_stops};
use serde_json::{Value, json};
use store::{EventType, NewEvent};

const DEFAULTS: [(&str, i64); 7] = [
    ("harsh_accel_kmh_per_s", 8),
    ("harsh_brake_kmh_per_s", 10),
    ("stop_speed_kmh", 3),
    ("min_stop_minutes", 3),
    ("idle_minutes", 5),
    ("continuous_driving_minutes", 240),
    ("maintenance_interval_km", 5000),
];

/// Field, lowest and highest accepted value.
const RANGES: [(&str, i64, i64); 7] = [
    ("harsh_accel_kmh_per_s", 1, 50),
    ("harsh_brake_kmh_per_s", 1, 50),
    ("stop_speed_kmh", 0, 20),
    ("min_stop_minutes", 1, 120),
    ("idle_minutes", 1, 240),
    ("continuous_driving_minutes", 15, 720),
    ("maintenance_interval_km", 0, 100_000),
];

fn full_defaults() -> Value {
    let mut v = json!({"engine_cut_max_speed_kmh": 20, "command_password": "000000", "apn": "",
                       "server_domain": "gps.nextlogsrl.com", "server_port": 5023});
    for (k, d) in DEFAULTS {
        v[k] = json!(d);
    }
    v
}

#[tokio::test]
async fn settings_expose_the_navigation_thresholds_with_their_defaults() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let viewer = app.viewer().await;

    let res = app.get("/api/settings", &op).await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json(), full_defaults());
    // Viewers read every threshold (only the command password is hidden).
    let mut seen = full_defaults();
    seen.as_object_mut().unwrap().remove("command_password");
    let res = app.get("/api/settings", &viewer).await;
    assert_eq!(res.status, StatusCode::OK);
    assert_eq!(res.json(), seen);
    // ...and cannot change them.
    app.patch("/api/settings", &viewer, json!({"idle_minutes": 10}))
        .await
        .assert_error(StatusCode::FORBIDDEN, "forbidden");
    assert_eq!(app.get("/api/settings", &op).await.json(), full_defaults());
}

#[tokio::test]
async fn navigation_thresholds_are_validated_at_both_boundaries() {
    let app = TestApp::new().await;
    let op = app.operator().await;

    for (field, low, high) in RANGES {
        for bad in [low - 1, high + 1] {
            let before = app.get("/api/settings", &op).await.json();
            let res = app.patch("/api/settings", &op, json!({ field: bad })).await;
            res.assert_validation(field);
            let (lo, hi) = (low, high);
            assert_eq!(
                res.json()["error"]["message"],
                format!("{field} must be {lo}-{hi}"),
                "{field} = {bad}"
            );
            assert_eq!(
                app.get("/api/settings", &op).await.json(),
                before,
                "rejected {field} = {bad} leaves the settings unchanged"
            );
        }
        for ok in [low, high] {
            let res = app.patch("/api/settings", &op, json!({ field: ok })).await;
            assert_eq!(res.status, StatusCode::OK, "{field} = {ok}: {}", res.text());
            assert_eq!(res.json()[field], ok);
            assert_eq!(app.get("/api/settings", &op).await.json()[field], ok);
        }
    }
    // One invalid field rejects the whole body: the valid one is not applied either.
    let before = app.get("/api/settings", &op).await.json();
    app.patch(
        "/api/settings",
        &op,
        json!({"idle_minutes": 30, "continuous_driving_minutes": 14}),
    )
    .await
    .assert_validation("continuous_driving_minutes");
    assert_eq!(app.get("/api/settings", &op).await.json(), before);
    assert_eq!(
        app.store().settings().await.unwrap().idle_minutes,
        before["idle_minutes"].as_i64().unwrap() as i32
    );
}

#[tokio::test]
async fn changing_navigation_thresholds_is_audited() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let body = json!({
        "harsh_accel_kmh_per_s": 9, "harsh_brake_kmh_per_s": 11, "stop_speed_kmh": 5,
        "min_stop_minutes": 4, "idle_minutes": 6, "continuous_driving_minutes": 180,
        "maintenance_interval_km": 0
    });
    let res = app.patch("/api/settings", &op, body.clone()).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    let mut expected = full_defaults();
    for (k, v) in body.as_object().unwrap() {
        expected[k] = v.clone();
    }
    assert_eq!(res.json(), expected);
    assert_eq!(app.get("/api/settings", &op).await.json(), expected);

    let audit = app
        .store()
        .list_audit(
            chrono::Utc::now() - chrono::Duration::hours(1),
            chrono::Utc::now() + chrono::Duration::hours(1),
            10,
        )
        .await
        .unwrap();
    let entry = audit
        .iter()
        .find(|a| a.action == "settings.update")
        .expect("audited");
    assert_eq!(entry.username.as_deref(), Some(common::OPERATOR_EMAIL));
    assert_eq!(
        entry.details["fields"],
        json!([
            "harsh_accel_kmh_per_s",
            "harsh_brake_kmh_per_s",
            "stop_speed_kmh",
            "min_stop_minutes",
            "idle_minutes",
            "continuous_driving_minutes",
            "maintenance_interval_km"
        ])
    );
    assert_eq!(entry.details["values"], body);
}

#[tokio::test]
async fn navigation_events_are_listed_with_their_details() {
    let app = TestApp::new().await;
    let viewer = app.viewer().await;
    let dev = app.device("860000000000001").await;
    let cases = [
        (EventType::TripStart, "info", json!({})),
        (
            EventType::TripEnd,
            "info",
            json!({"distance_km": 12.345, "duration_secs": 1500}),
        ),
        (EventType::Idle, "warning", json!({"duration_secs": 300})),
        (
            EventType::ContinuousDriving,
            "warning",
            json!({"duration_secs": 14400}),
        ),
        (
            EventType::MaintenanceDue,
            "warning",
            json!({"odometer_km": 5001.0, "milestone_km": 5000}),
        ),
        (
            EventType::HarshBraking,
            "warning",
            json!({"source": "computed", "from_kmh": 60.0, "to_kmh": 40.0, "rate_kmh_per_s": 10.0}),
        ),
    ];
    let range = format!("from={}&to={}", q(t(0)), q(t(3600)));
    for (i, (kind, severity, details)) in cases.iter().enumerate() {
        let stored = app
            .store()
            .insert_event(&NewEvent {
                device_id: dev,
                time: t(i as i64 * 60),
                event_type: *kind,
                lat: Some(-17.78),
                lon: Some(-63.18),
                details: details.clone(),
                dedup_key: None,
            })
            .await
            .unwrap()
            .unwrap();
        let res = app
            .get(&format!("/api/events?{range}&type={kind}"), &viewer)
            .await;
        assert_eq!(res.status, StatusCode::OK, "{kind}: {}", res.text());
        assert_eq!(
            res.json(),
            json!([{
                "id": stored.id, "device_id": dev,
                "time": common::iso(t(i as i64 * 60)), "type": kind.as_str(),
                "severity": severity, "lat": -17.78, "lon": -63.18, "details": details,
                "acknowledged_at": null, "acknowledged_by": null
            }]),
            "{kind}"
        );
    }
}

/// 10 min parked, 10 min driving east at 36 km/h, 10 min parked; one point a minute.
async fn seed_day(app: &TestApp, dev: i64) {
    for minute in 0..=30i64 {
        let driving = (10..20).contains(&minute);
        let moved = (minute.clamp(10, 20) - 10) as f64;
        let mut p = position(
            dev,
            t(minute * 60),
            minute as i32,
            if driving { 36 } else { 0 },
        );
        p.lon = -68.15 + moved * 0.0056;
        p.acc = Some(driving);
        app.store().insert_position(&p).await.unwrap();
    }
}

/// Start, end and duration of each trip or stop.
fn spans(list: &Value) -> Vec<(Value, Value, Value)> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["start_time"].clone(),
                x["end_time"].clone(),
                x["duration_s"].clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn default_settings_give_the_same_trips_and_stops_as_the_old_constants() {
    let app = TestApp::new().await;
    let viewer = app.viewer().await;
    let dev = app.device("860000000000001").await;
    seed_day(&app, dev).await;
    let range = format!("from={}&to={}", q(t(0)), q(t(3600)));

    // The old reports: TripConfig::default() over the stored positions.
    let positions = app.store().positions(dev, t(0), t(3600)).await.unwrap();
    let points: Vec<rules::TrackPoint> = positions
        .iter()
        .map(|p| rules::TrackPoint {
            time: p.device_time,
            lat: p.lat,
            lon: p.lon,
            speed_kmh: f64::from(p.speed_kmh),
            acc: p.acc,
            valid_fix: p.valid_fix,
            mileage_km: p.mileage_km,
        })
        .collect();
    let old = detect_trips_and_stops(dev, &points, &TripConfig::default());
    assert_eq!((old.trips.len(), old.stops.len()), (1, 2));

    let trips = app
        .get(&format!("/api/devices/{dev}/trips?{range}"), &viewer)
        .await
        .json();
    let stops = app
        .get(&format!("/api/devices/{dev}/stops?{range}"), &viewer)
        .await
        .json();
    assert_eq!(trips, json!(old.trips));
    assert_eq!(stops, json!(old.stops));
    let report_trips = app
        .get(&format!("/api/reports/trips?{range}"), &viewer)
        .await
        .json();
    let report_stops = app
        .get(&format!("/api/reports/stops?{range}"), &viewer)
        .await
        .json();
    assert_eq!(report_trips, json!(old.trips));
    assert_eq!(report_stops, json!(old.stops));
    let summary = app
        .get(&format!("/api/reports/summary?{range}"), &viewer)
        .await
        .json();
    assert_eq!(
        (summary[0]["trips"].clone(), summary[0]["stops"].clone()),
        (json!(1), json!(2))
    );
}

#[tokio::test]
async fn reports_use_the_stop_thresholds_of_the_settings() {
    let app = TestApp::new().await;
    let op = app.operator().await;
    let dev = app.device("860000000000001").await;
    seed_day(&app, dev).await;
    let range = format!("from={}&to={}", q(t(0)), q(t(3600)));
    let get = |path: String| {
        let app = &app;
        let op = op.clone();
        async move {
            let res = app.get(&path, &op).await;
            assert_eq!(res.status, StatusCode::OK, "{path}: {}", res.text());
            res.json()
        }
    };

    // min_stop_minutes 15: the two 10-minute stops no longer count, one trip remains.
    let res = app
        .patch("/api/settings", &op, json!({"min_stop_minutes": 15}))
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text());
    let trips = get(format!("/api/devices/{dev}/trips?{range}")).await;
    assert_eq!(
        spans(&trips),
        [(
            json!(common::iso(t(0))),
            json!(common::iso(t(1800))),
            json!(1800)
        )]
    );
    assert_eq!(
        get(format!("/api/devices/{dev}/stops?{range}")).await,
        json!([])
    );
    assert_eq!(get(format!("/api/reports/trips?{range}")).await, trips);
    assert_eq!(get(format!("/api/reports/stops?{range}")).await, json!([]));
    let summary = get(format!("/api/reports/summary?{range}")).await;
    assert_eq!(
        (summary[0]["trips"].clone(), summary[0]["stops"].clone()),
        (json!(1), json!(0))
    );

    // stop_speed_kmh: a device crawling at 10 km/h (no ACC) for 10 minutes.
    app.patch("/api/settings", &op, json!({"min_stop_minutes": 3}))
        .await;
    let slow = app.device("860000000000002").await;
    for minute in 0..=10i64 {
        let mut p = position(slow, t(minute * 60), minute as i32, 10);
        p.acc = None;
        app.store().insert_position(&p).await.unwrap();
    }
    let path = format!("/api/devices/{slow}/stops?{range}");
    assert_eq!(get(path.clone()).await, json!([]), "10 > 3 km/h: moving");
    app.patch("/api/settings", &op, json!({"stop_speed_kmh": 20}))
        .await;
    let stops = get(path).await;
    assert_eq!(
        spans(&stops),
        [(
            json!(common::iso(t(0))),
            json!(common::iso(t(600))),
            json!(600)
        )]
    );
}
