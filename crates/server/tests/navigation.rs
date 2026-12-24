//! Navigation events (L4 of `odd/tasks/navigation-events.md`) through the live pipeline:
//! a scripted C902 over TCP, the HTTP API and the WebSocket.

mod common;

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use common::*;
use gt06::{AlarmCode, DateTime as GtTime, GpsInfo, Imei, Lbs, Packet, TerminalInfo, UploadMode};
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::OwnedWriteHalf;

/// A scripted device: logs in, then writes packets; whatever the server sends is drained.
struct Device {
    tx: OwnedWriteHalf,
    serial: u16,
    drain: tokio::task::JoinHandle<()>,
}

impl Device {
    async fn connect(srv: &TestServer, imei: &str) -> Device {
        let mut tcp = tokio::net::TcpStream::connect(srv.gt06).await.unwrap();
        let login = Packet::Login {
            imei: Imei::new(imei).unwrap(),
            type_id: None,
            timezone_language: None,
        };
        tcp.write_all(&login.encode(1).unwrap()).await.unwrap();
        let mut ack = [0u8; 10];
        tcp.read_exact(&mut ack).await.unwrap();
        assert_eq!(&ack[..4], &[0x78, 0x78, 0x05, 0x01]);
        let (mut rx, tx) = tcp.into_split();
        let drain = tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            while matches!(rx.read(&mut buf).await, Ok(n) if n > 0) {}
        });
        Device {
            tx,
            serial: 2,
            drain,
        }
    }

    /// Sends a packet with the next serial and returns its bytes.
    async fn send(&mut self, packet: &Packet) -> Vec<u8> {
        let bytes = packet.encode(self.serial).unwrap();
        self.serial += 1;
        self.tx.write_all(&bytes).await.unwrap();
        bytes
    }

    async fn resend(&mut self, bytes: &[u8]) {
        self.tx.write_all(bytes).await.unwrap();
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.drain.abort();
    }
}

/// One fix of the script.
#[derive(Clone, Copy)]
struct Fix {
    secs: i64,
    lon: f64,
    speed: u8,
    acc: bool,
    mileage: u32,
    reupload: bool,
}

const LAT: f64 = -17.7833;

fn gps(base: DateTime<Utc>, f: &Fix) -> GpsInfo {
    GpsInfo {
        datetime: GtTime::from_unix((base + TimeDelta::seconds(f.secs)).timestamp()).unwrap(),
        gps_info_len: 12,
        satellites: 9,
        latitude: LAT,
        longitude: f.lon,
        speed_kmh: f.speed,
        course: 90,
        fixed: true,
        differential: false,
    }
}

const LBS: Lbs = Lbs {
    mcc: 736,
    mnc: 2,
    lac: 1001,
    cell_id: 4242,
};

fn v3(base: DateTime<Utc>, f: &Fix) -> Packet {
    Packet::LocationV3 {
        gps: gps(base, f),
        lbs: LBS,
        acc: f.acc,
        upload_mode: UploadMode::Interval,
        reupload: f.reupload,
        mileage: f.mileage,
    }
}

fn alarm(base: DateTime<Utc>, f: &Fix, code: u8) -> Packet {
    Packet::Alarm {
        gps: gps(base, f),
        lbs_length: 9,
        lbs: LBS,
        terminal: TerminalInfo::from_byte(0x46),
        voltage_level: 5,
        gsm_level: 4,
        alarm: AlarmCode::from(code),
        language: 2,
    }
}

/// Device times start 50 minutes ago (whole seconds) so `from=hour_ago` covers them.
fn base_time() -> DateTime<Utc> {
    let now = Utc::now() - TimeDelta::minutes(50);
    DateTime::from_timestamp(now.timestamp(), 0).unwrap()
}

fn iso(base: DateTime<Utc>, secs: i64) -> String {
    (base + TimeDelta::seconds(secs)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

async fn events(s: &Session) -> Vec<Value> {
    let mut list = s
        .get(&format!("/api/events?from={}", hour_ago()))
        .await
        .body
        .as_array()
        .cloned()
        .unwrap_or_default();
    list.reverse(); // oldest first
    list
}

fn of_type<'a>(list: &'a [Value], kind: &str) -> Vec<&'a Value> {
    list.iter().filter(|e| e["type"] == kind).collect()
}

/// `(time, details)` of every event of `kind`, oldest first.
fn summary(list: &[Value], kind: &str) -> Vec<(Value, Value)> {
    of_type(list, kind)
        .into_iter()
        .map(|e| (e["time"].clone(), e["details"].clone()))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scripted_drive_produces_every_navigation_event() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "860000000000901";
    let id = s.register(imei, "Ruta Santa Cruz").await;
    let res = s
        .patch("/api/settings", json!({"continuous_driving_minutes": 15}))
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    // The server reloads the rule settings periodically.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let live = s.live().await;
    let base = base_time();

    let lon0 = -63.20;
    let mut script: Vec<Fix> = Vec::new();
    // Parked with ACC off for 4 minutes, odometer 4985 km.
    for m in 0..4 {
        script.push(Fix {
            secs: m * 60,
            lon: lon0,
            speed: 0,
            acc: false,
            mileage: 4985,
            reupload: false,
        });
    }
    // Moves off (trip start), +10 km/h/s then -11 km/h/s, 2 s apart.
    let moving = |secs, lon, speed, mileage| Fix {
        secs,
        lon,
        speed,
        acc: true,
        mileage,
        reupload: false,
    };
    script.push(moving(240, lon0, 20, 4985));
    script.push(moving(242, lon0 + 0.0002, 40, 4985));
    script.push(moving(244, lon0 + 0.0004, 18, 4985));
    // 40 km/h, one fix a minute from 300 s to 1260 s; the odometer reaches 5000 at 900 s.
    let mut lon = lon0 + 0.0004;
    for i in 0..=16i64 {
        lon += 0.006;
        script.push(moving(300 + i * 60, lon, 40, 4990 + i as u32));
    }
    // Idling with ACC on from 1320 s to 1740 s.
    for m in 0..8i64 {
        script.push(Fix {
            secs: 1320 + m * 60,
            lon,
            speed: 0,
            acc: true,
            mileage: 5006,
            reupload: false,
        });
    }
    // Drives off again.
    lon += 0.006;
    script.push(moving(1800, lon, 40, 5007));

    let mut dev = Device::connect(&srv, imei).await;
    for f in &script {
        dev.send(&v3(base, f)).await;
    }
    // Device harsh alarms (0xF0, 0xF1) keep producing the same event types.
    lon += 0.006;
    dev.send(&alarm(base, &moving(1860, lon, 40, 5008), 0xF0))
        .await;
    lon += 0.006;
    dev.send(&alarm(base, &moving(1920, lon, 40, 5009), 0xF1))
        .await;

    let list = eventually(20, || async {
        let list = events(&s).await;
        let device_harsh = list
            .iter()
            .filter(|e| e["details"]["source"] == "device")
            .count();
        (of_type(&list, "trip_start").len() == 2 && device_harsh == 2).then_some(list)
    })
    .await;

    assert_eq!(
        summary(&list, "trip_start"),
        [
            (json!(iso(base, 240)), json!({})),
            (json!(iso(base, 1800)), json!({}))
        ]
    );
    assert_eq!(
        summary(&list, "harsh_acceleration"),
        [
            (
                json!(iso(base, 242)),
                json!({"source": "computed", "from_kmh": 20.0, "to_kmh": 40.0,
                       "rate_kmh_per_s": 10.0})
            ),
            (
                json!(iso(base, 1860)),
                json!({"alarm_code": 240, "source": "device"})
            )
        ]
    );
    assert_eq!(
        summary(&list, "harsh_braking"),
        [
            (
                json!(iso(base, 244)),
                json!({"source": "computed", "from_kmh": 40.0, "to_kmh": 18.0,
                       "rate_kmh_per_s": 11.0})
            ),
            (
                json!(iso(base, 1920)),
                json!({"alarm_code": 241, "source": "device"})
            )
        ]
    );
    assert_eq!(
        summary(&list, "maintenance_due"),
        [(
            json!(iso(base, 900)),
            json!({"odometer_km": 5000.0, "milestone_km": 5000})
        )]
    );
    assert_eq!(
        summary(&list, "continuous_driving"),
        [(json!(iso(base, 1140)), json!({"duration_secs": 900}))]
    );
    assert_eq!(
        summary(&list, "idle"),
        [(json!(iso(base, 1320)), json!({"duration_secs": 300}))]
    );
    // The trip report sees the same trip with the same thresholds.
    let trips = s
        .get(&format!(
            "/api/devices/{id}/trips?from={}&to={}",
            iso(base, -60),
            iso(base, 3600)
        ))
        .await
        .body;
    assert_eq!(trips[0]["start_time"], iso(base, 240), "{trips}");
    assert_eq!(trips[0]["end_time"], iso(base, 1320), "{trips}");
    let end = summary(&list, "trip_end");
    assert_eq!(
        end,
        [(
            json!(iso(base, 1320)),
            json!({"distance_km": trips[0]["distance_km"], "duration_secs": 1080})
        )]
    );
    assert!(trips[0]["distance_km"].as_f64().unwrap() > 6.0, "{trips}");

    // Full event shape: severity, position, device.
    let idle = of_type(&list, "idle")[0];
    assert_eq!(idle["device_id"], id);
    assert_eq!(idle["severity"], "warning");
    assert_eq!(idle["lat"], LAT);
    assert_eq!(idle["acknowledged_at"], Value::Null);
    let start = of_type(&list, "trip_start")[0];
    assert_eq!(
        (start["severity"].clone(), start["lon"].clone()),
        (json!("info"), json!(lon0))
    );
    for kind in ["trip_end", "continuous_driving", "maintenance_due"] {
        let e = of_type(&list, kind)[0];
        let expected = if kind == "trip_end" {
            "info"
        } else {
            "warning"
        };
        assert_eq!(e["severity"], expected, "{kind}");
    }
    // Published on the WebSocket like every other event.
    for kind in [
        "trip_start",
        "trip_end",
        "idle",
        "continuous_driving",
        "maintenance_due",
        "harsh_acceleration",
        "harsh_braking",
    ] {
        live.wait("event", 10, |e| e["type"] == kind && e["device_id"] == id)
            .await;
    }
    drop(dev);
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reuploads_duplicates_and_reprocessing_never_double_emit() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "860000000000902";
    s.register(imei, "Buffer").await;
    let base = base_time();
    let fix = |secs, lon, speed, reupload| Fix {
        secs,
        lon,
        speed,
        acc: true,
        mileage: 100,
        reupload,
    };
    let mut dev = Device::connect(&srv, imei).await;
    // Buffered points re-uploaded after a coverage gap: +20 km/h in 2 s is not harsh.
    dev.send(&v3(base, &fix(0, -63.2000, 20, true))).await;
    dev.send(&v3(base, &fix(2, -63.2002, 60, true))).await;
    // Real-time then re-uploaded: not harsh either.
    dev.send(&v3(base, &fix(10, -63.2010, 60, false))).await;
    dev.send(&v3(base, &fix(12, -63.2012, 20, true))).await;
    // Two real-time fixes: harsh acceleration (+10 km/h/s), sent twice.
    dev.send(&v3(base, &fix(20, -63.2020, 20, false))).await;
    let harsh = dev.send(&v3(base, &fix(22, -63.2022, 40, false))).await;
    dev.resend(&harsh).await;
    dev.send(&v3(base, &fix(80, -63.2080, 40, false))).await;

    let store = srv.db.store().await;
    eventually(15, || async {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM positions")
            .fetch_one(store.pool())
            .await
            .unwrap();
        (n == 7).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let list = events(&s).await;
    assert_eq!(
        summary(&list, "harsh_acceleration"),
        [(
            json!(iso(base, 22)),
            json!({"source": "computed", "from_kmh": 20.0, "to_kmh": 40.0,
                   "rate_kmh_per_s": 10.0})
        )]
    );
    assert!(of_type(&list, "harsh_braking").is_empty(), "{list:?}");
    assert_eq!(of_type(&list, "trip_start").len(), 1, "{list:?}");
    let before = list.len();
    drop(dev);
    srv.stop().await;

    // Reprocessing the raw packets twice adds nothing.
    let to = Utc::now() + TimeDelta::seconds(1);
    for run in 0..2 {
        let report = server::reprocess::run(&store, DateTime::UNIX_EPOCH, to)
            .await
            .unwrap();
        assert_eq!(report.stats.events, 0, "run {run}: {report:?}");
        assert_eq!(report.stats.positions_inserted, 0, "run {run}");
    }
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events WHERE type NOT IN ('device_offline', 'device_online')",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(total as usize, before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn changed_thresholds_apply_to_the_live_pipeline() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "860000000000903";
    s.register(imei, "Umbral").await;
    let res = s
        .patch(
            "/api/settings",
            json!({"harsh_accel_kmh_per_s": 15, "maintenance_interval_km": 0}),
        )
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    tokio::time::sleep(Duration::from_millis(800)).await;
    let base = base_time();
    let fix = |secs, lon, speed, mileage| Fix {
        secs,
        lon,
        speed,
        acc: true,
        mileage,
        reupload: false,
    };
    let mut dev = Device::connect(&srv, imei).await;
    // +10 km/h/s: below 15. +16 km/h/s: at or above. Odometer crosses 5000 (disabled).
    dev.send(&v3(base, &fix(0, -63.2000, 20, 4999))).await;
    dev.send(&v3(base, &fix(2, -63.2002, 40, 5001))).await;
    dev.send(&v3(base, &fix(4, -63.2004, 72, 5002))).await;
    let list = eventually(15, || async {
        let list = events(&s).await;
        (!of_type(&list, "harsh_acceleration").is_empty()).then_some(list)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let list = if list.len() < 2 {
        events(&s).await
    } else {
        list
    };
    assert_eq!(
        summary(&list, "harsh_acceleration"),
        [(
            json!(iso(base, 4)),
            json!({"source": "computed", "from_kmh": 40.0, "to_kmh": 72.0,
                   "rate_kmh_per_s": 16.0})
        )]
    );
    assert!(of_type(&list, "maintenance_due").is_empty(), "{list:?}");
    drop(dev);
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_keeps_the_trip_and_the_idling_in_progress() {
    use server::directory::DeviceInfo;
    use server::events::EventSink;
    use server::processor::{DeviceProcessor, Geofences, RuleSettings, Shared};

    let db = TestDb::new().await;
    let store = db.store().await;
    store.migrate().await.unwrap();
    let device = store
        .create_device(&store::NewDevice {
            imei: "860000000000904".into(),
            ..store::NewDevice::default()
        })
        .await
        .unwrap();
    let info = DeviceInfo::from(&device);
    let shared = Shared {
        store: store.clone(),
        events: EventSink::store_only(store.clone()),
        live: None,
        geofences: Geofences::default(),
        settings: RuleSettings::default(),
        geocode: None,
    };
    shared.settings.reload(&store).await.unwrap();
    let config = shared.settings.get();
    let base = base_time();
    let restart = || DeviceProcessor::restore(&store, device.id, &config);

    let mut script = Script {
        base,
        lon: -63.20,
        serial: 1,
    };
    let minute = async |script: &mut Script, p: &mut DeviceProcessor, m: i64, driving: bool| {
        let (packet, at, serial) = script.next(m, driving);
        p.process(&shared, &info, &packet, at, serial)
            .await
            .unwrap();
    };

    // Trip from minute 0; the server restarts while driving.
    let mut p = restart().await.unwrap();
    for m in 0..=10 {
        minute(&mut script, &mut p, m, true).await;
    }
    let mut p = restart().await.unwrap();
    for m in 11..=15 {
        minute(&mut script, &mut p, m, true).await;
    }
    // Idling with ACC on from minute 16; restarts after the idle event.
    for m in 16..=21 {
        minute(&mut script, &mut p, m, false).await;
    }
    let mut p = restart().await.unwrap();
    for m in 22..=30 {
        minute(&mut script, &mut p, m, false).await;
    }
    minute(&mut script, &mut p, 31, true).await;

    let rows: Vec<(String, chrono::DateTime<Utc>, Value)> =
        sqlx::query_as("SELECT type, time, details FROM events ORDER BY time, id")
            .fetch_all(store.pool())
            .await
            .unwrap();
    let at = |m: i64| base + TimeDelta::minutes(m);
    let kinds = |kind: &str| -> Vec<(chrono::DateTime<Utc>, Value)> {
        rows.iter()
            .filter(|r| r.0 == kind)
            .map(|r| (r.1, r.2.clone()))
            .collect()
    };
    assert_eq!(
        kinds("trip_start"),
        [(at(0), json!({})), (at(31), json!({}))],
        "{rows:?}"
    );
    let ends = kinds("trip_end");
    assert_eq!(ends.len(), 1, "{rows:?}");
    assert_eq!(ends[0].0, at(16));
    assert_eq!(ends[0].1["duration_secs"], 960, "trip from minute 0 to 16");
    assert_eq!(
        kinds("idle"),
        [(at(16), json!({"duration_secs": 300}))],
        "{rows:?}"
    );
}

/// One V3 fix a minute for [`DeviceProcessor::process`].
struct Script {
    base: DateTime<Utc>,
    lon: f64,
    serial: u16,
}

impl Script {
    fn next(&mut self, m: i64, driving: bool) -> (Packet, DateTime<Utc>, u16) {
        if driving {
            self.lon += 0.006;
        }
        self.serial += 1;
        let f = Fix {
            secs: m * 60,
            lon: self.lon,
            speed: if driving { 40 } else { 0 },
            acc: true,
            mileage: 100,
            reupload: false,
        };
        (
            v3(self.base, &f),
            self.base + TimeDelta::seconds(m * 60 + 1),
            self.serial,
        )
    }
}
