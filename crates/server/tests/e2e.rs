//! End-to-end: the full `fleet-server` in-process against a scratch PostgreSQL database,
//! driven by the C902 simulator, the HTTP API and the WebSocket.

mod common;

use std::time::Duration;

use common::*;
use reqwest::StatusCode;
use serde_json::{Value, json};
use simulator::{Route, Scenario, Tuning};
use store::Store;

fn positions_path(id: i64) -> String {
    format!("/api/devices/{id}/positions?from={}", hour_ago())
}

fn events_path(kind: &str) -> String {
    format!("/api/events?from={}&type={kind}", hour_ago())
}

/// Parses an RFC 3339 time of an API answer.
fn ts(v: &Value) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(v.as_str().unwrap_or_else(|| panic!("time: {v}")))
        .unwrap()
        .to_utc()
}

async fn count(store: &Store, sql: &str, imei: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(imei)
        .fetch_one(store.pool())
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn positions_live_profile_engine_cut_and_geocoding() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "860000000000101";
    let id = s.register(imei, "Camión 01").await;
    // The simulator drives at 20-55 km/h; allow the cut for the test.
    let res = s
        .patch("/api/settings", json!({"engine_cut_max_speed_kmh": 120}))
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    let live = s.live().await;
    let _sim = Sim::start(sim_config(srv.gt06, 860_000_000_000_101, Scenario::Normal));

    // Positions are stored with negative (south, west) La Paz coordinates.
    let positions = eventually(15, || async {
        let res = s.get(&positions_path(id)).await;
        let list = res.body.as_array().cloned().unwrap_or_default();
        (list.len() >= 3).then_some(list)
    })
    .await;
    for p in &positions {
        let (lat, lon) = (p["lat"].as_f64().unwrap(), p["lon"].as_f64().unwrap());
        assert!((-16.53..-16.49).contains(&lat), "{p}");
        assert!((-68.14..-68.11).contains(&lon), "{p}");
        assert_eq!(p["source"], "gps");
        assert_eq!(p["valid_fix"], true);
        assert_eq!(p["device_id"], id);
    }
    live.wait("position", 10, |d| d["device_id"] == id).await;
    live.wait("device", 10, |d| {
        d["device_id"] == id && d["online"] == true
    })
    .await;

    // First login: the 12 profile commands are queued and acknowledged by the device,
    // then the profile is marked applied.
    let commands = eventually(20, || async {
        let list = s.get(&format!("/api/devices/{id}/commands")).await.body;
        let list = list.as_array().cloned().unwrap_or_default();
        let done = list.len() >= 12 && list.iter().all(|c| c["status"] == "acknowledged");
        done.then_some(list)
    })
    .await;
    assert_eq!(commands.len(), 12);
    assert!(commands.iter().all(|c| c["requested_by"] == "system"));
    assert!(commands.iter().any(|c| c["text"] == "SZCS#GT06SEL=1"));
    let last_reply = commands.iter().map(|c| ts(&c["replied_at"])).max().unwrap();
    let device = eventually(10, || async {
        let d = s.get(&format!("/api/devices/{id}")).await.body;
        d["profile_applied_at"].as_str()?;
        (ts(&d["profile_applied_at"]) >= last_reply).then_some(d)
    })
    .await;
    assert_eq!(device["online"], true);
    live.wait("device_updated", 10, |d| {
        d["id"] == id && d["profile_applied_at"].as_str().is_some()
    })
    .await;

    // Engine cut: pending → sent → acknowledged; the next heartbeat reports the cut.
    let res = s
        .post(
            &format!("/api/devices/{id}/commands"),
            json!({"type": "engine_cut", "params": {"confirm": true}}),
        )
        .await;
    assert_eq!(res.status, StatusCode::ACCEPTED, "{}", res.text);
    assert_eq!(res.body["status"], "pending");
    let cid = res.body["id"].as_i64().unwrap();
    let done = eventually(10, || async {
        let c = s.get(&format!("/api/commands/{cid}")).await.body;
        (c["status"] == "acknowledged").then_some(c)
    })
    .await;
    assert_eq!(done["text"], "DYD,000000#");
    assert_eq!(done["reply"], "DYD=Success!");
    assert!(done["sent_at"].is_string() && done["replied_at"].is_string());
    let mut statuses: Vec<String> = live
        .of_type("command")
        .iter()
        .filter(|c| c["id"] == cid)
        .map(|c| c["status"].as_str().unwrap().to_owned())
        .collect();
    statuses.dedup();
    assert_eq!(statuses, ["pending", "sent", "acknowledged"]);
    let status = live
        .wait("status", 10, |d| {
            d["device_id"] == id && d["fuel_cut"] == true
        })
        .await;
    assert_eq!(status["fuel_cut"], true);
    let d = s.get(&format!("/api/devices/{id}")).await.body;
    assert_eq!(d["status"]["fuel_cut"], true);
    let cut = s.get(&events_path("fuel_cut")).await.body;
    assert_eq!(cut.as_array().unwrap().len(), 1, "{cut}");
    assert_eq!(cut[0]["severity"], "critical");
    assert_eq!(cut[0]["details"]["command_id"], cid);

    // Reverse geocoding through the (fake) Nominatim, with the service User-Agent.
    eventually(10, || async {
        let d = s.get(&format!("/api/devices/{id}")).await.body;
        (d["last_position"]["address"] == FAKE_ADDRESS).then_some(())
    })
    .await;
    let agents = srv.nominatim.user_agents.lock().unwrap().clone();
    assert!(!agents.is_empty());
    assert!(
        agents
            .iter()
            .all(|ua| ua.starts_with("fleet-server/") && ua.ends_with("(gps.nextlogsrl.com)")),
        "{agents:?}"
    );

    // Health and metrics on the same listener.
    let health = s.get("/api/health").await.body;
    assert_eq!(health, json!({"status": "ok", "connected_devices": 1}));
    let metrics = s
        .client
        .get(format!("{}/metrics", s.base))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    for needle in [
        "fleet_devices_connected 1",
        "fleet_gateway_packets_in_total",
        "fleet_gateway_frames_out_total",
        "fleet_gateway_frame_errors_total 0",
        "fleet_gateway_ack_latency_seconds_count",
        "fleet_pipeline_queue_depth",
        "fleet_commands{status=\"acknowledged\"} 13",
    ] {
        assert!(metrics.contains(needle), "missing {needle:?} in\n{metrics}");
    }
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sos_alarm_creates_one_event_and_reaches_the_live_stream() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "860000000000201";
    let id = s.register(imei, "Camión SOS").await;
    let live = s.live().await;
    let mut cfg = sim_config(srv.gt06, 860_000_000_000_201, Scenario::Alarms);
    cfg.tuning.alarm_every_ticks = 1;
    let _sim = Sim::start(cfg);

    // At least two SOS alarm frames (alarm code 0x01 at byte 34 of a 0x16 frame).
    let store = srv.db.store().await;
    eventually(15, || async {
        let n = count(
            &store,
            "SELECT count(*) FROM raw_packets WHERE imei = $1 AND direction = 'in'
               AND get_byte(bytes, 3) = 22 AND get_byte(bytes, 34) = 1",
            imei,
        )
        .await;
        (n >= 2).then_some(())
    })
    .await;
    eventually(10, || async {
        let pc = s.get(&events_path("power_cut")).await.body;
        (!pc.as_array()?.is_empty()).then_some(())
    })
    .await;
    let sos = s.get(&events_path("sos")).await.body;
    let sos = sos.as_array().unwrap();
    assert_eq!(
        sos.len(),
        1,
        "repeated SOS alarms collapse into one event: {sos:?}"
    );
    assert_eq!(sos[0]["device_id"], id);
    assert_eq!(sos[0]["severity"], "critical");
    assert_eq!(sos[0]["details"]["alarm_code"], 1);
    assert!(sos[0]["lat"].as_f64().unwrap() < 0.0);
    assert!(sos[0]["lon"].as_f64().unwrap() < 0.0);
    let pushed = live.wait("event", 10, |e| e["type"] == "sos").await;
    assert_eq!(pushed["id"], sos[0]["id"]);
    assert_eq!(
        live.of_type("event")
            .iter()
            .filter(|e| e["type"] == "sos")
            .count(),
        1
    );
    // The alarm also stored its status with the alarm code (one row per device second).
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM device_status WHERE device_id = $1 AND alarm_code = 1",
    )
    .bind(id)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert!(n >= 1);
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unknown_imei_is_quarantined_until_registered() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let imei = "860000000000301";
    let _sim = Sim::start(sim_config(srv.gt06, 860_000_000_000_301, Scenario::Normal));
    let store = srv.db.store().await;
    let entry = eventually(15, || async {
        let q = store.list_quarantine().await.unwrap();
        q.into_iter()
            .find(|e| e.imei == imei && e.packet_count >= 5)
    })
    .await;
    assert!(entry.remote_addr.unwrap().starts_with("127.0.0.1:"));
    let positions: i64 = sqlx::query_scalar("SELECT count(*) FROM positions")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(positions, 0, "no fleet data for an unknown IMEI");
    let statuses: i64 = sqlx::query_scalar("SELECT count(*) FROM device_status")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(statuses, 0);
    assert!(
        count(
            &store,
            "SELECT count(*) FROM raw_packets WHERE imei = $1",
            imei
        )
        .await
            > 0
    );
    assert_eq!(s.get("/api/devices").await.body, json!([]));

    // Registering it ends the quarantine; data flows without a reconnect.
    let id = s.register(imei, "Nuevo").await;
    eventually(10, || async {
        let list = s.get(&positions_path(id)).await.body;
        (!list.as_array()?.is_empty()).then_some(())
    })
    .await;
    let quarantine = store.list_quarantine().await.unwrap();
    assert!(!quarantine.iter().any(|e| e.imei == imei), "{quarantine:?}");
    srv.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_buffer_is_reuploaded_in_device_time_order() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let id = s.register("860000000000401", "Sin cobertura").await;
    let mut cfg = sim_config(srv.gt06, 860_000_000_000_401, Scenario::Offline);
    cfg.interval = Duration::from_millis(400);
    cfg.tuning = Tuning {
        acc_on_ticks: 100_000,
        online_ticks: 3,
        offline_ticks: 4,
        ..Tuning::default()
    };
    let _sim = Sim::start(cfg);

    let positions = eventually(25, || async {
        let list = s.get(&positions_path(id)).await.body;
        let list = list.as_array()?.clone();
        let reuploads = list.iter().filter(|p| p["reupload"] == true).count();
        let last_reupload = list.iter().rposition(|p| p["reupload"] == true)?;
        // Buffered points plus live points after them.
        (reuploads >= 4 && last_reupload + 2 < list.len()).then_some(list)
    })
    .await;
    let times: Vec<_> = positions.iter().map(|p| ts(&p["device_time"])).collect();
    assert!(
        times.windows(2).all(|w| w[0] <= w[1]),
        "device-time order: {times:?}"
    );
    // Every re-uploaded point lies between the live points around its gap.
    let first_re = positions
        .iter()
        .position(|p| p["reupload"] == true)
        .unwrap();
    assert!(first_re > 0, "live points come before the first gap");
    let before = ts(&positions[first_re - 1]["device_time"]);
    let after = ts(&positions[first_re..]
        .iter()
        .find(|p| p["reupload"] == false)
        .unwrap()["device_time"]);
    for p in positions[first_re..]
        .iter()
        .take_while(|p| p["reupload"] == true)
    {
        let t = ts(&p["device_time"]);
        assert!(before <= t && t <= after, "{before} <= {t} <= {after}");
        assert!(ts(&p["server_time"]) > t, "uploaded after the fact");
    }
    // The coverage gap closed the session: one device_offline event per gap.
    let offline = s.get(&events_path("device_offline")).await.body;
    assert!(!offline.as_array().unwrap().is_empty());
    assert_eq!(offline[0]["severity"], "warning");
    srv.stop().await;
}

/// Rows that `reprocess` must reproduce exactly.
async fn snapshot(store: &Store) -> (Vec<Value>, Vec<Value>, i64) {
    let positions: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_array(id, device_id, device_time, serial, lat, lon, speed_kmh,
                course, satellites, valid_fix, source, acc, mileage_km, reupload, server_time)
           FROM positions ORDER BY device_id, device_time, serial",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    let events: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_array(id, device_id, time, type, dedup_key, acknowledged_at,
                acknowledged_by, details) FROM events ORDER BY id",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    let statuses: i64 = sqlx::query_scalar("SELECT count(*) FROM device_status")
        .fetch_one(store.pool())
        .await
        .unwrap();
    (positions, events, statuses)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reprocess_reproduces_positions_and_events_without_duplicates() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let id = s.register("860000000000501", "Reproceso").await;
    let mut cfg = sim_config(srv.gt06, 860_000_000_000_501, Scenario::Alarms);
    cfg.tuning.alarm_every_ticks = 3;
    let mut sim = Sim::start(cfg);
    let first = eventually(15, || async {
        let list = s
            .get(&format!("/api/events?from={}", hour_ago()))
            .await
            .body;
        let list = list.as_array()?.clone();
        let positions = s.get(&positions_path(id)).await.body;
        (list.len() >= 3 && positions.as_array()?.len() >= 15).then(|| list.last().cloned())?
    })
    .await;
    let eid = first["id"].as_i64().unwrap();
    let res = s.post(&format!("/api/events/{eid}/ack"), json!({})).await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    sim.stop();
    srv.stop().await;

    let store = srv.db.store().await;
    let before = snapshot(&store).await;
    assert!(before.0.len() >= 15 && before.1.len() >= 3 && before.2 > 0);
    let to = chrono::Utc::now() + chrono::Duration::seconds(1);
    for run in 0..2 {
        let report = server::reprocess::run(&store, chrono::DateTime::UNIX_EPOCH, to)
            .await
            .unwrap();
        assert_eq!(report.stats.positions_inserted, 0, "run {run}: {report:?}");
        assert_eq!(report.stats.positions_updated, before.0.len() as u64);
        assert_eq!(report.stats.statuses_inserted, 0, "run {run}: {report:?}");
        assert_eq!(report.stats.events, 0, "run {run}: {report:?}");
        assert_eq!(report.undecodable, 0);
        assert_eq!(snapshot(&store).await, before, "run {run}");
    }
    let acked: Option<String> =
        sqlx::query_scalar("SELECT acknowledged_by FROM events WHERE id = $1")
            .bind(eid)
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(acked.as_deref(), Some(ADMIN));

    // A wiped derived table is rebuilt identically from the raw packets.
    sqlx::query("DELETE FROM device_status")
        .execute(store.pool())
        .await
        .unwrap();
    let report = server::reprocess::run(&store, chrono::DateTime::UNIX_EPOCH, to)
        .await
        .unwrap();
    assert_eq!(report.stats.statuses_inserted as i64, before.2);
    assert_eq!(snapshot(&store).await, before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scripted_route_produces_geofence_enter_exit_and_overspeed() {
    let mut srv = TestServer::start().await;
    let s = srv.login().await;
    let id = s.register("860000000000601", "Ruta").await;
    // Overspeed limit 25 km/h (the simulator drives at 20-55 km/h).
    let mut profile = s.get(&format!("/api/devices/{id}")).await.body["profile"].clone();
    profile["overspeed_kmh"] = json!(25);
    let res = s
        .patch(&format!("/api/devices/{id}"), json!({"profile": profile}))
        .await;
    assert_eq!(res.status, StatusCode::OK, "{}", res.text);
    // A 20 m north-south shuttle; the geofence covers its southern half.
    let res = s
        .post(
            "/api/geofences",
            json!({
                "name": "Depósito", "kind": "polygon",
                "coordinates": [[-68.1302, -16.5003], [-68.1298, -16.5003],
                                [-68.1298, -16.50009], [-68.1302, -16.50009]],
                "device_ids": [id]
            }),
        )
        .await;
    assert_eq!(res.status, StatusCode::CREATED, "{}", res.text);
    let gid = res.body["id"].as_i64().unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await; // geofence reload
    let mut cfg = sim_config(srv.gt06, 860_000_000_000_601, Scenario::Normal);
    cfg.interval = Duration::from_millis(100);
    cfg.route = Route::new(vec![(-16.50000, -68.13000), (-16.50018, -68.13000)]).unwrap();
    let _sim = Sim::start(cfg);

    let events = eventually(25, || async {
        let list = s
            .get(&format!("/api/events?from={}", hour_ago()))
            .await
            .body;
        let list = list.as_array()?.clone();
        let has = |t: &str| list.iter().any(|e| e["type"] == t);
        (has("geofence_enter") && has("geofence_exit") && has("overspeed")).then_some(list)
    })
    .await;
    for e in events
        .iter()
        .filter(|e| e["type"] == "geofence_enter" || e["type"] == "geofence_exit")
    {
        assert_eq!(e["details"]["geofence_id"], gid);
        assert_eq!(e["severity"], "warning");
    }
    let overspeed: Vec<&Value> = events.iter().filter(|e| e["type"] == "overspeed").collect();
    assert_eq!(overspeed.len(), 1, "one event per episode: {overspeed:?}");
    assert_eq!(overspeed[0]["details"]["limit_kmh"], 25.0);
    assert!(overspeed[0]["details"]["speed_kmh"].as_f64().unwrap() > 25.0);
    // The rules persisted the inside/outside state for restarts.
    let store = srv.db.store().await;
    let states = store.geofence_states(id).await.unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].geofence_id, gid);
    srv.stop().await;
}
