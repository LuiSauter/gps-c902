//! Store additions used by the HTTP API and the reprocess command (decision L18).

mod common;

use common::{TestDb, device, position, status, t};
use serde_json::json;
use store::*;

#[tokio::test]
async fn upsert_position_updates_decoded_fields_and_keeps_identity_address_and_events() {
    let db = TestDb::new().await;
    let s = &db.store;
    let dev = device(s, "860000000000001").await;

    let first = s.upsert_position(&position(dev, t(0), 7)).await.unwrap();
    assert!(first.inserted, "a new key inserts");
    assert!(
        s.set_position_address(first.row.id, "Av. Arce")
            .await
            .unwrap()
    );
    let event = s
        .insert_event(&NewEvent {
            device_id: dev,
            time: t(0),
            event_type: EventType::Sos,
            lat: Some(-16.5),
            lon: Some(-68.15),
            details: json!({}),
            dedup_key: Some("sos:packet".into()),
        })
        .await
        .unwrap()
        .unwrap();
    s.acknowledge_event(event.id, "admin", t(5)).await.unwrap();

    // Reprocess with a fixed parser: same key, corrected decoded fields.
    let mut fixed = position(dev, t(0), 7);
    fixed.lat = -17.39;
    fixed.lon = -66.16;
    fixed.speed_kmh = 55;
    fixed.acc = Some(false);
    fixed.mileage_km = Some(99.5);
    fixed.server_time = t(500);
    let second = s.upsert_position(&fixed).await.unwrap();

    assert!(!second.inserted, "same key updates");
    assert_eq!(second.row.id, first.row.id, "row identity kept");
    assert_eq!(
        (
            second.row.lat,
            second.row.lon,
            second.row.speed_kmh,
            second.row.acc,
            second.row.mileage_km
        ),
        (-17.39, -66.16, 55, Some(false), Some(99.5))
    );
    assert_eq!(
        second.row.server_time, first.row.server_time,
        "arrival time kept"
    );
    assert_eq!(
        second.row.address.as_deref(),
        Some("Av. Arce"),
        "address kept"
    );
    let rows = s.positions(dev, t(-60), t(60)).await.unwrap();
    assert_eq!(rows.len(), 1);
    let kept = s.event(event.id).await.unwrap().unwrap();
    assert_eq!(kept.acknowledged_by.as_deref(), Some("admin"), "acks kept");
}

#[tokio::test]
async fn upsert_status_updates_decoded_fields_of_the_same_packet() {
    let db = TestDb::new().await;
    let s = &db.store;
    let dev = device(s, "860000000000001").await;

    let first = s.upsert_status(&status(dev, t(0))).await.unwrap();
    assert!(first.inserted);
    let mut fixed = status(dev, t(0));
    fixed.battery_level = 2;
    fixed.fuel_cut = true;
    fixed.external_voltage = Some(12.4);
    let second = s.upsert_status(&fixed).await.unwrap();

    assert!(!second.inserted);
    assert_eq!(second.row.id, first.row.id);
    assert_eq!(
        (
            second.row.battery_level,
            second.row.fuel_cut,
            second.row.external_voltage
        ),
        (2, true, Some(12.4))
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM device_status")
        .fetch_one(s.pool())
        .await
        .unwrap();
    assert_eq!(count, 1);

    let mut alarm = status(dev, t(0));
    alarm.alarm_code = Some(1);
    assert!(
        s.upsert_status(&alarm).await.unwrap().inserted,
        "another alarm code at the same time is another row"
    );
}

#[tokio::test]
async fn device_has_positions_reports_history() {
    let db = TestDb::new().await;
    let s = &db.store;
    let dev = device(s, "860000000000001").await;
    let other = device(s, "860000000000002").await;

    assert!(!s.device_has_positions(dev).await.unwrap());
    s.insert_position(&position(dev, t(0), 1)).await.unwrap();
    assert!(s.device_has_positions(dev).await.unwrap());
    assert!(!s.device_has_positions(other).await.unwrap());
}

#[tokio::test]
async fn extend_session_slides_the_expiry() {
    let db = TestDb::new().await;
    let s = &db.store;
    let user = s
        .create_user("admin@example.com", "$argon2id$hash", Role::Operator)
        .await
        .unwrap();
    s.create_session(user.id, "hash-a", t(0), t(60))
        .await
        .unwrap();

    assert!(s.extend_session("hash-a", t(7200)).await.unwrap());
    assert!(!s.extend_session("unknown", t(7200)).await.unwrap());

    let found = s
        .session_by_token_hash("hash-a", t(100))
        .await
        .unwrap()
        .expect("still valid after the old expiry");
    assert_eq!(found.session.expires_at, t(7200));
}
