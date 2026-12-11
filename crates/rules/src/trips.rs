//! Trips, stops, engine hours and odometer (F47), computed from stored positions.
//!
//! A point is **stationary** when ACC reports the ignition off, or when its speed is
//! below `stop_speed_kmh` (the only criterion when ACC is unknown). A maximal run of
//! stationary points is a **stop** when it lasts at least `min_stop_duration`, measured
//! from its first point to the first moving point after it (or its last point at the
//! end of the data). Everything between stops that contains a moving point is a **trip**.
//! The timeline is contiguous: a trip starts when the previous stop ends and ends when
//! the next stop starts.

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::DeviceId;
use crate::geodesy::{haversine_m, is_valid_coordinate};

/// One stored position (subset of the `Position` model).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TrackPoint {
    /// Device time.
    pub time: DateTime<Utc>,
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
    /// Speed in km/h.
    pub speed_kmh: f64,
    /// Ignition state, when the packet carries it (V3 `0x22`).
    #[serde(default)]
    pub acc: Option<bool>,
    /// GPS fix valid.
    pub valid_fix: bool,
    /// Device odometer in km, when reported (V3 `0x22`).
    #[serde(default)]
    pub mileage_km: Option<f64>,
}

/// Detection thresholds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TripConfig {
    /// Below this speed a point is stationary (default 3 km/h).
    pub stop_speed_kmh: f64,
    /// Minimum stop duration (default 3 min).
    pub min_stop_duration: TimeDelta,
    /// Engine-hours gaps longer than this are not counted (default 15 min).
    pub max_engine_gap: TimeDelta,
}

impl Default for TripConfig {
    fn default() -> Self {
        Self {
            stop_speed_kmh: 3.0,
            min_stop_duration: TimeDelta::minutes(3),
            max_engine_gap: TimeDelta::minutes(15),
        }
    }
}

/// A location with an optional address (`{"lat", "lon", "address"}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
    /// Reverse-geocoded address (filled by the server, F48).
    pub address: Option<String>,
}

/// A trip, as in the `Trip` model of `docs/api.md`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trip {
    /// Device.
    pub device_id: DeviceId,
    /// Start (end of the previous stop, or the first point).
    pub start_time: DateTime<Utc>,
    /// End (start of the next stop, or the last point).
    pub end_time: DateTime<Utc>,
    /// Departure place.
    pub start: Place,
    /// Arrival place.
    pub end: Place,
    /// Haversine distance over valid-fix points, km (3 decimals).
    pub distance_km: f64,
    /// `end_time - start_time`, seconds.
    pub duration_s: i64,
    /// Maximum reported speed, km/h.
    pub max_speed_kmh: f64,
    /// `distance_km / duration`, km/h (1 decimal).
    pub avg_speed_kmh: f64,
}

/// A stop, as in the `Stop` model of `docs/api.md`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    /// Device.
    pub device_id: DeviceId,
    /// First stationary point.
    pub start_time: DateTime<Utc>,
    /// First moving point after the stop (or the last point of the data).
    pub end_time: DateTime<Utc>,
    /// Latitude (first valid-fix point of the stop).
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
    /// Reverse-geocoded address (filled by the server, F48).
    pub address: Option<String>,
    /// `end_time - start_time`, seconds.
    pub duration_s: i64,
    /// ACC stayed on during the whole stop (idling). `false` when ACC is unknown.
    pub engine_on: bool,
}

/// Trips and stops of one device, in time order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    /// Trips.
    pub trips: Vec<Trip>,
    /// Stops.
    pub stops: Vec<Stop>,
}

/// Detects trips and stops. Points are sorted by device time first, so any input order
/// is accepted; never panics.
pub fn detect_trips_and_stops(
    device_id: DeviceId,
    points: &[TrackPoint],
    config: &TripConfig,
) -> Activity {
    let pts = sorted(points);
    let Some(first_point) = pts.first() else {
        return Activity::default();
    };
    let stationary: Vec<bool> = pts.iter().map(|p| is_stationary(p, config)).collect();

    // Qualified stops as (first index, last index, end time).
    let mut stops = Vec::new();
    let mut i = 0;
    while i < pts.len() {
        if stationary[i] {
            let first = i;
            while i + 1 < pts.len() && stationary[i + 1] {
                i += 1;
            }
            let end = pts.get(i + 1).unwrap_or(&pts[i]).time;
            if end - pts[first].time >= config.min_stop_duration {
                stops.push((first, i, end));
            }
        }
        i += 1;
    }

    let mut activity = Activity::default();
    let mut segment_start = (0, first_point.time);
    for &(first, last, end) in &stops {
        if let Some(trip) = make_trip(device_id, &pts, &stationary, segment_start, first) {
            activity.trips.push(trip);
        }
        activity.stops.push(make_stop(
            device_id,
            &pts[first..=last],
            pts[first].time,
            end,
        ));
        segment_start = (last, end);
    }
    if let Some(trip) = make_trip(device_id, &pts, &stationary, segment_start, pts.len() - 1) {
        activity.trips.push(trip);
    }
    activity
}

fn sorted(points: &[TrackPoint]) -> Vec<TrackPoint> {
    let mut pts = points.to_vec();
    pts.sort_by_key(|p| p.time);
    pts
}

fn is_stationary(p: &TrackPoint, config: &TripConfig) -> bool {
    p.acc == Some(false) || p.speed_kmh.is_nan() || p.speed_kmh < config.stop_speed_kmh
}

fn round_to(value: f64, decimals: i32) -> f64 {
    let scale = 10f64.powi(decimals);
    (value * scale).round() / scale
}

fn usable(p: &TrackPoint) -> bool {
    p.valid_fix && is_valid_coordinate(p.lat, p.lon)
}

/// Haversine km over consecutive usable points.
fn distance_km(points: &[TrackPoint]) -> f64 {
    let mut total_m = 0.0;
    let mut prev: Option<&TrackPoint> = None;
    for p in points.iter().filter(|p| usable(p)) {
        if let Some(q) = prev {
            total_m += haversine_m(q.lat, q.lon, p.lat, p.lon);
        }
        prev = Some(p);
    }
    total_m / 1000.0
}

/// The trip over `pts[start.0..=end]`, starting at `start.1`; `None` without a moving
/// point.
fn make_trip(
    device_id: DeviceId,
    pts: &[TrackPoint],
    stationary: &[bool],
    (from, start_time): (usize, DateTime<Utc>),
    to: usize,
) -> Option<Trip> {
    let segment = pts.get(from..=to)?;
    if !stationary.get(from..=to)?.iter().any(|s| !s) {
        return None;
    }
    let (first, last) = (segment.first()?, segment.last()?);
    let distance = distance_km(segment);
    let duration_s = (last.time - start_time).num_seconds().max(0);
    let avg = if duration_s > 0 {
        distance / (duration_s as f64 / 3600.0)
    } else {
        0.0
    };
    let max_speed = segment
        .iter()
        .map(|p| p.speed_kmh)
        .filter(|s| s.is_finite())
        .fold(0.0, f64::max);
    Some(Trip {
        device_id,
        start_time,
        end_time: last.time,
        start: Place {
            lat: first.lat,
            lon: first.lon,
            address: None,
        },
        end: Place {
            lat: last.lat,
            lon: last.lon,
            address: None,
        },
        distance_km: round_to(distance, 3),
        duration_s,
        max_speed_kmh: max_speed,
        avg_speed_kmh: round_to(avg, 1),
    })
}

fn make_stop(
    device_id: DeviceId,
    run: &[TrackPoint],
    start_time: DateTime<Utc>,
    end_time: DateTime<Utc>,
) -> Stop {
    let place = run.iter().find(|p| usable(p)).or(run.first());
    let mut acc = run.iter().filter_map(|p| p.acc).peekable();
    let engine_on = acc.peek().is_some() && acc.all(|on| on);
    Stop {
        device_id,
        start_time,
        end_time,
        lat: place.map_or(f64::NAN, |p| p.lat),
        lon: place.map_or(f64::NAN, |p| p.lon),
        address: None,
        duration_s: (end_time - start_time).num_seconds().max(0),
        engine_on,
    }
}

/// Engine seconds: sum of the intervals that start at a point with ACC on, skipping
/// intervals longer than `max_gap` (no data, not counted).
pub fn engine_seconds(points: &[TrackPoint], max_gap: TimeDelta) -> i64 {
    sorted(points)
        .windows(2)
        .filter(|w| w[0].acc == Some(true))
        .map(|w| w[1].time - w[0].time)
        .filter(|gap| *gap <= max_gap)
        .map(|gap| gap.num_seconds())
        .sum()
}

/// Idle seconds: total duration of the stops with the engine on.
pub fn idle_seconds(stops: &[Stop]) -> i64 {
    stops
        .iter()
        .filter(|s| s.engine_on)
        .map(|s| s.duration_s)
        .sum()
}

/// Distance from the device odometer: sum of the positive mileage increments between
/// consecutive points that report mileage (a counter reset is skipped). `None` with fewer
/// than two mileage readings.
pub fn odometer_km(points: &[TrackPoint]) -> Option<f64> {
    let readings: Vec<f64> = sorted(points)
        .iter()
        .filter_map(|p| p.mileage_km)
        .filter(|km| km.is_finite())
        .collect();
    if readings.len() < 2 {
        return None;
    }
    let total: f64 = readings
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|delta| *delta > 0.0)
        .sum();
    Some(round_to(total, 3))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn at(h: u32, m: u32) -> DateTime<Utc> {
        // Local La Paz time h:m on 2026-12-11 is UTC h+4.
        DateTime::parse_from_rfc3339(&format!("2026-12-11T{:02}:{:02}:00Z", h + 4, m))
            .unwrap()
            .with_timezone(&Utc)
    }

    fn p(time: DateTime<Utc>, lon: f64, speed: f64, acc: Option<bool>) -> TrackPoint {
        TrackPoint {
            time,
            lat: -16.5,
            lon,
            speed_kmh: speed,
            acc,
            valid_fix: true,
            mileage_km: None,
        }
    }

    /// Synthetic day (local time): drive 08:00–08:30 east, park 08:30–12:00, drive back
    /// 12:00–12:39. `with_acc` adds ACC and GPS drift while parked, plus a one-minute
    /// red light with ACC on at 08:10.
    pub(crate) fn synthetic_day(with_acc: bool) -> Vec<TrackPoint> {
        let acc = |on: bool| if with_acc { Some(on) } else { None };
        let mut pts = Vec::new();
        let mut lon = -68.20;
        for m in 0..30 {
            let speed = if with_acc && m == 10 { 0.0 } else { 60.0 };
            pts.push(p(at(8, m), lon, speed, acc(true)));
            lon += 0.01;
        }
        // Parked at lon -67.90: every 5 min, ACC off (drift 5 km/h) or speed 0.
        let mut t = at(8, 30);
        while t < at(12, 0) {
            pts.push(p(t, -67.90, if with_acc { 5.0 } else { 0.0 }, acc(false)));
            t += TimeDelta::minutes(5);
        }
        let mut lon = -67.91;
        for m in 0..40 {
            pts.push(p(at(12, m), lon, 50.0, acc(true)));
            lon -= 0.005;
        }
        pts
    }

    fn check_day(activity: &Activity) {
        assert_eq!(activity.trips.len(), 2, "{activity:#?}");
        assert_eq!(activity.stops.len(), 1, "{activity:#?}");
        let (t1, s, t2) = (&activity.trips[0], &activity.stops[0], &activity.trips[1]);

        assert_eq!((t1.start_time, t1.end_time), (at(8, 0), at(8, 30)));
        assert_eq!(t1.duration_s, 1800);
        assert_eq!((t1.start.lat, t1.start.lon), (-16.5, -68.20));
        assert_eq!((t1.end.lat, t1.end.lon), (-16.5, -67.90));
        // 30 steps of 0.01° of longitude at 16.5° S ≈ 31.98 km.
        assert!((t1.distance_km - 31.98).abs() < 0.05, "{}", t1.distance_km);
        assert_eq!(t1.max_speed_kmh, 60.0);
        assert!(
            (t1.avg_speed_kmh - 64.0).abs() < 0.1,
            "{}",
            t1.avg_speed_kmh
        );

        assert_eq!((s.start_time, s.end_time), (at(8, 30), at(12, 0)));
        assert_eq!(s.duration_s, 3 * 3600 + 1800);
        assert_eq!((s.lat, s.lon), (-16.5, -67.90));
        assert!(!s.engine_on);
        assert_eq!(s.address, None);

        assert_eq!((t2.start_time, t2.end_time), (at(12, 0), at(12, 39)));
        assert_eq!(t2.duration_s, 39 * 60);
        assert_eq!((t2.start.lat, t2.start.lon), (-16.5, -67.90));
        assert_eq!(t2.max_speed_kmh, 50.0);
        assert!(
            t2.distance_km > 20.0 && t2.distance_km < 22.0,
            "{}",
            t2.distance_km
        );
    }

    #[test]
    fn synthetic_day_speed_based() {
        let a = detect_trips_and_stops(7, &synthetic_day(false), &TripConfig::default());
        check_day(&a);
        assert!(a.trips.iter().all(|t| t.device_id == 7));
    }

    #[test]
    fn synthetic_day_acc_based_ignores_drift_and_red_light() {
        let a = detect_trips_and_stops(7, &synthetic_day(true), &TripConfig::default());
        check_day(&a);
    }

    #[test]
    fn unordered_input_gives_the_same_result() {
        let mut pts = synthetic_day(false);
        pts.reverse();
        let a = detect_trips_and_stops(7, &pts, &TripConfig::default());
        check_day(&a);
    }

    #[test]
    fn idle_stop_with_engine_on() {
        let mut pts = vec![
            p(at(8, 0), -68.20, 40.0, Some(true)),
            p(at(8, 1), -68.19, 40.0, Some(true)),
        ];
        for m in 2..8 {
            pts.push(p(at(8, m), -68.18, 0.0, Some(true)));
        }
        pts.push(p(at(8, 8), -68.17, 40.0, Some(true)));
        pts.push(p(at(8, 9), -68.16, 40.0, Some(true)));
        let a = detect_trips_and_stops(1, &pts, &TripConfig::default());
        assert_eq!(a.stops.len(), 1);
        assert!(a.stops[0].engine_on);
        assert_eq!(a.stops[0].duration_s, 6 * 60);
        assert_eq!(idle_seconds(&a.stops), 360);
        assert_eq!(a.trips.len(), 2);
    }

    #[test]
    fn short_stop_is_part_of_the_trip_and_custom_threshold() {
        let mut pts = vec![p(at(8, 0), -68.20, 40.0, None)];
        pts.push(p(at(8, 1), -68.19, 1.0, None));
        pts.push(p(at(8, 2), -68.19, 1.0, None));
        pts.push(p(at(8, 3), -68.18, 40.0, None));
        let a = detect_trips_and_stops(1, &pts, &TripConfig::default());
        assert_eq!((a.trips.len(), a.stops.len()), (1, 0));
        let cfg = TripConfig {
            min_stop_duration: TimeDelta::minutes(2),
            ..Default::default()
        };
        let a = detect_trips_and_stops(1, &pts, &cfg);
        assert_eq!((a.trips.len(), a.stops.len()), (2, 1));
        assert_eq!(a.stops[0].duration_s, 120);
    }

    #[test]
    fn invalid_fixes_do_not_add_distance_and_empty_input() {
        let mut pts = vec![
            p(at(8, 0), -68.20, 40.0, None),
            p(at(8, 1), -68.19, 40.0, None),
        ];
        pts.push(TrackPoint {
            valid_fix: false,
            lon: 0.0,
            lat: 0.0,
            ..p(at(8, 2), 0.0, 40.0, None)
        });
        pts.push(p(at(8, 3), -68.18, 40.0, None));
        let a = detect_trips_and_stops(1, &pts, &TripConfig::default());
        assert_eq!(a.trips.len(), 1);
        let expected = haversine_m(-16.5, -68.20, -16.5, -68.18) / 1000.0;
        assert!((a.trips[0].distance_km - expected).abs() < 0.001);
        assert_eq!(
            detect_trips_and_stops(1, &[], &TripConfig::default()),
            Activity::default()
        );
        // Only stationary points: a stop, no trip.
        let parked: Vec<_> = (0..10)
            .map(|m| p(at(9, m), -68.1, 0.0, Some(false)))
            .collect();
        let a = detect_trips_and_stops(1, &parked, &TripConfig::default());
        assert_eq!((a.trips.len(), a.stops.len()), (0, 1));
    }

    #[test]
    fn engine_hours_with_gap() {
        let pts = vec![
            p(at(8, 0), -68.2, 0.0, Some(true)),
            p(at(8, 10), -68.2, 0.0, Some(true)),
            p(at(8, 20), -68.2, 0.0, Some(true)),
            // 40-minute gap without data: not counted.
            p(at(9, 0), -68.2, 0.0, Some(true)),
            p(at(9, 5), -68.2, 0.0, Some(true)),
            p(at(9, 10), -68.2, 0.0, Some(false)),
            p(at(9, 20), -68.2, 0.0, Some(false)),
            p(at(9, 25), -68.2, 0.0, None),
        ];
        assert_eq!(engine_seconds(&pts, TimeDelta::minutes(15)), 30 * 60);
        // Exactly the maximum gap still counts.
        let pts2 = vec![
            p(at(8, 0), -68.2, 0.0, Some(true)),
            p(at(8, 15), -68.2, 0.0, Some(true)),
        ];
        assert_eq!(engine_seconds(&pts2, TimeDelta::minutes(15)), 900);
        assert_eq!(engine_seconds(&[], TimeDelta::minutes(15)), 0);
    }

    #[test]
    fn odometer_from_mileage() {
        let m = |t, km: Option<f64>| TrackPoint {
            mileage_km: km,
            ..p(t, -68.2, 0.0, None)
        };
        let pts = vec![
            m(at(8, 0), Some(1000.0)),
            m(at(8, 1), None),
            m(at(8, 2), Some(1010.5)),
            m(at(8, 3), Some(0.0)), // counter reset
            m(at(8, 4), Some(2.0)),
        ];
        assert_eq!(odometer_km(&pts), Some(12.5));
        assert_eq!(odometer_km(&pts[..2]), None);
    }
}
