//! Test harness: one fresh, uniquely named PostgreSQL database per test.
//!
//! The server comes from `FLEET_TEST_DATABASE_URL` (default
//! `postgres://localhost:5432/postgres`, current OS user). The database is
//! dropped when the [`TestDb`] is dropped, including when the test panics.

#![allow(dead_code)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, TimeZone, Utc};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{ConnectOptions, Connection, Executor, PgConnection};
use store::{NewDevice, NewPosition, NewStatus, PositionSource, Store};

static COUNTER: AtomicU32 = AtomicU32::new(0);

pub struct TestDb {
    pub store: Store,
    name: String,
    admin: PgConnectOptions,
}

fn admin_options() -> PgConnectOptions {
    let url = std::env::var("FLEET_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://localhost:5432/postgres".to_owned());
    url.parse::<PgConnectOptions>()
        .expect("FLEET_TEST_DATABASE_URL")
        .disable_statement_logging()
}

impl TestDb {
    /// Creates `fleet_test_<pid>_<nanos>_<n>` and applies the migrations.
    pub async fn new() -> TestDb {
        let db = TestDb::empty().await;
        db.store.migrate().await.expect("migrations apply");
        db
    }

    /// Creates the database without applying migrations.
    pub async fn empty() -> TestDb {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let name = format!(
            "fleet_test_{}_{}_{}",
            std::process::id(),
            nanos,
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let admin = admin_options();
        let mut conn = PgConnection::connect_with(&admin)
            .await
            .expect("connect to test server");
        conn.execute(format!("CREATE DATABASE {name}").as_str())
            .await
            .expect("create database");
        // A non-UTC session time zone proves nothing depends on the server's zone.
        conn.execute(format!("ALTER DATABASE {name} SET timezone TO 'America/La_Paz'").as_str())
            .await
            .expect("set time zone");
        conn.close().await.ok();
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect_with(admin.clone().database(&name))
            .await
            .expect("connect to test database");
        TestDb {
            store: Store::from_pool(pool),
            name,
            admin,
        }
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        let admin = self.admin.clone();
        let name = self.name.clone();
        // Drop runs inside the test runtime; use a separate thread and runtime.
        let result = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            rt.block_on(async move {
                let mut conn = PgConnection::connect_with(&admin).await?;
                conn.execute(format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)").as_str())
                    .await?;
                conn.close().await?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
            })
            .map_err(|e| std::io::Error::other(e.to_string()))
        })
        .join();
        if !matches!(result, Ok(Ok(()))) {
            eprintln!(
                "warning: could not drop test database {}: {result:?}",
                self.name
            );
        }
    }
}

/// `2026-12-11T15:00:00Z` plus `secs`.
pub fn t(secs: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 11, 15, 0, 0).unwrap() + chrono::Duration::seconds(secs)
}

pub async fn device(store: &Store, imei: &str) -> i64 {
    store
        .create_device(&NewDevice {
            imei: imei.to_owned(),
            name: format!("Camión {}", &imei[13..]),
            ..NewDevice::default()
        })
        .await
        .expect("create device")
        .id
}

pub fn position(device_id: i64, device_time: DateTime<Utc>, serial: i32) -> NewPosition {
    NewPosition {
        device_id,
        device_time,
        server_time: device_time + chrono::Duration::seconds(2),
        lat: -16.5,
        lon: -68.15,
        speed_kmh: 42,
        course: 270,
        satellites: 9,
        valid_fix: true,
        source: PositionSource::Gps,
        acc: Some(true),
        mileage_km: Some(1234.5),
        reupload: false,
        upload_mode: Some(0),
        mcc: Some(736),
        mnc: Some(2),
        lac: Some(1001),
        cell_id: Some(123_456),
        address: None,
        serial,
    }
}

pub fn status(device_id: i64, time: DateTime<Utc>) -> NewStatus {
    NewStatus {
        device_id,
        time,
        acc: true,
        fuel_cut: false,
        charging: true,
        gps_tracking: true,
        armed: false,
        battery_level: 5,
        gsm_level: 4,
        external_voltage: None,
        alarm_code: None,
    }
}
