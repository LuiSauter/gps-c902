//! Property tests: the rules never panic on arbitrary input.

use chrono::{DateTime, TimeDelta, Utc};
use proptest::prelude::*;
use rules::{
    Geofence, GeofenceKind, GeofenceTracker, LatLon, TrackPoint, TripConfig,
    detect_trips_and_stops, engine_seconds, odometer_km, point_in_circle, point_in_ring, summarize,
};

fn base() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-11T00:00:00Z")
        .unwrap()
        .with_timezone(&Utc)
}

fn any_coord() -> impl Strategy<Value = f64> {
    prop_oneof![
        4 => -200.0f64..200.0,
        1 => any::<f64>(),
    ]
}

proptest! {
    #[test]
    fn geofence_containment_never_panics(
        ring in prop::collection::vec([any_coord(), any_coord()], 0..40),
        lat in any_coord(),
        lon in any_coord(),
        radius in any::<f64>(),
    ) {
        let _ = point_in_ring(&ring, lon, lat);
        let _ = point_in_circle(lat, lon, radius, lon, lat);
        let polygon = Geofence {
            id: 1,
            name: String::new(),
            kind: GeofenceKind::Polygon,
            coordinates: ring.clone(),
            center: None,
            radius_m: None,
            device_ids: vec![],
        };
        let circle = Geofence {
            id: 2,
            kind: GeofenceKind::Circle,
            center: Some(LatLon { lat, lon }),
            radius_m: Some(radius),
            ..polygon.clone()
        };
        let _ = polygon.validate();
        let _ = polygon.contains(lat, lon);
        let _ = circle.contains(lon, lat);
        let mut tracker = GeofenceTracker::new();
        let fences = [polygon, circle];
        let _ = tracker.update(1, base(), lat, lon, &fences);
        let _ = tracker.update(1, base(), lon, lat, &fences);
    }

    #[test]
    fn convex_square_contains_its_center(
        lon in -179.0f64..179.0,
        lat in -89.0f64..89.0,
        half in 0.0001f64..0.5,
    ) {
        let ring = [
            [lon - half, lat - half],
            [lon + half, lat - half],
            [lon + half, lat + half],
            [lon - half, lat + half],
        ];
        prop_assert!(point_in_ring(&ring, lon, lat));
        prop_assert!(!point_in_ring(&ring, lon + 2.0 * half, lat));
    }

    #[test]
    fn trip_detection_never_panics_on_ordered_input(
        raw in prop::collection::vec(
            (0i64..7200, any_coord(), any_coord(), prop_oneof![4 => 0.0f64..200.0, 1 => any::<f64>()],
             prop::option::of(any::<bool>()), any::<bool>(), prop::option::of(any::<f64>())),
            0..120,
        ),
        stop_speed in 0.0f64..20.0,
        min_stop_s in 0i64..1800,
    ) {
        let mut time = base();
        let points: Vec<TrackPoint> = raw
            .into_iter()
            .map(|(dt, lat, lon, speed_kmh, acc, valid_fix, mileage_km)| {
                time += TimeDelta::seconds(dt);
                TrackPoint { time, lat, lon, speed_kmh, acc, valid_fix, mileage_km }
            })
            .collect();
        let config = TripConfig {
            stop_speed_kmh: stop_speed,
            min_stop_duration: TimeDelta::seconds(min_stop_s),
            ..TripConfig::default()
        };
        let activity = detect_trips_and_stops(1, &points, &config);
        for trip in &activity.trips {
            prop_assert!(trip.end_time >= trip.start_time);
            prop_assert!(trip.duration_s >= 0);
        }
        for stop in &activity.stops {
            prop_assert!(stop.duration_s >= min_stop_s);
        }
        // Trips and stops never overlap and alternate in time.
        let mut spans: Vec<_> = activity
            .trips
            .iter()
            .map(|t| (t.start_time, t.end_time))
            .chain(activity.stops.iter().map(|s| (s.start_time, s.end_time)))
            .collect();
        spans.sort();
        for w in spans.windows(2) {
            prop_assert!(w[0].1 <= w[1].0, "{:?}", w);
        }
        let _ = engine_seconds(&points, TimeDelta::minutes(15));
        let _ = odometer_km(&points);
        let _ = summarize(1, &points, &[], &config);
    }
}
