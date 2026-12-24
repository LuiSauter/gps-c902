//! `fleet` scenario (navigation-events L5): 10 vehicles in Santa Cruz de la Sierra, one
//! behavior each, checked deterministically (fixed seed) through the public API.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use gt06::{FrameDecoder, Packet, UploadMode, ack};
use simulator::fleet::{self, Behavior, VEHICLES, VehicleSim};
use simulator::{Route, Scenario, SimConfig, spawn};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::timeout;

const SEED: u64 = 0x5EED_2026;
/// 2026-12-24 12:00:00 UTC.
const START: i64 = 1_798_113_600;
const HOUR: u32 = 3_600;

/// Santa Cruz de la Sierra (beyond the 8th ring), far from La Paz.
const LAT_MIN: f64 = -17.90;
const LAT_MAX: f64 = -17.68;
const LON_MIN: f64 = -63.28;
const LON_MAX: f64 = -63.08;

#[derive(Debug, Clone, Copy)]
struct Report {
    t: i64,
    lat: f64,
    lon: f64,
    speed: f64,
    course: u16,
    acc: bool,
    mode: UploadMode,
    reupload: bool,
    mileage: u32,
}

fn report(p: &Packet) -> Report {
    match p {
        Packet::LocationV3 {
            gps,
            acc,
            upload_mode,
            reupload,
            mileage,
            ..
        } => Report {
            t: gps.datetime.to_unix(),
            lat: gps.latitude,
            lon: gps.longitude,
            speed: f64::from(gps.speed_kmh),
            course: gps.course,
            acc: *acc,
            mode: *upload_mode,
            reupload: *reupload,
            mileage: *mileage,
        },
        other => panic!("fleet vehicles send V3 positions only, got {other:?}"),
    }
}

/// Simulates vehicle `index` for `secs` seconds at the default 5 s interval, one 5 s tick at
/// a time like the live device loop.
fn run(index: usize, secs: u32) -> Vec<Report> {
    let mut sim = VehicleSim::new(index, SEED, 5, START).unwrap();
    let mut out = Vec::new();
    for _ in 0..secs / 5 {
        out.extend(sim.advance(5, false).iter().map(report));
    }
    out
}

fn index_of(behavior: Behavior) -> usize {
    VEHICLES
        .iter()
        .position(|v| v.behavior == behavior)
        .unwrap_or_else(|| panic!("no {behavior:?} vehicle"))
}

/// Rate (km/h per second) between consecutive reports.
fn rates(reports: &[Report]) -> Vec<f64> {
    reports
        .windows(2)
        .map(|w| {
            let dt = (w[1].t - w[0].t) as f64;
            assert!(dt >= 1.0, "reports at least 1 s apart: {:?}", w);
            (w[1].speed - w[0].speed) / dt
        })
        .collect()
}

/// Durations (s) of runs of consecutive reports matching `pred`.
fn runs(reports: &[Report], pred: impl Fn(&Report) -> bool) -> Vec<i64> {
    let mut out = Vec::new();
    let mut start: Option<i64> = None;
    let mut last = 0;
    for r in reports {
        if pred(r) {
            start.get_or_insert(r.t);
            last = r.t;
        } else if let Some(s) = start.take() {
            out.push(last - s);
        }
    }
    if let Some(s) = start {
        out.push(last - s);
    }
    out
}

fn haversine_km(a: &Report, b: &Report) -> f64 {
    let (lat1, lat2) = (a.lat.to_radians(), b.lat.to_radians());
    let dlat = lat2 - lat1;
    let dlon = (b.lon - a.lon).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * 6_371.0 * h.sqrt().asin()
}

fn luhn_valid(imei: &str) -> bool {
    let sum: u32 = imei
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0');
            if i % 2 == 1 {
                let d = d * 2;
                if d > 9 { d - 9 } else { d }
            } else {
                d
            }
        })
        .sum();
    sum % 10 == 0
}

// ------------------------------------------------------------------ catalog + CSV

#[test]
fn ten_vehicles_with_distinct_valid_imeis_matching_the_committed_csv() {
    assert_eq!(VEHICLES.len(), 10);
    let imeis: BTreeSet<&str> = VEHICLES.iter().map(|v| v.imei).collect();
    assert_eq!(imeis.len(), 10, "distinct IMEIs");
    for v in VEHICLES.iter() {
        assert!(
            v.imei.len() == 15 && v.imei.bytes().all(|b| b.is_ascii_digit()),
            "{}",
            v.imei
        );
        assert!(luhn_valid(v.imei), "Luhn check digit of {}", v.imei);
        gt06::Imei::new(v.imei).unwrap();
    }

    let csv = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/fleet.csv"))
        .expect("crates/simulator/fleet.csv is committed");
    let mut lines = csv.lines();
    assert_eq!(
        lines.next(),
        Some("imei,name,plate,sim_phone,operator"),
        "header of deploy/register-devices.sh"
    );
    let rows: Vec<Vec<&str>> = lines
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.split(',').collect())
        .collect();
    assert_eq!(rows.len(), 10);
    for (row, v) in rows.iter().zip(VEHICLES.iter()) {
        assert_eq!(row.len(), 5, "{row:?}");
        assert_eq!(row[0], v.imei);
        assert_eq!(row[1], v.name);
        assert_eq!(row[2], v.plate);
        assert!(!v.name.is_empty());
    }
}

#[test]
fn one_behavior_per_vehicle_as_designed() {
    let mut count: HashMap<Behavior, usize> = HashMap::new();
    for v in VEHICLES.iter() {
        *count.entry(v.behavior).or_default() += 1;
    }
    assert_eq!(count.get(&Behavior::Commuter), Some(&2));
    for b in [
        Behavior::Speeding,
        Behavior::Harsh,
        Behavior::Idle,
        Behavior::Delivery,
        Behavior::LongDriver,
        Behavior::Maintenance,
        Behavior::Offline,
        Behavior::Parked,
    ] {
        assert_eq!(count.get(&b), Some(&1), "{b:?}");
    }
}

// ------------------------------------------------------------------ geography, timing

#[test]
fn every_position_is_inside_santa_cruz() {
    for i in 0..VEHICLES.len() {
        let reports = run(i, HOUR);
        assert!(
            reports.len() >= 700,
            "vehicle {i}: {} reports",
            reports.len()
        );
        for r in &reports {
            assert!(
                (LAT_MIN..=LAT_MAX).contains(&r.lat) && (LON_MIN..=LON_MAX).contains(&r.lon),
                "vehicle {i} outside Santa Cruz: {r:?}"
            );
        }
    }
}

#[test]
fn fleet_reports_every_5_seconds_by_default_and_is_deterministic() {
    assert_eq!(Scenario::Fleet.default_interval(), Duration::from_secs(5));
    let a = run(0, 600);
    let b = run(0, 600);
    assert_eq!(
        format!("{a:?}"),
        format!("{b:?}"),
        "same seed, same reports"
    );
    // A report in every 5 s slot; interval reports on the 5 s grid, extra reports between.
    assert!(
        a.iter()
            .filter(|r| r.mode == UploadMode::Interval)
            .all(|r| (r.t - START) % 5 == 0)
    );
    assert!(a.windows(2).all(|w| (1..=5).contains(&(w[1].t - w[0].t))));
    assert_eq!(a.first().unwrap().t, START + 5);
}

#[test]
fn existing_scenarios_keep_their_defaults() {
    assert_eq!(Scenario::Normal.default_interval(), Duration::from_secs(10));
    assert_eq!(Scenario::Alarms.default_interval(), Duration::from_secs(10));
    assert_eq!(
        Scenario::Offline.default_interval(),
        Duration::from_secs(10)
    );
    let cfg = SimConfig::default();
    assert_eq!(cfg.scenario, Scenario::Normal);
    assert_eq!(cfg.interval, Duration::from_secs(10));
    assert_eq!(cfg.route, Route::la_paz());
    let start = cfg.route.position_at(0.0);
    assert!((-16.6..-16.4).contains(&start.latitude) && (-68.2..-68.0).contains(&start.longitude));
}

#[test]
fn cli_help_documents_the_fleet_scenario_and_its_interval() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_c902-sim"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(out.status.success());
    let help = String::from_utf8(out.stdout).unwrap();
    assert!(help.contains("fleet"), "{help}");
    assert!(help.contains("5 for fleet"), "{help}");
}

// ------------------------------------------------------------------ behaviors

#[test]
fn normal_vehicles_change_speed_at_realistic_rates() {
    for (i, v) in VEHICLES.iter().enumerate() {
        if v.behavior == Behavior::Harsh {
            continue;
        }
        let reports = run(i, HOUR);
        let worst = rates(&reports)
            .into_iter()
            .fold(0.0, |m: f64, r| m.max(r.abs()));
        assert!(worst <= 7.0, "{:?} changes {worst} km/h/s", v.behavior);
        if v.behavior != Behavior::Speeding {
            let max = reports.iter().map(|r| r.speed).fold(0.0, f64::max);
            assert!(max <= 70.0, "{:?} reaches {max} km/h", v.behavior);
        }
    }
}

#[test]
fn speeding_vehicle_exceeds_80_kmh() {
    let reports = run(index_of(Behavior::Speeding), HOUR);
    let fast = reports.iter().filter(|r| r.speed > 80.0).count();
    assert!(fast >= 10, "{fast} reports above 80 km/h");
}

#[test]
fn harsh_vehicle_accelerates_and_brakes_above_the_thresholds() {
    let reports = run(index_of(Behavior::Harsh), HOUR);
    let r = rates(&reports);
    let accel = r.iter().filter(|x| **x >= 8.0).count();
    let brake = r.iter().filter(|x| **x <= -10.0).count();
    assert!(accel >= 5, "{accel} harsh accelerations; rates {r:?}");
    assert!(brake >= 5, "{brake} harsh brakings; rates {r:?}");
    assert!(
        reports
            .windows(2)
            .all(|w| (1..=30).contains(&(w[1].t - w[0].t)))
    );
}

#[test]
fn idle_vehicle_keeps_acc_on_at_zero_speed_for_more_than_5_minutes() {
    let reports = run(index_of(Behavior::Idle), HOUR);
    let idle = runs(&reports, |r| r.acc && r.speed == 0.0);
    assert!(idle.iter().any(|d| *d > 300), "idle runs {idle:?}");
}

#[test]
fn delivery_vehicle_makes_frequent_stops_longer_than_3_minutes() {
    let reports = run(index_of(Behavior::Delivery), HOUR);
    let stops = runs(&reports, |r| r.speed == 0.0);
    let long = stops.iter().filter(|d| **d > 180).count();
    assert!(long >= 3, "stops {stops:?}");
    assert!(reports.iter().any(|r| !r.acc), "ACC off while delivering");
}

#[test]
fn long_driver_never_stops_for_3_minutes_in_4_and_a_half_hours() {
    let reports = run(index_of(Behavior::LongDriver), 4 * HOUR + HOUR / 2);
    assert!(reports.iter().all(|r| r.acc));
    let stops = runs(&reports, |r| r.speed == 0.0);
    assert!(stops.iter().all(|d| *d < 150), "stops {stops:?}");
    let first = reports.first().unwrap();
    let last = reports.last().unwrap();
    assert!(last.mileage - first.mileage > 100, "keeps driving");
}

#[test]
fn maintenance_vehicle_crosses_5000_km() {
    let reports = run(index_of(Behavior::Maintenance), HOUR);
    let first = reports.first().unwrap().mileage;
    let last = reports.last().unwrap().mileage;
    assert!((4_990..5_000).contains(&first), "starts at {first} km");
    assert!(last >= 5_000, "ends at {last} km");
}

#[test]
fn offline_vehicle_buffers_points_and_reuploads_them() {
    let mut sim = VehicleSim::new(index_of(Behavior::Offline), SEED, 5, START).unwrap();
    let mut coverage = Vec::new();
    let mut reports = Vec::new();
    for _ in 0..HOUR / 5 {
        reports.extend(sim.advance(5, false).iter().map(report));
        coverage.push(sim.in_coverage());
    }
    assert!(coverage.contains(&false) && coverage.contains(&true));
    let buffered = reports.iter().filter(|r| r.reupload).count();
    let live = reports.iter().filter(|r| !r.reupload).count();
    assert!(
        buffered >= 20 && live >= 100,
        "buffered {buffered}, live {live}"
    );
    // Every other vehicle stays in coverage.
    for (i, v) in VEHICLES.iter().enumerate() {
        if v.behavior != Behavior::Offline {
            assert!(run(i, 900).iter().all(|r| !r.reupload), "{:?}", v.behavior);
        }
    }
}

#[test]
fn parked_vehicle_stays_put_with_acc_off() {
    let reports = run(index_of(Behavior::Parked), HOUR);
    let first = reports.first().unwrap();
    assert!(reports.iter().all(|r| !r.acc && r.speed == 0.0));
    assert!(
        reports
            .iter()
            .all(|r| r.lat == first.lat && r.lon == first.lon && r.mileage == first.mileage)
    );
}

#[test]
fn mileage_accumulates_from_distance() {
    for (i, v) in VEHICLES.iter().enumerate() {
        let reports = run(i, HOUR);
        assert!(
            reports.windows(2).all(|w| w[0].mileage <= w[1].mileage),
            "{:?} odometer never goes back",
            v.behavior
        );
        if v.behavior == Behavior::Parked {
            continue;
        }
        let km: f64 = reports.windows(2).map(|w| haversine_km(&w[0], &w[1])).sum();
        let odo = f64::from(reports.last().unwrap().mileage - reports.first().unwrap().mileage);
        assert!(km > 5.0, "{:?} drove {km} km", v.behavior);
        assert!(
            (odo - km).abs() <= 1.0 + km * 0.03,
            "{:?}: odometer {odo} km, travelled {km} km",
            v.behavior
        );
    }
}

#[test]
fn upload_modes_interval_heading_change_and_acc_change_appear() {
    let mut modes = BTreeSet::new();
    for i in 0..VEHICLES.len() {
        let reports = run(i, HOUR);
        for w in reports.windows(2) {
            let r = w[1];
            match r.mode {
                UploadMode::HeadingChange => {
                    let diff = (i32::from(r.course) - i32::from(w[0].course)).rem_euclid(360);
                    assert!(diff.min(360 - diff) >= 30, "heading report turns {diff}°");
                    assert!(r.speed > 0.0, "heading reports only while moving");
                }
                UploadMode::AccChange => assert_ne!(r.acc, w[0].acc, "ACC report flips ACC"),
                _ => {}
            }
        }
        modes.extend(reports.iter().map(|r| u8::from(r.mode)));
    }
    assert_eq!(modes, BTreeSet::from([0, 2, 3]));
}

// ------------------------------------------------------------------ real-street routes
// realistic-tracking L5: loops generated once from OpenStreetMap road geometry.

const KM_PER_DEG_LAT: f64 = 111.2;

/// Local metres east / north of `origin` (equirectangular, exact enough within a city).
fn local_m(origin: (f64, f64), p: (f64, f64)) -> (f64, f64) {
    let x = (p.1 - origin.1) * KM_PER_DEG_LAT * 1000.0 * origin.0.to_radians().cos();
    let y = (p.0 - origin.0) * KM_PER_DEG_LAT * 1000.0;
    (x, y)
}

fn dist_m(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (x, y) = local_m(a, b);
    x.hypot(y)
}

/// Distance (m) from `p` to segment `a`-`b`, and where along the segment (0..=1).
fn to_segment_m(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (bx, by) = local_m(a, b);
    let (px, py) = local_m(a, p);
    let len2 = bx * bx + by * by;
    let t = if len2 > 0.0 {
        ((px * bx + py * by) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((px - t * bx).hypot(py - t * by), t)
}

/// Closed-loop segments of a route: `(start, end)` including the last back to the first.
fn segments(points: &[(f64, f64)]) -> Vec<((f64, f64), (f64, f64))> {
    (0..points.len())
        .map(|i| (points[i], points[(i + 1) % points.len()]))
        .collect()
}

/// Distance (m) from `p` to the polyline and the distance along the loop of its projection.
fn project(points: &[(f64, f64)], p: (f64, f64)) -> (f64, f64) {
    let mut along = 0.0;
    let mut best = (f64::MAX, 0.0);
    for (a, b) in segments(points) {
        let len = dist_m(a, b);
        let (d, t) = to_segment_m(p, a, b);
        if d < best.0 {
            best = (d, along + t * len);
        }
        along += len;
    }
    best
}

/// Point at `s` metres along the loop (wraps around).
fn point_at(points: &[(f64, f64)], s: f64) -> (f64, f64) {
    let total: f64 = segments(points).iter().map(|(a, b)| dist_m(*a, *b)).sum();
    let mut s = s.rem_euclid(total);
    for (a, b) in segments(points) {
        let len = dist_m(a, b);
        if s <= len && len > 0.0 {
            let t = s / len;
            return (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        }
        s -= len;
    }
    points[0]
}

fn heading_deg(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (x, y) = local_m(a, b);
    x.atan2(y).to_degrees().rem_euclid(360.0)
}

/// Heading change (degrees, 0..=180) of the road between 20 m before and 20 m after `s`.
fn road_turn_deg(points: &[(f64, f64)], s: f64) -> f64 {
    let (before, here, after) = (
        point_at(points, s - 20.0),
        point_at(points, s),
        point_at(points, s + 20.0),
    );
    let diff = (heading_deg(here, after) - heading_deg(before, here)).rem_euclid(360.0);
    diff.min(360.0 - diff)
}

#[test]
fn every_fleet_route_is_a_closed_loop_of_points_at_most_30_m_apart() {
    for (i, v) in VEHICLES.iter().enumerate() {
        let route = fleet::route(i).unwrap();
        let points = route.points();
        assert!(points.len() >= 40, "{}: {} points", v.name, points.len());
        for (k, (a, b)) in segments(points).into_iter().enumerate() {
            let d = dist_m(a, b);
            assert!(
                (0.5..=30.5).contains(&d),
                "{}: segment {k} of {} is {d:.1} m ({a:?} -> {b:?}); the last one closes the loop",
                v.name,
                points.len()
            );
        }
    }
}

#[test]
fn every_fleet_route_point_is_inside_santa_cruz() {
    for (i, v) in VEHICLES.iter().enumerate() {
        for p in fleet::route(i).unwrap().points() {
            assert!(
                (LAT_MIN..=LAT_MAX).contains(&p.0) && (LON_MIN..=LON_MAX).contains(&p.1),
                "{}: {p:?} outside Santa Cruz",
                v.name
            );
        }
    }
}

#[test]
fn fleet_vehicles_drive_on_the_stored_road_polyline() {
    for (i, v) in VEHICLES.iter().enumerate() {
        let route = fleet::route(i).unwrap();
        let points = route.points();
        let longest = segments(points)
            .iter()
            .map(|(a, b)| dist_m(*a, *b))
            .fold(0.0, f64::max);
        assert!(
            longest <= 30.5,
            "{}: road segment of {longest:.1} m",
            v.name
        );
        for r in run(i, HOUR / 2) {
            let (off, _) = project(points, (r.lat, r.lon));
            assert!(off <= 3.0, "{}: {r:?} is {off:.1} m off the road", v.name);
        }
    }
}

#[test]
fn fleet_routes_carry_the_openstreetmap_attribution() {
    const ODBL: &str = "© OpenStreetMap contributors, ODbL";
    let data = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/santa_cruz_routes.rs"
    ))
    .expect("generated route data is committed in crates/simulator/src");
    assert!(data.contains(ODBL), "attribution next to the route data");
    let readme = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md"))
        .expect("README.md");
    let section = readme
        .split("## Optional: simulate 10 vehicles locally")
        .nth(1)
        .and_then(|s| s.split("\n## ").next())
        .expect("README simulator section");
    assert!(
        section.contains(ODBL),
        "attribution in the README simulator section"
    );
}

#[test]
fn fleet_vehicles_slow_down_on_real_turns_only() {
    let mut at_turns = 0;
    for (i, v) in VEHICLES.iter().enumerate() {
        if v.behavior == Behavior::Parked {
            continue;
        }
        let route = fleet::route(i).unwrap();
        let points = route.points();
        let reports = run(i, HOUR);
        for r in &reports {
            let (_, s) = project(points, (r.lat, r.lon));
            let turn = road_turn_deg(points, s);
            if turn >= 45.0 {
                at_turns += 1;
                assert!(
                    r.speed <= 40.0,
                    "{}: {} km/h through a {turn:.0}° turn: {r:?}",
                    v.name,
                    r.speed
                );
            }
        }
        // Small bends of the road do not slow the ring drivers down: most of the time they
        // drive near their cruise speed.
        if matches!(v.behavior, Behavior::Commuter | Behavior::LongDriver) {
            let moving: Vec<&Report> = reports.iter().filter(|r| r.speed > 0.0).collect();
            let cruising = moving.iter().filter(|r| r.speed >= 35.0).count();
            assert!(
                cruising * 2 >= moving.len(),
                "{}: {cruising} of {} moving reports at 35 km/h or more",
                v.name,
                moving.len()
            );
        }
    }
    assert!(at_turns >= 20, "{at_turns} reports at real turns");
}

// ------------------------------------------------------------------ live TCP run

/// Accepts every device connection, ACKs login and heartbeats, forwards `(imei, packet)`.
async fn ack_server(listener: TcpListener, tx: mpsc::UnboundedSender<(String, Packet)>) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut decoder = FrameDecoder::new();
            let mut imei = String::new();
            let mut buf = [0u8; 1024];
            loop {
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                decoder.push(buf.get(..n).unwrap());
                while let Ok(Some(frame)) = decoder.next_frame() {
                    let packet = Packet::decode(&frame).expect("simulator packets decode");
                    if let Packet::Login { imei: i, .. } = &packet {
                        imei = i.as_str().to_string();
                    }
                    if matches!(packet, Packet::Login { .. } | Packet::Heartbeat { .. }) {
                        let _ = stream.write_all(&ack(frame.proto, frame.serial)).await;
                    }
                    let _ = tx.send((imei.clone(), packet));
                }
            }
        });
    }
}

#[tokio::test]
async fn fleet_scenario_connects_the_ten_vehicles_and_reuploads_after_a_gap() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let server = tokio::spawn(ack_server(listener, tx));
    let handles = spawn(SimConfig {
        host: "127.0.0.1".into(),
        port,
        scenario: Scenario::Fleet,
        // 1 simulated second per 5 ms tick: the offline gap arrives within seconds.
        interval: Duration::from_millis(5),
        heartbeat: Duration::from_secs(60),
        ack_timeout: Duration::from_millis(500),
        backoff_initial: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        ..SimConfig::default()
    })
    .unwrap();

    let offline_imei = VEHICLES[index_of(Behavior::Offline)].imei;
    let mut logins: HashMap<String, usize> = HashMap::new();
    let mut positions: BTreeSet<String> = BTreeSet::new();
    let mut reuploaded = 0;
    let found = timeout(Duration::from_secs(30), async {
        while let Some((imei, packet)) = rx.recv().await {
            match packet {
                Packet::Login { .. } => *logins.entry(imei).or_default() += 1,
                Packet::LocationV3 { gps, reupload, .. } => {
                    assert!(
                        (LAT_MIN..=LAT_MAX).contains(&gps.latitude)
                            && (LON_MIN..=LON_MAX).contains(&gps.longitude),
                        "{imei} outside Santa Cruz"
                    );
                    if reupload {
                        assert_eq!(imei, offline_imei, "only the offline vehicle buffers");
                        reuploaded += 1;
                    }
                    positions.insert(imei);
                }
                _ => {}
            }
            if positions.len() == 10 && reuploaded >= 5 {
                return;
            }
        }
    })
    .await;
    assert!(
        found.is_ok(),
        "positions from {positions:?}, {reuploaded} re-uploaded"
    );
    let csv_imeis: BTreeSet<String> = VEHICLES.iter().map(|v| v.imei.to_string()).collect();
    assert_eq!(positions, csv_imeis);
    assert!(
        logins.get(offline_imei).copied().unwrap_or(0) >= 2,
        "offline vehicle logs in again after the gap: {logins:?}"
    );
    for h in handles {
        h.abort();
    }
    server.abort();
}
