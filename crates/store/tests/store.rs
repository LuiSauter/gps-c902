//! Integration tests against a real PostgreSQL (see `common/mod.rs`).

mod common;

use std::collections::BTreeSet;

use chrono::Duration;
use common::{TestDb, device, position, status, t};
use serde_json::{Value, json};
use store::*;

fn keys(value: &Value) -> BTreeSet<String> {
    value.as_object().expect("object").keys().cloned().collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

const POSITION_KEYS: &[&str] = &[
    "device_id",
    "device_time",
    "server_time",
    "lat",
    "lon",
    "speed_kmh",
    "course",
    "satellites",
    "valid_fix",
    "source",
    "acc",
    "mileage_km",
    "reupload",
    "upload_mode",
    "address",
];
const STATUS_KEYS: &[&str] = &[
    "device_id",
    "time",
    "acc",
    "fuel_cut",
    "charging",
    "gps_tracking",
    "armed",
    "battery_level",
    "gsm_level",
    "external_voltage",
];

// ------------------------------------------------------------------ migrations

#[tokio::test]
async fn migrations_apply_on_empty_database_and_are_idempotent() {
    let db = TestDb::empty().await;
    db.store.migrate().await.expect("first run");
    db.store.migrate().await.expect("second run is a no-op");

    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables
         WHERE table_schema = 'public' AND table_name <> '_sqlx_migrations' ORDER BY 1",
    )
    .fetch_all(db.store.pool())
    .await
    .unwrap();
    let expected = set(&[
        "audit_log",
        "cell_towers",
        "commands",
        "device_status",
        "devices",
        "events",
        "geocode_cache",
        "geofence_state",
        "geofences",
        "positions",
        "push_subscriptions",
        "quarantine",
        "raw_packets",
        "sessions",
        "settings",
        "users",
    ]);
    assert_eq!(tables.into_iter().collect::<BTreeSet<_>>(), expected);

    // No seed or example data: the only row is the settings singleton.
    for table in [
        "users",
        "devices",
        "geofences",
        "events",
        "positions",
        "commands",
    ] {
        let n: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(db.store.pool())
            .await
            .unwrap();
        assert_eq!(n, 0, "{table} is empty after migrating");
    }

    let settings = db.store.settings().await.unwrap();
    assert_eq!(
        settings,
        Settings {
            engine_cut_max_speed_kmh: 20,
            command_password: "000000".into(),
            apn: String::new(),
            server_domain: "gps.nextlogsrl.com".into(),
            server_port: 5023,
            harsh_accel_kmh_per_s: 8,
            harsh_brake_kmh_per_s: 10,
            stop_speed_kmh: 3,
            min_stop_minutes: 3,
            idle_minutes: 5,
            continuous_driving_minutes: 240,
            maintenance_interval_km: 5000,
        }
    );
}

/// The navigation event types added by migration 0003 (navigation-events L4).
const NAVIGATION_EVENT_TYPES: [&str; 5] = [
    "trip_start",
    "trip_end",
    "idle",
    "continuous_driving",
    "maintenance_due",
];

#[tokio::test]
async fn migration_0003_adds_navigation_settings_and_event_types() {
    let db = TestDb::empty().await;
    // A database migrated to 0002, with changed settings and an existing event.
    let up_to_0002 = sqlx::migrate::Migrator {
        migrations: std::borrow::Cow::Owned(MIGRATOR.iter().take(2).cloned().collect()),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    up_to_0002
        .run(db.store.pool())
        .await
        .expect("0001-0002 apply");
    sqlx::query("UPDATE settings SET engine_cut_max_speed_kmh = 33, apn = 'internet.tigo.bo'")
        .execute(db.store.pool())
        .await
        .unwrap();
    let dev: i64 = sqlx::query_scalar(
        "INSERT INTO devices (imei, name) VALUES ('860000000000001', 'Camión 01') RETURNING id",
    )
    .fetch_one(db.store.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO events (device_id, time, type, severity) VALUES ($1, now(), 'harsh_braking', 'warning')",
    )
    .bind(dev)
    .execute(db.store.pool())
    .await
    .unwrap();
    // Before 0003 the new types are refused.
    let refused = sqlx::query(
        "INSERT INTO events (device_id, time, type, severity) VALUES ($1, now(), 'trip_start', 'info')",
    )
    .bind(dev)
    .execute(db.store.pool())
    .await;
    assert!(refused.is_err());

    db.store.migrate().await.expect("0003 applies");
    db.store.migrate().await.expect("re-run is a no-op");

    // The existing row keeps its values and gets the defaults of the new columns.
    let row: (i32, String, i32, i32, i32, i32, i32, i32, i32) = sqlx::query_as(
        "SELECT engine_cut_max_speed_kmh, apn, harsh_accel_kmh_per_s, harsh_brake_kmh_per_s,
                stop_speed_kmh, min_stop_minutes, idle_minutes, continuous_driving_minutes,
                maintenance_interval_km FROM settings",
    )
    .fetch_one(db.store.pool())
    .await
    .unwrap();
    assert_eq!(
        row,
        (33, "internet.tigo.bo".into(), 8, 10, 3, 3, 5, 240, 5000)
    );
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM settings")
        .fetch_one(db.store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 1);

    // Every new type is accepted; existing types and the old event are kept.
    for kind in NAVIGATION_EVENT_TYPES
        .iter()
        .chain(&["harsh_acceleration", "sos"])
    {
        sqlx::query(
            "INSERT INTO events (device_id, time, type, severity) VALUES ($1, now(), $2, 'info')",
        )
        .bind(dev)
        .bind(kind)
        .execute(db.store.pool())
        .await
        .unwrap_or_else(|e| panic!("{kind}: {e}"));
    }
    let bad = sqlx::query(
        "INSERT INTO events (device_id, time, type, severity) VALUES ($1, now(), 'teleport', 'info')",
    )
    .bind(dev)
    .execute(db.store.pool())
    .await;
    assert!(bad.is_err(), "unknown types are still refused");
    let old: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE type = 'harsh_braking'")
        .fetch_one(db.store.pool())
        .await
        .unwrap();
    assert_eq!(old, 1);

    // The ranges of L4 are enforced by the schema too (both boundaries).
    for (column, low, high) in [
        ("harsh_accel_kmh_per_s", 1, 50),
        ("harsh_brake_kmh_per_s", 1, 50),
        ("stop_speed_kmh", 0, 20),
        ("min_stop_minutes", 1, 120),
        ("idle_minutes", 1, 240),
        ("continuous_driving_minutes", 15, 720),
        ("maintenance_interval_km", 0, 100_000),
    ] {
        for ok in [low, high] {
            sqlx::query(&format!("UPDATE settings SET {column} = $1"))
                .bind(ok)
                .execute(db.store.pool())
                .await
                .unwrap_or_else(|e| panic!("{column} = {ok}: {e}"));
        }
        for bad in [low - 1, high + 1] {
            let res = sqlx::query(&format!("UPDATE settings SET {column} = $1"))
                .bind(bad)
                .execute(db.store.pool())
                .await;
            assert!(res.is_err(), "{column} = {bad} must be refused");
        }
    }
}

/// The stored `devices.profile` of a device.
async fn stored_profile(store: &Store, id: i64) -> Value {
    sqlx::query_scalar("SELECT profile FROM devices WHERE id = $1")
        .bind(id)
        .fetch_one(store.pool())
        .await
        .unwrap()
}

/// `devices.profile` of a device created with the column default.
async fn default_profile_column(store: &Store, imei: &str) -> Value {
    let id: i64 = sqlx::query_scalar("INSERT INTO devices (imei) VALUES ($1) RETURNING id")
        .bind(imei)
        .fetch_one(store.pool())
        .await
        .unwrap();
    stored_profile(store, id).await
}

#[tokio::test]
async fn migration_0004_on_an_empty_database_has_no_jammer_default() {
    let db = TestDb::empty().await;
    db.store.migrate().await.expect("first run");
    db.store.migrate().await.expect("second run is a no-op");
    let column = default_profile_column(&db.store, "860000000000001").await;
    assert_eq!(
        column,
        serde_json::to_value(ConfigProfile::default()).unwrap(),
        "the column default equals ConfigProfile::default()"
    );
    assert!(column.get("jammer").is_none(), "{column}");
}

#[tokio::test]
async fn migration_0004_removes_jammer_and_reapplies_profiles_that_had_it_on() {
    let db = TestDb::empty().await;
    let up_to_0003 = sqlx::migrate::Migrator {
        migrations: std::borrow::Cow::Owned(MIGRATOR.iter().take(3).cloned().collect()),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    up_to_0003
        .run(db.store.pool())
        .await
        .expect("0001-0003 apply");
    let pool = db.store.pool();
    // jammer on and applied, jammer off and applied, jammer on and never applied.
    let insert = |imei: &'static str, jammer: bool, applied: bool| async move {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO devices (imei, profile, profile_updated_at, profile_applied_at)
             VALUES ($1, jsonb_set(
                 '{\"timer_acc_on_secs\": 15, \"timer_acc_off_secs\": 600,
                   \"alarms\": {\"vibration\": {\"enabled\": false, \"mode\": \"gprs_sms\"},
                              \"power_cut\": {\"enabled\": true, \"mode\": \"gprs\"},
                              \"acc_on\": {\"enabled\": true, \"mode\": \"gprs\"},
                              \"acc_off\": {\"enabled\": true, \"mode\": \"gprs\"},
                              \"sos\": {\"enabled\": true, \"mode\": \"gprs_sms_call\"}},
                   \"center_numbers\": [\"+59170000001\"], \"v3_protocol\": true,
                   \"ext_voltage_report\": false, \"iccid_report\": true,
                   \"timezone\": \"W,4,0\", \"overspeed_kmh\": 90}'::jsonb,
                 '{jammer}', to_jsonb($2::boolean)),
                     now() - interval '2 hours',
                     CASE WHEN $3 THEN now() - interval '1 hour' END)
             RETURNING id",
        )
        .bind(imei)
        .bind(jammer)
        .bind(applied)
        .fetch_one(pool)
        .await
        .unwrap()
    };
    let on_applied = insert("860000000000001", true, true).await;
    let off_applied = insert("860000000000002", false, true).await;
    let on_never = insert("860000000000003", true, false).await;
    let before: Vec<(
        i64,
        Value,
        chrono::DateTime<chrono::Utc>,
        Option<chrono::DateTime<chrono::Utc>>,
    )> = sqlx::query_as(
        "SELECT id, profile, profile_updated_at, profile_applied_at FROM devices ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        default_profile_column(&db.store, "860000000000009").await["jammer"],
        false,
        "the 0001 default still has jammer"
    );

    db.store.migrate().await.expect("0004 applies");
    db.store.migrate().await.expect("re-run is a no-op");

    for (id, profile, updated, applied) in &before {
        let mut expected = profile.clone();
        expected.as_object_mut().unwrap().remove("jammer");
        assert_eq!(
            stored_profile(&db.store, *id).await,
            expected,
            "device {id}"
        );
        let d = db.store.device(*id).await.unwrap().unwrap();
        assert_eq!(
            d.profile_applied_at, *applied,
            "device {id} keeps its apply time"
        );
        if *id == on_applied {
            assert!(
                d.profile_pending(),
                "jammer was on: the profile is sent again"
            );
            assert!(d.profile_updated_at > applied.unwrap());
        } else {
            assert_eq!(d.profile_updated_at, *updated, "device {id}");
        }
    }
    assert!(
        !db.store
            .device(off_applied)
            .await
            .unwrap()
            .unwrap()
            .profile_pending()
    );
    assert!(
        db.store
            .device(on_never)
            .await
            .unwrap()
            .unwrap()
            .profile_pending()
    );
    let with_key: i64 = sqlx::query_scalar("SELECT count(*) FROM devices WHERE profile ? 'jammer'")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(with_key, 0);
    let column = default_profile_column(&db.store, "860000000000010").await;
    assert_eq!(
        column,
        serde_json::to_value(ConfigProfile::default()).unwrap()
    );
}

#[tokio::test]
async fn navigation_event_types_round_trip_through_the_store() {
    let db = TestDb::new().await;
    let s = &db.store;
    let dev = device(s, "860000000000001").await;
    for (i, name) in NAVIGATION_EVENT_TYPES.iter().enumerate() {
        let kind: EventType = name.parse().unwrap();
        let stored = s
            .insert_event(&NewEvent {
                device_id: dev,
                time: t(i as i64),
                event_type: kind,
                lat: None,
                lon: None,
                details: json!({}),
                dedup_key: Some(format!("{dev}:{name}:0")),
            })
            .await
            .unwrap()
            .expect("new");
        assert_eq!(stored.event_type, kind);
        let expected = match *name {
            "trip_start" | "trip_end" => Severity::Info,
            _ => Severity::Warning,
        };
        assert_eq!(stored.severity, expected, "{name}");
        let listed = s
            .list_events(&EventFilter {
                from: t(-1),
                to: t(10),
                device_id: Some(dev),
                event_type: Some(kind),
                unacknowledged_only: false,
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(listed.len(), 1, "{name}");
    }
}

#[tokio::test]
async fn migration_0002_renames_username_to_email_and_keeps_the_rows() {
    let db = TestDb::empty().await;
    // A database migrated to 0001 only, with a user and a session.
    let first = sqlx::migrate::Migrator {
        migrations: std::borrow::Cow::Owned(MIGRATOR.iter().take(1).cloned().collect()),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    assert_eq!(first.iter().next().unwrap().version, 1);
    first.run(db.store.pool()).await.expect("0001 applies");
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, password_hash, role)
         VALUES ('Ana@Example.com', '$argon2id$old', 'operator') RETURNING id",
    )
    .fetch_one(db.store.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, expires_at) VALUES ('tok', $1, now() + interval '1 day')",
    )
    .bind(id)
    .execute(db.store.pool())
    .await
    .unwrap();

    db.store.migrate().await.expect("0002 applies");

    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT column_name::text FROM information_schema.columns
         WHERE table_name = 'users' ORDER BY ordinal_position",
    )
    .fetch_all(db.store.pool())
    .await
    .unwrap();
    assert_eq!(
        columns,
        ["id", "email", "password_hash", "role", "created_at"]
    );
    // The row, its hash and its session are kept; the lookup ignores case.
    let creds = db
        .store
        .user_credentials("ana@example.com")
        .await
        .unwrap()
        .expect("user kept");
    assert_eq!(
        (
            creds.user.id,
            creds.user.email.as_str(),
            creds.password_hash.as_str()
        ),
        (id, "Ana@Example.com", "$argon2id$old")
    );
    assert!(
        db.store
            .session_by_token_hash("tok", chrono::Utc::now())
            .await
            .unwrap()
            .is_some()
    );
    // Unique without regard to case, and only e-mail shaped values from now on.
    let dup = db
        .store
        .create_user("ANA@example.COM", "h", Role::Viewer)
        .await
        .unwrap_err();
    assert!(
        matches!(dup, StoreError::Conflict { ref constraint } if constraint == "users_email_key"),
        "{dup:?}"
    );
    let bad = db
        .store
        .create_user("ana", "h", Role::Viewer)
        .await
        .unwrap_err();
    assert!(matches!(bad, StoreError::Invalid(_)), "{bad:?}");
    assert_eq!(db.store.count_users().await.unwrap(), 1);
}

// ------------------------------------------------------------------ positions

#[tokio::test]
async fn replaying_the_same_position_creates_one_row() {
    let db = TestDb::new().await;
    let s = &db.store;
    let dev = device(s, "860000000000001").await;
    let p = position(dev, t(0), 7);

    let first = s.insert_position(&p).await.unwrap();
    let second = s.insert_position(&p).await.unwrap();

    assert!(first.is_some(), "first insert is new");
    assert!(second.is_none(), "replay is not new");
    let rows = s.positions(dev, t(-60), t(60)).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].serial, 7);
    // Same time, different serial = a different packet.
    assert!(
        s.insert_position(&position(dev, t(0), 8))
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn positions_come_back_in_device_time_order_with_reuploads_flagged() {
    let db = TestDb::new().await;
    let s = &db.store;
    let dev = device(s, "860000000000001").await;

    // Live point first, buffered points re-uploaded later (F04).
    s.insert_position(&position(dev, t(300), 3)).await.unwrap();
    let mut late = position(dev, t(100), 1);
    late.reupload = true;
    s.insert_position(&late).await.unwrap();
    let mut late2 = position(dev, t(200), 2);
    late2.reupload = true;
    s.insert_position(&late2).await.unwrap();
    s.insert_position(&position(dev, t(900), 4)).await.unwrap(); // outside the range

    let rows = s.positions(dev, t(100), t(900)).await.unwrap();
    let times: Vec<_> = rows.iter().map(|p| p.device_time).collect();
    assert_eq!(
        times,
        vec![t(100), t(200), t(300)],
        "from inclusive, to exclusive, device-time order"
    );
    assert_eq!(
        rows.iter().map(|p| p.reupload).collect::<Vec<_>>(),
        vec![true, true, false]
    );
    assert_eq!(rows[0].source, PositionSource::Gps);
    assert_eq!(rows[0].lat, -16.5);
}

#[tokio::test]
async fn latest_position_and_status_per_device() {
    let db = TestDb::new().await;
    let s = &db.store;
    let a = device(s, "860000000000001").await;
    let b = device(s, "860000000000002").await;
    let c = device(s, "860000000000003").await; // no data

    s.insert_position(&position(a, t(10), 1)).await.unwrap();
    s.insert_position(&position(a, t(30), 3)).await.unwrap();
    s.insert_position(&position(a, t(20), 2)).await.unwrap(); // re-upload arrives last
    s.insert_position(&position(b, t(5), 1)).await.unwrap();

    assert_eq!(
        s.latest_position(a).await.unwrap().unwrap().device_time,
        t(30)
    );
    assert!(s.latest_position(c).await.unwrap().is_none());
    let latest = s.latest_positions().await.unwrap();
    let mut pairs: Vec<_> = latest
        .iter()
        .map(|p| (p.device_id, p.device_time))
        .collect();
    pairs.sort();
    assert_eq!(pairs, vec![(a, t(30)), (b, t(5))]);

    // Status: newest by time; replay of the same status is not new.
    assert!(s.insert_status(&status(a, t(100))).await.unwrap().is_some());
    assert!(s.insert_status(&status(a, t(100))).await.unwrap().is_none());
    let mut older = status(a, t(50));
    older.battery_level = 1;
    s.insert_status(&older).await.unwrap();
    let st = s.latest_status(a).await.unwrap().unwrap();
    assert_eq!(
        (st.time, st.battery_level, st.external_voltage),
        (t(100), 5, None)
    );

    // 0x94 external voltage report fills the latest status.
    assert!(s.record_external_voltage(a, 12.6, t(120)).await.unwrap());
    assert_eq!(
        s.latest_status(a).await.unwrap().unwrap().external_voltage,
        Some(12.6)
    );
    assert_eq!(s.latest_statuses().await.unwrap().len(), 1);

    // The device list carries both.
    let devices = s.list_devices().await.unwrap();
    let da = devices.iter().find(|d| d.id == a).unwrap();
    assert_eq!(da.last_position.as_ref().unwrap().device_time, t(30));
    assert_eq!(da.status.as_ref().unwrap().external_voltage, Some(12.6));
    let dc = devices.iter().find(|d| d.id == c).unwrap();
    assert!(dc.last_position.is_none() && dc.status.is_none());
    assert_eq!(
        s.device(a)
            .await
            .unwrap()
            .unwrap()
            .last_position
            .unwrap()
            .serial,
        3
    );
}

// ------------------------------------------------------------------ events

#[tokio::test]
async fn events_with_the_same_dedup_key_collapse() {
    let db = TestDb::new().await;
    let s = &db.store;
    let a = device(s, "860000000000001").await;
    let b = device(s, "860000000000002").await;
    let key = dedup_window_key(EventType::Sos, t(10), 300);
    assert_eq!(
        key,
        dedup_window_key(EventType::Sos, t(250), 300),
        "same 5-minute window"
    );
    let sos = |dev, secs| NewEvent {
        device_id: dev,
        time: t(secs),
        event_type: EventType::Sos,
        lat: Some(-16.5),
        lon: Some(-68.15),
        details: json!({}),
        dedup_key: Some(dedup_window_key(EventType::Sos, t(secs), 300)),
    };

    let first = s.insert_event(&sos(a, 10)).await.unwrap().expect("new");
    assert_eq!(first.severity, Severity::Critical);
    assert!(
        s.insert_event(&sos(a, 250)).await.unwrap().is_none(),
        "duplicate collapses"
    );
    assert!(
        s.insert_event(&sos(b, 10)).await.unwrap().is_some(),
        "other device is separate"
    );
    assert!(
        s.insert_event(&sos(a, 400)).await.unwrap().is_some(),
        "next window is new"
    );
    let no_key = NewEvent {
        dedup_key: None,
        event_type: EventType::AccOn,
        ..sos(a, 20)
    };
    assert!(s.insert_event(&no_key).await.unwrap().is_some());
    assert!(
        s.insert_event(&no_key).await.unwrap().is_some(),
        "no key never collapses"
    );

    let all = EventFilter {
        from: t(0),
        to: t(1000),
        device_id: None,
        event_type: None,
        unacknowledged_only: false,
        limit: 500,
    };
    let events = s.list_events(&all).await.unwrap();
    assert_eq!(events.len(), 5);
    assert!(
        events.windows(2).all(|w| w[0].time >= w[1].time),
        "newest first"
    );

    let acked = s
        .acknowledge_event(first.id, "admin", t(500))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (acked.acknowledged_at, acked.acknowledged_by.as_deref()),
        (Some(t(500)), Some("admin"))
    );
    let again = s
        .acknowledge_event(first.id, "other", t(600))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        again.acknowledged_by.as_deref(),
        Some("admin"),
        "first ack wins"
    );
    assert!(
        s.acknowledge_event(999_999, "admin", t(600))
            .await
            .unwrap()
            .is_none()
    );

    let filtered = |f: EventFilter| async move { s.list_events(&f).await.unwrap().len() };
    assert_eq!(
        filtered(EventFilter {
            unacknowledged_only: true,
            ..all.clone()
        })
        .await,
        4
    );
    assert_eq!(
        filtered(EventFilter {
            device_id: Some(b),
            ..all.clone()
        })
        .await,
        1
    );
    assert_eq!(
        filtered(EventFilter {
            event_type: Some(EventType::AccOn),
            ..all.clone()
        })
        .await,
        2
    );
    assert_eq!(
        filtered(EventFilter {
            from: t(100),
            ..all.clone()
        })
        .await,
        1
    );
    assert_eq!(
        filtered(EventFilter {
            limit: 2,
            ..all.clone()
        })
        .await,
        2
    );
}

// ------------------------------------------------------------------ commands

fn command(device_id: i64, kind: &str, requested_secs: i64, expires_secs: i64) -> NewCommand {
    NewCommand {
        device_id,
        kind: kind.to_owned(),
        params: json!({}),
        text: "DYD,000000#".to_owned(),
        requested_by: "admin".to_owned(),
        requested_at: t(requested_secs),
        expires_at: t(expires_secs),
    }
}

#[tokio::test]
async fn command_lifecycle_pending_sent_acknowledged_by_server_flag() {
    let db = TestDb::new().await;
    let s = &db.store;
    let dev = device(s, "860000000000001").await;
    let other = device(s, "860000000000002").await;

    let second = s
        .create_command(&command(dev, "status_query", 20, 86_400))
        .await
        .unwrap();
    let first = s
        .create_command(&command(dev, "engine_cut", 10, 86_400))
        .await
        .unwrap();
    assert_eq!(first.status, CommandStatus::Pending);

    let next = s.next_pending_command(dev, t(30)).await.unwrap().unwrap();
    assert_eq!(next.id, first.id, "oldest pending first");

    let flag = s.next_server_flag().await.unwrap();
    assert_ne!(flag, s.next_server_flag().await.unwrap(), "flags advance");
    let sent = s
        .mark_command_sent(first.id, flag, t(31))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (sent.status, sent.sent_at),
        (CommandStatus::Sent, Some(t(31)))
    );
    assert!(
        s.mark_command_sent(first.id, flag, t(32))
            .await
            .unwrap()
            .is_none(),
        "only pending can be sent"
    );
    assert_eq!(
        s.next_pending_command(dev, t(32))
            .await
            .unwrap()
            .unwrap()
            .id,
        second.id
    );

    // A flag already in flight cannot be reused.
    let err = s
        .mark_command_sent(second.id, flag, t(33))
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict { .. }), "{err:?}");

    // A reply on another device does not match.
    assert!(
        s.complete_command_by_flag(other, flag, CommandOutcome::Acknowledged, Some("x"), t(34))
            .await
            .unwrap()
            .is_none()
    );
    let done = s
        .complete_command_by_flag(
            dev,
            flag,
            CommandOutcome::Acknowledged,
            Some("DYD=Success!"),
            t(35),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.status, CommandStatus::Acknowledged);
    assert_eq!(
        (done.replied_at, done.reply.as_deref()),
        (Some(t(35)), Some("DYD=Success!"))
    );
    assert!(
        s.complete_command_by_flag(dev, flag, CommandOutcome::Failed, None, t(36))
            .await
            .unwrap()
            .is_none(),
        "already completed"
    );
    // The flag is free again once the command left `sent`.
    assert!(
        s.mark_command_sent(second.id, flag, t(37))
            .await
            .unwrap()
            .is_some()
    );
    let failed = s.fail_command(second.id, "timeout").await.unwrap().unwrap();
    assert_eq!(
        (failed.status, failed.error.as_deref()),
        (CommandStatus::Failed, Some("timeout"))
    );

    assert_eq!(
        s.command(first.id).await.unwrap().unwrap().status,
        CommandStatus::Acknowledged
    );
    let listed = s.list_device_commands(dev, 100).await.unwrap();
    assert_eq!(
        listed.iter().map(|c| c.id).collect::<Vec<_>>(),
        vec![second.id, first.id],
        "newest first"
    );
}

#[tokio::test]
async fn pending_commands_expire_and_are_never_delivered_after_expiry() {
    let db = TestDb::new().await;
    let s = &db.store;
    let dev = device(s, "860000000000001").await;
    let old = s
        .create_command(&command(dev, "reset", 0, 100))
        .await
        .unwrap();
    let fresh = s
        .create_command(&command(dev, "reset", 50, 86_400))
        .await
        .unwrap();

    assert_eq!(
        s.next_pending_command(dev, t(200))
            .await
            .unwrap()
            .unwrap()
            .id,
        fresh.id,
        "expired one skipped"
    );
    let expired = s.expire_commands(t(200)).await.unwrap();
    assert_eq!(
        expired.iter().map(|c| (c.id, c.status)).collect::<Vec<_>>(),
        vec![(old.id, CommandStatus::Expired)]
    );
    assert!(s.expire_commands(t(200)).await.unwrap().is_empty());
    assert_eq!(
        s.command(fresh.id).await.unwrap().unwrap().status,
        CommandStatus::Pending
    );
}

// ------------------------------------------------------------------ users and sessions

#[tokio::test]
async fn session_lookup_and_expiry() {
    let db = TestDb::new().await;
    let s = &db.store;
    let user = s
        .create_user("admin@example.com", "$argon2id$hash", Role::Operator)
        .await
        .unwrap();
    s.create_session(user.id, "hash-a", t(0), t(3600))
        .await
        .unwrap();
    s.create_session(user.id, "hash-b", t(0), t(60))
        .await
        .unwrap();

    let found = s
        .session_by_token_hash("hash-a", t(100))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.user, user);
    assert_eq!(
        (found.session.expires_at, found.session.last_seen_at),
        (t(3600), t(100))
    );
    assert!(
        s.session_by_token_hash("hash-b", t(100))
            .await
            .unwrap()
            .is_none(),
        "expired"
    );
    assert!(
        s.session_by_token_hash("unknown", t(100))
            .await
            .unwrap()
            .is_none()
    );

    assert_eq!(s.delete_expired_sessions(t(100)).await.unwrap(), 1);
    assert!(s.delete_session("hash-a").await.unwrap());
    assert!(
        s.session_by_token_hash("hash-a", t(101))
            .await
            .unwrap()
            .is_none()
    );

    let creds = s
        .user_credentials("Admin@Example.com")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (creds.user.id, creds.password_hash.as_str()),
        (user.id, "$argon2id$hash")
    );
}

#[tokio::test]
async fn roles_are_limited_to_viewer_and_operator() {
    let db = TestDb::new().await;
    let s = &db.store;
    let viewer = s
        .create_user("ana@example.com", "h", Role::Viewer)
        .await
        .unwrap();
    assert_eq!(viewer.role, Role::Viewer);
    assert!("admin".parse::<Role>().is_err());

    let raw = sqlx::query(
        "INSERT INTO users (email, password_hash, role) VALUES ('x@example.com', 'h', 'admin')",
    )
    .execute(s.pool())
    .await
    .unwrap_err();
    assert!(matches!(StoreError::from(raw), StoreError::Invalid(_)));
    assert_eq!(s.count_users().await.unwrap(), 1);

    let dup = s
        .create_user("Ana@Example.com", "h", Role::Operator)
        .await
        .unwrap_err();
    assert!(
        matches!(dup, StoreError::Conflict { ref constraint } if constraint == "users_email_key"),
        "{dup:?}"
    );
    assert_eq!(
        s.user_by_email("ANA@example.com").await.unwrap(),
        Some(viewer.clone())
    );
    assert_eq!(s.user_by_email("nadie@example.com").await.unwrap(), None);
    let updated = s
        .update_user(viewer.id, None, Some(Role::Operator))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.role, Role::Operator);
    assert_eq!(serde_json::to_value(&updated).unwrap()["role"], "operator");
}

// ------------------------------------------------------------------ devices

#[tokio::test]
async fn device_json_matches_the_api_contract() {
    let db = TestDb::new().await;
    let s = &db.store;
    let id = device(s, "860000000000001").await;
    let d = s.device(id).await.unwrap().unwrap();
    assert_eq!(
        d.profile,
        ConfigProfile::default(),
        "column default equals ConfigProfile::default()"
    );
    assert!(d.profile_pending());

    let v = serde_json::to_value(&d).unwrap();
    assert_eq!(
        keys(&v),
        set(&[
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
        ])
    );
    assert_eq!(v["last_position"], Value::Null);
    assert_eq!(
        keys(&v["profile"]),
        set(&[
            "timer_acc_on_secs",
            "timer_acc_off_secs",
            "alarms",
            "center_numbers",
            "v3_protocol",
            "ext_voltage_report",
            "iccid_report",
            "timezone",
            "overspeed_kmh",
        ])
    );
    assert_eq!(
        v["profile"]["alarms"]["sos"],
        json!({"enabled": true, "mode": "gprs"})
    );

    s.insert_position(&position(id, t(0), 1)).await.unwrap();
    s.insert_status(&status(id, t(0))).await.unwrap();
    let v = serde_json::to_value(s.device(id).await.unwrap().unwrap()).unwrap();
    assert_eq!(keys(&v["last_position"]), set(POSITION_KEYS));
    assert_eq!(keys(&v["status"]), set(STATUS_KEYS));
    assert_eq!(v["last_position"]["source"], "gps");
    assert_eq!(v["last_position"]["device_time"], "2026-12-11T15:00:00Z");
}

#[tokio::test]
async fn other_models_match_the_api_contract() {
    let db = TestDb::new().await;
    let s = &db.store;
    let dev = device(s, "860000000000001").await;
    let user = s
        .create_user("admin@example.com", "secret-hash", Role::Operator)
        .await
        .unwrap();
    let uv = serde_json::to_value(&user).unwrap();
    assert_eq!(keys(&uv), set(&["id", "email", "role", "created_at"]));

    let ev = s
        .insert_event(&NewEvent {
            device_id: dev,
            time: t(0),
            event_type: EventType::Overspeed,
            lat: None,
            lon: None,
            details: json!({"speed_kmh": 95, "limit_kmh": 80}),
            dedup_key: None,
        })
        .await
        .unwrap()
        .unwrap();
    let evv = serde_json::to_value(&ev).unwrap();
    assert_eq!(
        keys(&evv),
        set(&[
            "id",
            "device_id",
            "time",
            "type",
            "severity",
            "lat",
            "lon",
            "details",
            "acknowledged_at",
            "acknowledged_by"
        ])
    );
    assert_eq!(
        (evv["type"].as_str(), evv["severity"].as_str()),
        (Some("overspeed"), Some("warning"))
    );

    let cmd = s
        .create_command(&command(dev, "engine_cut", 0, 100))
        .await
        .unwrap();
    assert_eq!(
        keys(&serde_json::to_value(&cmd).unwrap()),
        set(&[
            "id",
            "device_id",
            "type",
            "params",
            "text",
            "status",
            "requested_by",
            "requested_at",
            "sent_at",
            "replied_at",
            "reply",
            "error",
        ])
    );

    let gf = s
        .create_geofence(&GeofenceInput {
            name: "Depósito".into(),
            kind: GeofenceKind::Circle,
            coordinates: vec![],
            center: Some(LatLon {
                lat: -16.5,
                lon: -68.15,
            }),
            radius_m: Some(200.0),
            color: "#3b82f6".into(),
            device_ids: vec![dev],
        })
        .await
        .unwrap();
    let gv = serde_json::to_value(&gf).unwrap();
    assert_eq!(
        keys(&gv),
        set(&[
            "id",
            "name",
            "kind",
            "coordinates",
            "center",
            "radius_m",
            "color",
            "device_ids"
        ])
    );
    assert_eq!(gv["center"], json!({"lat": -16.5, "lon": -68.15}));

    assert_eq!(
        keys(&serde_json::to_value(s.settings().await.unwrap()).unwrap()),
        set(&[
            "engine_cut_max_speed_kmh",
            "command_password",
            "apn",
            "server_domain",
            "server_port",
            "harsh_accel_kmh_per_s",
            "harsh_brake_kmh_per_s",
            "stop_speed_kmh",
            "min_stop_minutes",
            "idle_minutes",
            "continuous_driving_minutes",
            "maintenance_interval_km"
        ])
    );
}

#[tokio::test]
async fn device_crud_state_and_quarantine() {
    let db = TestDb::new().await;
    let s = &db.store;

    let bad = s
        .create_device(&NewDevice {
            imei: "12345".into(),
            ..NewDevice::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(bad, StoreError::Invalid(_)), "{bad:?}");

    let q1 = s
        .quarantine_packet("860000000000009", Some("1.2.3.4:5000"), t(0))
        .await
        .unwrap();
    let q2 = s
        .quarantine_packet("860000000000009", Some("1.2.3.4:5001"), t(10))
        .await
        .unwrap();
    assert_eq!((q1.packet_count, q2.packet_count), (1, 2));
    assert_eq!((q2.first_seen, q2.last_seen), (t(0), t(10)));
    assert_eq!(s.list_quarantine().await.unwrap().len(), 1);

    // Registering a quarantined IMEI releases it.
    let id = device(s, "860000000000009").await;
    assert!(s.list_quarantine().await.unwrap().is_empty());
    let dup = s
        .create_device(&NewDevice {
            imei: "860000000000009".into(),
            ..NewDevice::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(dup, StoreError::Conflict { .. }));

    assert!(s.record_device_login(id, t(100)).await.unwrap());
    assert!(
        s.set_device_sim_info(id, Some("8959100000000000000"), Some("736020000000000"))
            .await
            .unwrap()
    );
    assert!(s.touch_device(id, t(200)).await.unwrap());
    let d = s.device_by_imei("860000000000009").await.unwrap().unwrap();
    assert!(d.online);
    assert_eq!(
        (d.last_login_at, d.last_seen_at),
        (Some(t(100)), Some(t(200)))
    );
    assert_eq!(d.iccid.as_deref(), Some("8959100000000000000"));

    assert!(
        s.mark_profile_applied(id, chrono::Utc::now())
            .await
            .unwrap()
    );
    assert!(!s.device(id).await.unwrap().unwrap().profile_pending());
    let unchanged = DevicePatch {
        profile: Some(ConfigProfile::default()),
        ..DevicePatch::default()
    };
    assert!(
        !s.update_device(id, &unchanged)
            .await
            .unwrap()
            .unwrap()
            .profile_pending(),
        "same profile is not a change"
    );
    let profile = ConfigProfile {
        overspeed_kmh: Some(90),
        ..ConfigProfile::default()
    };
    let patched = s
        .update_device(
            id,
            &DevicePatch {
                name: Some("Camión 09".into()),
                profile: Some(profile.clone()),
                ..DevicePatch::default()
            },
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (patched.name.as_str(), &patched.profile),
        ("Camión 09", &profile)
    );
    assert_eq!(patched.plate, "", "untouched field kept");
    assert!(
        patched.profile_pending(),
        "changed profile must be applied again"
    );
    assert!(
        s.update_device(999_999, &DevicePatch::default())
            .await
            .unwrap()
            .is_none()
    );

    assert_eq!(s.mark_all_devices_offline().await.unwrap(), 1);
    assert!(!s.device(id).await.unwrap().unwrap().online);

    let gf = s
        .create_geofence(&GeofenceInput {
            name: "Zona".into(),
            kind: GeofenceKind::Polygon,
            coordinates: vec![[-68.0, -16.0], [-68.1, -16.0], [-68.1, -16.1]],
            center: None,
            radius_m: None,
            color: "#000000".into(),
            device_ids: vec![id],
        })
        .await
        .unwrap();
    s.insert_position(&position(id, t(0), 1)).await.unwrap();
    assert!(s.delete_device(id).await.unwrap());
    assert!(s.device(id).await.unwrap().is_none());
    assert!(
        s.geofence(gf.id)
            .await
            .unwrap()
            .unwrap()
            .device_ids
            .is_empty(),
        "deleted id removed from geofences"
    );
}

// ------------------------------------------------------------------ geofences, settings, push, geocode, audit

#[tokio::test]
async fn geofence_crud_and_state_transitions() {
    let db = TestDb::new().await;
    let s = &db.store;
    let dev = device(s, "860000000000001").await;
    let mut input = GeofenceInput {
        name: "Depósito".into(),
        kind: GeofenceKind::Polygon,
        coordinates: vec![[-68.15, -16.5], [-68.14, -16.5], [-68.14, -16.49]],
        center: None,
        radius_m: None,
        color: "#3b82f6".into(),
        device_ids: vec![],
    };
    let g = s.create_geofence(&input).await.unwrap();
    assert_eq!(s.list_geofences().await.unwrap(), vec![g.clone()]);

    input.coordinates.truncate(2);
    assert!(
        matches!(
            s.update_geofence(g.id, &input).await.unwrap_err(),
            StoreError::Invalid(_)
        ),
        "polygon needs 3 points"
    );
    input.name = "Base".into();
    input.kind = GeofenceKind::Circle;
    input.coordinates.clear();
    input.center = Some(LatLon {
        lat: -16.5,
        lon: -68.15,
    });
    input.radius_m = Some(150.0);
    let updated = s.update_geofence(g.id, &input).await.unwrap().unwrap();
    assert_eq!(
        (updated.name.as_str(), updated.kind, updated.radius_m),
        ("Base", GeofenceKind::Circle, Some(150.0))
    );

    assert_eq!(
        s.set_geofence_state(dev, g.id, true, t(0)).await.unwrap(),
        None,
        "first observation"
    );
    assert_eq!(
        s.set_geofence_state(dev, g.id, true, t(10)).await.unwrap(),
        Some(true)
    );
    assert_eq!(
        s.geofence_states(dev).await.unwrap()[0].since,
        t(0),
        "since kept while unchanged"
    );
    assert_eq!(
        s.set_geofence_state(dev, g.id, false, t(20)).await.unwrap(),
        Some(true)
    );
    let st = s.geofence_states(dev).await.unwrap();
    assert_eq!((st[0].inside, st[0].since), (false, t(20)));

    assert!(s.delete_geofence(g.id).await.unwrap());
    assert!(
        s.geofence_states(dev).await.unwrap().is_empty(),
        "state cascades"
    );
}

#[tokio::test]
async fn settings_push_geocode_and_audit() {
    let db = TestDb::new().await;
    let s = &db.store;
    let patched = s
        .update_settings(&SettingsPatch {
            apn: Some("internet.tigo.bo".into()),
            server_port: Some(5024),
            ..SettingsPatch::default()
        })
        .await
        .unwrap();
    assert_eq!(
        (
            patched.apn.as_str(),
            patched.server_port,
            patched.engine_cut_max_speed_kmh
        ),
        ("internet.tigo.bo", 5024, 20)
    );
    let bad = s
        .update_settings(&SettingsPatch {
            server_port: Some(70_000),
            ..SettingsPatch::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(bad, StoreError::Invalid(_)));
    assert_eq!(
        s.settings().await.unwrap().server_port,
        5024,
        "rejected patch changes nothing"
    );
    let patched = s
        .update_settings(&SettingsPatch {
            harsh_accel_kmh_per_s: Some(12),
            harsh_brake_kmh_per_s: Some(14),
            stop_speed_kmh: Some(5),
            min_stop_minutes: Some(10),
            idle_minutes: Some(7),
            continuous_driving_minutes: Some(120),
            maintenance_interval_km: Some(0),
            ..SettingsPatch::default()
        })
        .await
        .unwrap();
    assert_eq!(
        (
            patched.harsh_accel_kmh_per_s,
            patched.harsh_brake_kmh_per_s,
            patched.stop_speed_kmh,
            patched.min_stop_minutes,
            patched.idle_minutes,
            patched.continuous_driving_minutes,
            patched.maintenance_interval_km,
            patched.server_port,
        ),
        (12, 14, 5, 10, 7, 120, 0, 5024)
    );
    let bad = s
        .update_settings(&SettingsPatch {
            idle_minutes: Some(2),
            continuous_driving_minutes: Some(721),
            ..SettingsPatch::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(bad, StoreError::Invalid(_)), "{bad:?}");
    assert_eq!(
        s.settings().await.unwrap(),
        patched,
        "rejected patch changes nothing"
    );

    let u = s
        .create_user("ana@example.com", "h", Role::Viewer)
        .await
        .unwrap();
    s.upsert_push_subscription(u.id, "https://push/1", "p1", "a1")
        .await
        .unwrap();
    let again = s
        .upsert_push_subscription(u.id, "https://push/1", "p2", "a2")
        .await
        .unwrap();
    assert_eq!(again.p256dh, "p2");
    assert_eq!(s.list_push_subscriptions().await.unwrap().len(), 1);
    assert_eq!(s.user_push_subscriptions(u.id).await.unwrap().len(), 1);
    assert!(s.delete_push_subscription("https://push/1").await.unwrap());

    assert_eq!(s.geocode_lookup(-16.500_01, -68.15).await.unwrap(), None);
    s.geocode_store(-16.500_01, -68.15, "Av. 16 de Julio, La Paz")
        .await
        .unwrap();
    assert_eq!(
        s.geocode_lookup(-16.499_98, -68.150_02)
            .await
            .unwrap()
            .as_deref(),
        Some("Av. 16 de Julio, La Paz")
    );
    assert_eq!(s.geocode_lookup(-16.51, -68.15).await.unwrap(), None);

    s.insert_audit(&NewAudit {
        time: t(0),
        username: Some("admin@example.com".into()),
        action: "engine_cut".into(),
        target: Some("device:1".into()),
        details: json!({"speed_kmh": 0}),
    })
    .await
    .unwrap();
    let log = s.list_audit(t(-10), t(10), 100).await.unwrap();
    assert_eq!((log.len(), log[0].action.as_str()), (1, "engine_cut"));
}

// ------------------------------------------------------------------ cells

const CELLS_CSV: &str =
    "radio,mcc,net,area,cell,unit,lon,lat,range,samples,changeable,created,updated,averageSignal
LTE,736,2,1001,123456,0,-68.1500,-16.5000,1000,12,1,1459813394,1459813394,0
GSM,736,1,2001,7777,0,-63.1800,-17.7800,500,3,1,1459813394,1600000000,-80
GSM,724,5,3001,8888,0,-46.6300,-23.5500,800,9,1,1459813394,1459813394,0
GSM,736,1,broken,1,0,x,y,0,0,1,0,0,0
";

#[tokio::test]
async fn cell_towers_import_filtered_by_mcc_and_lookup() {
    let db = TestDb::new().await;
    let s = &db.store;
    let stats = s
        .import_cell_towers(CELLS_CSV.as_bytes(), Some(736))
        .await
        .unwrap();
    assert_eq!(
        stats,
        CellImportStats {
            rows: 4,
            imported: 2,
            filtered: 1,
            invalid: 1
        }
    );

    let cell = s.cell_tower(736, 2, 1001, 123_456).await.unwrap().unwrap();
    assert_eq!(
        (cell.lat, cell.lon, cell.range_m, cell.radio.as_str()),
        (-16.5, -68.15, 1000, "LTE")
    );
    assert!(
        s.cell_tower(724, 5, 3001, 8888).await.unwrap().is_none(),
        "other MCC filtered"
    );
    assert!(s.cell_tower(736, 2, 1001, 1).await.unwrap().is_none());

    // Re-import updates instead of failing.
    let csv2 = CELLS_CSV.replace("-16.5000,1000", "-16.6000,900");
    let again = s
        .import_cell_towers(csv2.as_bytes(), Some(736))
        .await
        .unwrap();
    assert_eq!(again.imported, 2);
    assert_eq!(
        s.cell_tower(736, 2, 1001, 123_456)
            .await
            .unwrap()
            .unwrap()
            .lat,
        -16.6
    );
}

// ------------------------------------------------------------------ raw packets

fn raw(imei: &str, at: chrono::DateTime<chrono::Utc>, byte: u8) -> NewRawPacket {
    NewRawPacket {
        imei: Some(imei.to_owned()),
        received_at: at,
        remote_addr: Some("10.0.0.1:4000".into()),
        direction: Direction::In,
        bytes: vec![0x78, 0x78, byte],
        decoded: false,
        error: None,
    }
}

#[tokio::test]
async fn raw_packet_retention_deletes_only_old_rows() {
    let db = TestDb::new().await;
    let s = &db.store;
    let now = t(0);
    for (days, byte) in [(200, 1u8), (181, 2), (179, 3), (0, 4)] {
        s.insert_raw_packet(&raw("860000000000001", now - Duration::days(days), byte))
            .await
            .unwrap();
    }
    assert_eq!(s.delete_raw_packets_older_than(180, now).await.unwrap(), 2);
    assert_eq!(s.delete_raw_packets_older_than(180, now).await.unwrap(), 0);
    let left = s
        .raw_packets_page(
            now - Duration::days(365),
            now + Duration::days(1),
            None,
            100,
        )
        .await
        .unwrap();
    assert_eq!(
        left.iter().map(|p| p.bytes[2]).collect::<Vec<_>>(),
        vec![3, 4]
    );
}

#[tokio::test]
async fn raw_packets_are_paged_by_time_for_reprocessing() {
    let db = TestDb::new().await;
    let s = &db.store;
    // Inserted out of time order; two share a timestamp.
    for (secs, byte) in [(30, 3u8), (10, 1), (20, 2), (20, 22), (99, 9)] {
        s.insert_raw_packet(&raw("860000000000001", t(secs), byte))
            .await
            .unwrap();
    }
    let id = s
        .insert_raw_packet(&raw("860000000000001", t(40), 4))
        .await
        .unwrap();
    assert!(
        s.set_raw_packet_result(id, false, Some("crc mismatch"))
            .await
            .unwrap()
    );

    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = s.raw_packets_page(t(0), t(99), cursor, 2).await.unwrap();
        let Some(last) = page.last() else { break };
        cursor = Some(last.cursor());
        seen.extend(page.iter().map(|p| p.bytes[2]));
    }
    assert_eq!(seen, vec![1, 2, 22, 3, 4]);
    let failed = s.raw_packets_page(t(40), t(41), None, 10).await.unwrap();
    assert_eq!(
        (failed[0].decoded, failed[0].error.as_deref()),
        (false, Some("crc mismatch"))
    );
}
