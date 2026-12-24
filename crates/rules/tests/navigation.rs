//! Navigation events of L4 (`odd/tasks/navigation-events.md`) through the public API of
//! the rules crate.

use chrono::{DateTime, TimeDelta, Utc};
use rules::{
    EventType, KeyedEvent, NavFix, NavigationConfig, NavigationTracker, Severity, TrackPoint,
    TripConfig, detect_trips_and_stops, haversine_m,
};
use serde_json::json;

const DEV: i64 = 7;

fn t0() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-11T15:00:00Z")
        .unwrap()
        .with_timezone(&Utc)
}

fn at(secs: i64) -> DateTime<Utc> {
    t0() + TimeDelta::seconds(secs)
}

fn fix(secs: i64, speed: f64) -> NavFix {
    NavFix {
        time: at(secs),
        lat: -17.78,
        lon: -63.18,
        speed_kmh: speed,
        acc: Some(true),
        mileage_km: None,
        reupload: false,
    }
}

fn run(fixes: &[NavFix], config: &NavigationConfig) -> Vec<KeyedEvent> {
    let mut tracker = NavigationTracker::new(DEV);
    fixes
        .iter()
        .flat_map(|f| tracker.update(f, config))
        .collect()
}

fn of(events: &[KeyedEvent], kind: EventType) -> Vec<KeyedEvent> {
    events
        .iter()
        .filter(|e| e.event.event_type == kind)
        .cloned()
        .collect()
}

fn defaults() -> NavigationConfig {
    NavigationConfig::default()
}

// ------------------------------------------------------------------ settings

#[test]
fn defaults_follow_l4_and_reports_keep_the_old_constants() {
    assert_eq!(
        defaults(),
        NavigationConfig {
            harsh_accel_kmh_per_s: 8,
            harsh_brake_kmh_per_s: 10,
            stop_speed_kmh: 3,
            min_stop_minutes: 3,
            idle_minutes: 5,
            continuous_driving_minutes: 240,
            maintenance_interval_km: 5000,
        }
    );
    // Default settings = the constants the reports used before (TripConfig::default()).
    assert_eq!(defaults().trip_config(), TripConfig::default());
    let custom = NavigationConfig {
        stop_speed_kmh: 10,
        min_stop_minutes: 15,
        ..defaults()
    };
    assert_eq!(
        custom.trip_config(),
        TripConfig {
            stop_speed_kmh: 10.0,
            min_stop_duration: TimeDelta::minutes(15),
            max_engine_gap: TimeDelta::minutes(15),
        }
    );
}

// ------------------------------------------------------------------ harsh driving

#[test]
fn harsh_acceleration_at_or_above_the_threshold() {
    let events = run(&[fix(0, 20.0), fix(2, 36.0)], &defaults());
    let harsh = of(&events, EventType::HarshAcceleration);
    assert_eq!(harsh.len(), 1, "{events:?}");
    assert_eq!(
        serde_json::to_value(&harsh[0].event).unwrap(),
        json!({
            "device_id": DEV, "time": "2026-12-11T15:00:02Z", "type": "harsh_acceleration",
            "severity": "warning", "lat": -17.78, "lon": -63.18,
            "details": {"source": "computed", "from_kmh": 20.0, "to_kmh": 36.0,
                        "rate_kmh_per_s": 8.0}
        })
    );
    assert_eq!(
        harsh[0].dedup_key,
        format!("{DEV}:harsh_acceleration:computed:{}", at(2).timestamp())
    );
    // 7.5 km/h per second is below the default 8.
    let below = run(&[fix(0, 20.0), fix(2, 35.0)], &defaults());
    assert!(
        of(&below, EventType::HarshAcceleration).is_empty(),
        "{below:?}"
    );
    // The threshold is configurable.
    let strict = NavigationConfig {
        harsh_accel_kmh_per_s: 20,
        ..defaults()
    };
    let none = run(&[fix(0, 20.0), fix(2, 36.0)], &strict);
    assert!(of(&none, EventType::HarshAcceleration).is_empty());
    let lax = NavigationConfig {
        harsh_accel_kmh_per_s: 1,
        ..defaults()
    };
    let one = run(&[fix(0, 20.0), fix(10, 30.0)], &lax);
    assert_eq!(of(&one, EventType::HarshAcceleration).len(), 1);
}

#[test]
fn harsh_braking_at_or_above_the_threshold() {
    let events = run(&[fix(0, 60.0), fix(2, 40.0)], &defaults());
    let harsh = of(&events, EventType::HarshBraking);
    assert_eq!(harsh.len(), 1, "{events:?}");
    assert_eq!(harsh[0].event.time, at(2));
    assert_eq!(harsh[0].event.severity, Severity::Warning);
    assert_eq!(
        harsh[0].event.details,
        json!({"source": "computed", "from_kmh": 60.0, "to_kmh": 40.0, "rate_kmh_per_s": 10.0})
    );
    assert!(of(&events, EventType::HarshAcceleration).is_empty());
    // 9 km/h per second is below the default 10.
    let below = run(&[fix(0, 60.0), fix(2, 42.0)], &defaults());
    assert!(of(&below, EventType::HarshBraking).is_empty(), "{below:?}");
    let custom = NavigationConfig {
        harsh_brake_kmh_per_s: 9,
        ..defaults()
    };
    assert_eq!(
        of(
            &run(&[fix(0, 60.0), fix(2, 42.0)], &custom),
            EventType::HarshBraking
        )
        .len(),
        1
    );
}

#[test]
fn harsh_driving_needs_fixes_1_to_30_seconds_apart() {
    let accel = |fixes: &[NavFix]| of(&run(fixes, &defaults()), EventType::HarshAcceleration);
    // Same second: no rate.
    assert!(accel(&[fix(0, 0.0), fix(0, 50.0)]).is_empty());
    // 1 s and 30 s apart are inside the window.
    assert_eq!(accel(&[fix(0, 0.0), fix(1, 8.0)]).len(), 1);
    let thirty = accel(&[fix(0, 0.0), fix(30, 240.0)]);
    assert_eq!(thirty.len(), 1);
    assert_eq!(thirty[0].event.details["rate_kmh_per_s"], 8.0);
    // 31 s apart: outside the window even though the rate is above the threshold.
    assert!(accel(&[fix(0, 0.0), fix(31, 255.0)]).is_empty());
}

#[test]
fn harsh_driving_only_between_real_time_fixes() {
    let re = |f: NavFix| NavFix {
        reupload: true,
        ..f
    };
    let accel = |fixes: &[NavFix]| of(&run(fixes, &defaults()), EventType::HarshAcceleration);
    assert!(accel(&[re(fix(0, 20.0)), fix(2, 60.0)]).is_empty());
    assert!(accel(&[fix(0, 20.0), re(fix(2, 60.0))]).is_empty());
    assert!(accel(&[re(fix(0, 20.0)), re(fix(2, 60.0))]).is_empty());
    assert_eq!(accel(&[fix(0, 20.0), fix(2, 60.0)]).len(), 1);
}

#[test]
fn older_fixes_are_ignored() {
    let mut tracker = NavigationTracker::new(DEV);
    let cfg = defaults();
    tracker.update(&fix(10, 20.0), &cfg);
    let older = tracker.update(&fix(5, 80.0), &cfg);
    assert!(older.is_empty(), "{older:?}");
    // The reference is still the fix at 10 s.
    let next = tracker.update(&fix(12, 60.0), &cfg);
    assert_eq!(of(&next, EventType::HarshAcceleration).len(), 1, "{next:?}");
    assert_eq!(next[0].event.details["from_kmh"], 20.0);
}

// ------------------------------------------------------------------ trips

/// A fix every minute: `speeds[i]` at minute `i`, moving 0.01° east while above 3 km/h.
fn day(speeds: &[(f64, Option<bool>)]) -> Vec<NavFix> {
    let mut lon = -63.20;
    speeds
        .iter()
        .enumerate()
        .map(|(i, &(speed, acc))| {
            if i > 0 && speed > 3.0 {
                lon += 0.01;
            }
            NavFix {
                lon,
                acc,
                ..fix(i as i64 * 60, speed)
            }
        })
        .collect()
}

fn track(fixes: &[NavFix]) -> Vec<TrackPoint> {
    fixes
        .iter()
        .map(|f| TrackPoint {
            time: f.time,
            lat: f.lat,
            lon: f.lon,
            speed_kmh: f.speed_kmh,
            acc: f.acc,
            valid_fix: true,
            mileage_km: f.mileage_km,
        })
        .collect()
}

fn driving(minutes: usize) -> Vec<(f64, Option<bool>)> {
    vec![(40.0, Some(true)); minutes]
}

fn parked(minutes: usize) -> Vec<(f64, Option<bool>)> {
    vec![(0.0, Some(false)); minutes]
}

#[test]
fn trip_start_and_trip_end_follow_the_stop_thresholds() {
    // Drive 0-9, parked 10-19 (ACC off), drive 20-24.
    let speeds = [driving(10), parked(10), driving(5)].concat();
    let fixes = day(&speeds);
    let events = run(&fixes, &defaults());
    let starts = of(&events, EventType::TripStart);
    let ends = of(&events, EventType::TripEnd);
    assert_eq!(
        starts.iter().map(|e| e.event.time).collect::<Vec<_>>(),
        [at(0), at(20 * 60)],
        "{events:?}"
    );
    assert_eq!(ends.len(), 1, "{events:?}");
    let end = &ends[0];
    // Event time = when the stop began; position of the stop.
    assert_eq!(end.event.time, at(10 * 60));
    assert_eq!(
        (end.event.lat, end.event.lon),
        (Some(fixes[10].lat), Some(fixes[10].lon))
    );
    assert_eq!(end.event.severity, Severity::Info);
    let distance_m: f64 = fixes[..=10]
        .windows(2)
        .map(|w| haversine_m(w[0].lat, w[0].lon, w[1].lat, w[1].lon))
        .sum();
    let distance_km = (distance_m / 1000.0 * 1000.0).round() / 1000.0;
    assert_eq!(
        end.event.details,
        json!({"distance_km": distance_km, "duration_secs": 600})
    );
    assert_eq!(starts[0].event.severity, Severity::Info);
    assert_eq!(
        (starts[1].event.lat, starts[1].event.lon),
        (Some(fixes[20].lat), Some(fixes[20].lon))
    );
    // The reports detect the same trip with the same thresholds.
    let activity = detect_trips_and_stops(DEV, &track(&fixes), &defaults().trip_config());
    assert_eq!(activity.trips[0].start_time, starts[0].event.time);
    assert_eq!(activity.trips[0].end_time, end.event.time);
    assert_eq!(activity.trips[0].distance_km, distance_km);
    assert_eq!(activity.trips[1].start_time, starts[1].event.time);
}

#[test]
fn a_stop_shorter_than_min_stop_minutes_keeps_the_trip() {
    // 2-minute stop: below the default 3.
    let fixes = day(&[driving(5), parked(2), driving(5)].concat());
    let events = run(&fixes, &defaults());
    assert_eq!(of(&events, EventType::TripStart).len(), 1, "{events:?}");
    assert!(of(&events, EventType::TripEnd).is_empty(), "{events:?}");
    // With min_stop_minutes 1 the same stop ends the trip; the end is emitted on the
    // first moving fix after the stop (the stop lasted until then).
    let short = NavigationConfig {
        min_stop_minutes: 1,
        ..defaults()
    };
    let events = run(&fixes, &short);
    let ends = of(&events, EventType::TripEnd);
    assert_eq!(ends.len(), 1, "{events:?}");
    assert_eq!(ends[0].event.time, at(5 * 60));
    assert_eq!(ends[0].event.details["duration_secs"], 300);
    assert_eq!(
        of(&events, EventType::TripStart)
            .iter()
            .map(|e| e.event.time)
            .collect::<Vec<_>>(),
        [at(0), at(7 * 60)]
    );
}

#[test]
fn a_stop_is_at_or_below_stop_speed_kmh() {
    let cfg = NavigationConfig {
        stop_speed_kmh: 10,
        ..defaults()
    };
    // Crawling at exactly 10 km/h with ACC on for 4 minutes: stopped.
    let crawl = |speed: f64| day(&[driving(5), vec![(speed, Some(true)); 4], driving(2)].concat());
    let events = run(&crawl(10.0), &cfg);
    assert_eq!(of(&events, EventType::TripEnd).len(), 1, "{events:?}");
    assert_eq!(of(&events, EventType::TripStart).len(), 2, "{events:?}");
    // 11 km/h is above the threshold: still driving.
    let events = run(&crawl(11.0), &cfg);
    assert!(of(&events, EventType::TripEnd).is_empty(), "{events:?}");
    assert_eq!(of(&events, EventType::TripStart).len(), 1, "{events:?}");
}

// ------------------------------------------------------------------ idling

#[test]
fn idle_once_per_stop_with_acc_on() {
    // Drive 0-1, idle with ACC on 2-11, drive 12-13, idle again 14-20.
    let idling = |m| vec![(0.0, Some(true)); m];
    let fixes = day(&[driving(2), idling(10), driving(2), idling(7)].concat());
    let events = run(&fixes, &defaults());
    let idle = of(&events, EventType::Idle);
    assert_eq!(idle.len(), 2, "{events:?}");
    assert_eq!(
        serde_json::to_value(&idle[0].event).unwrap(),
        json!({
            "device_id": DEV, "time": "2026-12-11T15:02:00Z", "type": "idle",
            "severity": "warning", "lat": -17.78, "lon": fixes[2].lon,
            "details": {"duration_secs": 300}
        })
    );
    assert_eq!(idle[1].event.time, at(14 * 60));
    assert_ne!(idle[0].dedup_key, idle[1].dedup_key);

    // Parked with ACC off is not idling; 4 minutes of idling is below the default 5.
    let fixes = day(&[driving(2), parked(10), driving(1), idling(5)].concat());
    assert!(of(&run(&fixes, &defaults()), EventType::Idle).is_empty());
    // Configurable.
    let quick = NavigationConfig {
        idle_minutes: 1,
        ..defaults()
    };
    let fixes = day(&[driving(2), idling(2)].concat());
    let idle = of(&run(&fixes, &quick), EventType::Idle);
    assert_eq!(idle.len(), 1);
    assert_eq!(idle[0].event.details, json!({"duration_secs": 60}));
}

// ------------------------------------------------------------------ continuous driving

#[test]
fn continuous_driving_once_per_trip() {
    let cfg = NavigationConfig {
        continuous_driving_minutes: 15,
        ..defaults()
    };
    // A 2-minute stop does not reset the driving time; a 3-minute stop does.
    let fixes = day(&[driving(10), parked(2), driving(10), parked(3), driving(20)].concat());
    let events = run(&fixes, &cfg);
    let cont = of(&events, EventType::ContinuousDriving);
    assert_eq!(cont.len(), 2, "{events:?}");
    // First trip from minute 0: reached at minute 15.
    assert_eq!(
        serde_json::to_value(&cont[0].event).unwrap(),
        json!({
            "device_id": DEV, "time": "2026-12-11T15:15:00Z", "type": "continuous_driving",
            "severity": "warning", "lat": -17.78, "lon": fixes[15].lon,
            "details": {"duration_secs": 900}
        })
    );
    // Second trip starts at minute 25 (after the 3-minute stop): reached at minute 40.
    assert_eq!(cont[1].event.time, at(40 * 60));
    // Default 240 minutes: nothing in this 45-minute day.
    assert!(of(&run(&fixes, &defaults()), EventType::ContinuousDriving).is_empty());
}

// ------------------------------------------------------------------ maintenance

fn odometer(km: &[f64]) -> Vec<NavFix> {
    km.iter()
        .enumerate()
        .map(|(i, &k)| NavFix {
            mileage_km: Some(k),
            ..fix(i as i64 * 60, 50.0)
        })
        .collect()
}

#[test]
fn maintenance_due_when_the_odometer_crosses_a_multiple_of_the_interval() {
    let events = run(&odometer(&[4998.0, 4999.0, 5001.0, 5002.0]), &defaults());
    let due = of(&events, EventType::MaintenanceDue);
    assert_eq!(due.len(), 1, "{events:?}");
    assert_eq!(due[0].event.time, at(120));
    assert_eq!(due[0].event.severity, Severity::Warning);
    assert_eq!(
        due[0].event.details,
        json!({"odometer_km": 5001.0, "milestone_km": 5000})
    );
    assert_eq!(due[0].dedup_key, format!("{DEV}:maintenance_due:5000"));
    // Exactly on the multiple counts as crossing it; starting on it does not.
    let on = run(&odometer(&[9999.0, 10000.0, 10001.0]), &defaults());
    let due = of(&on, EventType::MaintenanceDue);
    assert_eq!(due.len(), 1, "{on:?}");
    assert_eq!(due[0].event.details["milestone_km"], 10000);
    assert!(
        of(
            &run(&odometer(&[5000.0, 5001.0]), &defaults()),
            EventType::MaintenanceDue
        )
        .is_empty()
    );
    // 0 disables the rule; other intervals are honoured.
    let off = NavigationConfig {
        maintenance_interval_km: 0,
        ..defaults()
    };
    assert!(
        of(
            &run(&odometer(&[4999.0, 5001.0]), &off),
            EventType::MaintenanceDue
        )
        .is_empty()
    );
    let every_100 = NavigationConfig {
        maintenance_interval_km: 100,
        ..defaults()
    };
    let due = of(
        &run(&odometer(&[150.0, 199.0, 201.0, 299.0, 305.0]), &every_100),
        EventType::MaintenanceDue,
    );
    assert_eq!(
        due.iter()
            .map(|e| e.event.details["milestone_km"].clone())
            .collect::<Vec<_>>(),
        [json!(200), json!(300)]
    );
}

// ------------------------------------------------------------------ idempotency

#[test]
fn the_same_fixes_give_the_same_events_and_keys() {
    let speeds = [
        driving(3),
        vec![(0.0, Some(true)); 8],
        driving(2),
        parked(4),
        driving(3),
    ]
    .concat();
    let mut fixes = day(&speeds);
    for (i, f) in fixes.iter_mut().enumerate() {
        f.mileage_km = Some(4999.0 + i as f64 * 0.1);
    }
    let a = run(&fixes, &defaults());
    let b = run(&fixes, &defaults());
    assert_eq!(a, b);
    let kinds: Vec<EventType> = a.iter().map(|e| e.event.event_type).collect();
    for kind in [
        EventType::TripStart,
        EventType::Idle,
        EventType::TripEnd,
        EventType::MaintenanceDue,
    ] {
        assert!(kinds.contains(&kind), "{kind}: {kinds:?}");
    }
    let mut keys: Vec<&str> = a.iter().map(|e| e.dedup_key.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), a.len(), "one key per event");
    // A repeated fix (duplicate packet) adds nothing.
    let mut tracker = NavigationTracker::new(DEV);
    let cfg = defaults();
    let mut out = Vec::new();
    for f in &fixes {
        out.extend(tracker.update(f, &cfg));
        assert!(tracker.update(f, &cfg).is_empty(), "duplicate of {f:?}");
    }
    assert_eq!(out, a);
}
