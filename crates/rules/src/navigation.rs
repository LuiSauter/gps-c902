//! Navigation events computed from speed, distance, ACC and odometer (L4 of
//! `odd/tasks/navigation-events.md`): harsh acceleration / braking, trip start / end,
//! idling, continuous driving and maintenance by km. Thresholds come from the fleet-wide
//! settings ([`NavigationConfig`]); the same stop thresholds drive the trip and stop
//! reports ([`NavigationConfig::trip_config`]).

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::DeviceId;
use crate::events::{EventType, NewEvent};
use crate::geodesy::{haversine_m, is_valid_coordinate};
use crate::trips::TripConfig;

/// Fleet-wide thresholds (the `settings` row).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavigationConfig {
    /// Harsh acceleration threshold, km/h per second (1-50, default 8).
    pub harsh_accel_kmh_per_s: u32,
    /// Harsh braking threshold, km/h per second (1-50, default 10).
    pub harsh_brake_kmh_per_s: u32,
    /// At or below this speed the vehicle is stopped (0-20, default 3).
    pub stop_speed_kmh: u32,
    /// A stop this long ends a trip (1-120, default 3).
    pub min_stop_minutes: u32,
    /// Idling with ACC on this long emits `idle` (1-240, default 5).
    pub idle_minutes: u32,
    /// Driving this long without a stop emits `continuous_driving` (15-720, default 240).
    pub continuous_driving_minutes: u32,
    /// Maintenance every this many km of odometer (0-100000, 0 disables, default 5000).
    pub maintenance_interval_km: u32,
}

impl Default for NavigationConfig {
    fn default() -> Self {
        Self {
            harsh_accel_kmh_per_s: 8,
            harsh_brake_kmh_per_s: 10,
            stop_speed_kmh: 3,
            min_stop_minutes: 3,
            idle_minutes: 5,
            continuous_driving_minutes: 240,
            maintenance_interval_km: 5000,
        }
    }
}

impl NavigationConfig {
    /// The trip and stop detection thresholds of the reports: `stop_speed_kmh` and
    /// `min_stop_minutes` replace the old constants (the defaults equal them).
    pub fn trip_config(&self) -> TripConfig {
        TripConfig {
            stop_speed_kmh: f64::from(self.stop_speed_kmh),
            min_stop_duration: TimeDelta::minutes(i64::from(self.min_stop_minutes)),
            ..TripConfig::default()
        }
    }

    fn min_stop(&self) -> TimeDelta {
        TimeDelta::minutes(i64::from(self.min_stop_minutes))
    }
}

/// One accepted GPS fix of a device.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NavFix {
    /// Device time.
    pub time: DateTime<Utc>,
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
    /// Speed in km/h.
    pub speed_kmh: f64,
    /// Ignition state, when the packet carries it.
    pub acc: Option<bool>,
    /// Device odometer in km, when reported.
    pub mileage_km: Option<f64>,
    /// Buffered point re-uploaded after a coverage gap.
    pub reupload: bool,
}

/// A computed event with its stable de-duplication key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyedEvent {
    /// The event.
    pub event: NewEvent,
    /// Same fixes, same key: replays and re-uploads never store it twice.
    pub dedup_key: String,
}

/// Shortest and longest time between two fixes that give a harsh-driving rate.
const HARSH_MIN_GAP: TimeDelta = TimeDelta::seconds(1);
const HARSH_MAX_GAP: TimeDelta = TimeDelta::seconds(30);

#[derive(Debug, Clone, Copy)]
struct TripState {
    start: DateTime<Utc>,
    distance_m: f64,
    continuous_fired: bool,
}

#[derive(Debug, Clone, Copy)]
struct StopState {
    since: DateTime<Utc>,
    lat: f64,
    lon: f64,
    /// Trip distance up to the first fix of the stop.
    trip_distance_m: f64,
    /// Start of the current run of ACC-on fixes (time, lat, lon).
    idle_since: Option<(DateTime<Utc>, f64, f64)>,
    idle_fired: bool,
}

/// Navigation state of one device. Feed it the device's valid GPS fixes in device-time
/// order; older fixes are ignored.
///
/// - **Harsh driving:** between two consecutive real-time (not re-uploaded) fixes whose
///   device times are 1-30 s apart, rate = speed change / seconds; at or above
///   `harsh_accel_kmh_per_s` / `harsh_brake_kmh_per_s` it emits `harsh_acceleration` /
///   `harsh_braking` at the second fix, details `source`, `from_kmh`, `to_kmh`,
///   `rate_kmh_per_s`.
/// - **Stopped:** speed at or below `stop_speed_kmh`, or ACC off. A stop that lasts
///   `min_stop_minutes` (from its first fix to the current fix, or to the first moving
///   fix after it) ends the trip: `trip_end` dated when the stop began, details
///   `distance_km`, `duration_secs`. The next moving fix emits `trip_start`; so does the
///   first moving fix of a device without a trip in progress.
/// - **Idle:** once per stop, ACC on and stopped for `idle_minutes`, dated when idling
///   began, details `duration_secs` at emission.
/// - **Continuous driving:** once per trip, when a moving fix is `continuous_driving_minutes`
///   after the trip start (shorter stops do not reset it), details `duration_secs`.
/// - **Maintenance:** when the odometer goes from below to at or above a multiple of
///   `maintenance_interval_km` (0 disables), details `odometer_km`, `milestone_km`.
#[derive(Debug, Clone)]
pub struct NavigationTracker {
    device_id: DeviceId,
    last: Option<NavFix>,
    last_mileage: Option<f64>,
    trip: Option<TripState>,
    stop: Option<StopState>,
}

fn usable(f: &NavFix) -> bool {
    is_valid_coordinate(f.lat, f.lon)
}

fn round_to(value: f64, decimals: i32) -> f64 {
    let scale = 10f64.powi(decimals);
    (value * scale).round() / scale
}

impl NavigationTracker {
    /// Empty state.
    pub fn new(device_id: DeviceId) -> Self {
        Self {
            device_id,
            last: None,
            last_mileage: None,
            trip: None,
            stop: None,
        }
    }

    fn keyed(
        &self,
        event_type: EventType,
        time: DateTime<Utc>,
        (lat, lon): (f64, f64),
        details: serde_json::Value,
        key: String,
    ) -> KeyedEvent {
        KeyedEvent {
            event: NewEvent::new(self.device_id, time, event_type)
                .with_position(lat, lon)
                .with_details(details),
            dedup_key: format!("{}:{event_type}:{key}", self.device_id),
        }
    }

    /// Processes one fix with the thresholds in force.
    pub fn update(&mut self, fix: &NavFix, config: &NavigationConfig) -> Vec<KeyedEvent> {
        let mut out = Vec::new();
        if self.last.is_some_and(|last| fix.time < last.time) {
            return out;
        }
        self.harsh(fix, config, &mut out);
        if let (Some(trip), Some(last)) = (&mut self.trip, &self.last)
            && usable(last)
            && usable(fix)
        {
            trip.distance_m += haversine_m(last.lat, last.lon, fix.lat, fix.lon);
        }
        let speed = fix.speed_kmh;
        let stationary = fix.acc == Some(false) || !(speed > f64::from(config.stop_speed_kmh));
        if stationary {
            self.stationary(fix, config, &mut out);
        } else {
            self.moving(fix, config, &mut out);
        }
        self.maintenance(fix, config, &mut out);
        self.last = Some(*fix);
        out
    }

    fn harsh(&self, fix: &NavFix, config: &NavigationConfig, out: &mut Vec<KeyedEvent>) {
        let Some(prev) = self.last else { return };
        if prev.reupload || fix.reupload {
            return;
        }
        let gap = fix.time - prev.time;
        if !(HARSH_MIN_GAP..=HARSH_MAX_GAP).contains(&gap) {
            return;
        }
        let (from, to) = (prev.speed_kmh, fix.speed_kmh);
        if !from.is_finite() || !to.is_finite() {
            return;
        }
        let rate = (to - from) / gap.num_seconds() as f64;
        let kind = if rate >= f64::from(config.harsh_accel_kmh_per_s) {
            EventType::HarshAcceleration
        } else if -rate >= f64::from(config.harsh_brake_kmh_per_s) {
            EventType::HarshBraking
        } else {
            return;
        };
        out.push(self.keyed(
            kind,
            fix.time,
            (fix.lat, fix.lon),
            json!({
                "source": "computed",
                "from_kmh": from,
                "to_kmh": to,
                "rate_kmh_per_s": round_to(rate.abs(), 1),
            }),
            format!("computed:{}", fix.time.timestamp()),
        ));
    }

    /// Ends the trip when the open stop has lasted `min_stop_minutes` at `now`.
    fn end_trip_if_long_stop(
        &mut self,
        now: DateTime<Utc>,
        config: &NavigationConfig,
        out: &mut Vec<KeyedEvent>,
    ) {
        let Some(stop) = self.stop else { return };
        if now - stop.since < config.min_stop() {
            return;
        }
        let Some(trip) = self.trip.take() else { return };
        out.push(self.keyed(
            EventType::TripEnd,
            stop.since,
            (stop.lat, stop.lon),
            json!({
                "distance_km": round_to(stop.trip_distance_m / 1000.0, 3),
                "duration_secs": (stop.since - trip.start).num_seconds().max(0),
            }),
            stop.since.timestamp().to_string(),
        ));
    }

    fn stationary(&mut self, fix: &NavFix, config: &NavigationConfig, out: &mut Vec<KeyedEvent>) {
        let trip_distance_m = self.trip.map_or(0.0, |t| t.distance_m);
        let stop = self.stop.get_or_insert(StopState {
            since: fix.time,
            lat: fix.lat,
            lon: fix.lon,
            trip_distance_m,
            idle_since: None,
            idle_fired: false,
        });
        if fix.acc == Some(true) {
            let (since, lat, lon) = *stop.idle_since.get_or_insert((fix.time, fix.lat, fix.lon));
            let idle = fix.time - since;
            if !stop.idle_fired && idle >= TimeDelta::minutes(i64::from(config.idle_minutes)) {
                stop.idle_fired = true;
                out.push(self.keyed(
                    EventType::Idle,
                    since,
                    (lat, lon),
                    json!({"duration_secs": idle.num_seconds()}),
                    since.timestamp().to_string(),
                ));
            }
        } else {
            stop.idle_since = None;
        }
        self.end_trip_if_long_stop(fix.time, config, out);
    }

    fn moving(&mut self, fix: &NavFix, config: &NavigationConfig, out: &mut Vec<KeyedEvent>) {
        self.end_trip_if_long_stop(fix.time, config, out);
        self.stop = None;
        match &mut self.trip {
            None => {
                // The leg from the last stationary fix belongs to the new trip, as in
                // the reports.
                let distance_m = match self.last {
                    Some(last) if usable(&last) && usable(fix) => {
                        haversine_m(last.lat, last.lon, fix.lat, fix.lon)
                    }
                    _ => 0.0,
                };
                self.trip = Some(TripState {
                    start: fix.time,
                    distance_m,
                    continuous_fired: false,
                });
                out.push(self.keyed(
                    EventType::TripStart,
                    fix.time,
                    (fix.lat, fix.lon),
                    json!({}),
                    fix.time.timestamp().to_string(),
                ));
            }
            Some(trip) => {
                let driving = fix.time - trip.start;
                let limit = TimeDelta::minutes(i64::from(config.continuous_driving_minutes));
                if !trip.continuous_fired && driving >= limit {
                    trip.continuous_fired = true;
                    let start = trip.start;
                    out.push(self.keyed(
                        EventType::ContinuousDriving,
                        fix.time,
                        (fix.lat, fix.lon),
                        json!({"duration_secs": driving.num_seconds()}),
                        start.timestamp().to_string(),
                    ));
                }
            }
        }
    }

    fn maintenance(&mut self, fix: &NavFix, config: &NavigationConfig, out: &mut Vec<KeyedEvent>) {
        let Some(km) = fix.mileage_km.filter(|k| k.is_finite() && *k >= 0.0) else {
            return;
        };
        let previous = self.last_mileage.replace(km);
        let interval = f64::from(config.maintenance_interval_km);
        let Some(prev) = previous else { return };
        if interval <= 0.0 || km <= prev {
            return;
        }
        let (before, now) = ((prev / interval).floor(), (km / interval).floor());
        if now > before && now >= 1.0 {
            // At most 100000 * 2^32 km: exact in f64 and in u64.
            let milestone = (now * interval) as u64;
            out.push(self.keyed(
                EventType::MaintenanceDue,
                fix.time,
                (fix.lat, fix.lon),
                json!({"odometer_km": km, "milestone_km": milestone}),
                milestone.to_string(),
            ));
        }
    }
}
