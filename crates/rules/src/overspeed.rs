//! Server-side overspeed rule (F19): one event per episode, with hysteresis.

use std::collections::HashMap;

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::DeviceId;
use crate::events::{EventType, NewEvent};

/// Overspeed thresholds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverspeedConfig {
    /// Consecutive points above the limit that trigger the event (default 2).
    pub min_points: u32,
    /// Or: time above the limit, first to last point of the run, that triggers it
    /// (default 10 s). Whichever condition is met first wins.
    pub min_duration: TimeDelta,
    /// The rule re-arms only once speed drops below `limit - hysteresis` (default 5 km/h).
    pub hysteresis_kmh: f64,
}

impl Default for OverspeedConfig {
    fn default() -> Self {
        Self {
            min_points: 2,
            min_duration: TimeDelta::seconds(10),
            hysteresis_kmh: 5.0,
        }
    }
}

/// One position's speed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpeedSample {
    /// Device time.
    pub time: DateTime<Utc>,
    /// Speed in km/h.
    pub speed_kmh: f64,
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
}

#[derive(Debug, Clone, Copy)]
struct Run {
    start: SpeedSample,
    count: u32,
    max_speed: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct DeviceState {
    fired: bool,
    run: Option<Run>,
    last_time: Option<DateTime<Utc>>,
}

/// Per-device overspeed state machine. Feed samples in device-time order; samples older
/// than the latest one seen for the device are ignored.
#[derive(Debug, Clone, Default)]
pub struct OverspeedTracker {
    config: OverspeedConfig,
    devices: HashMap<DeviceId, DeviceState>,
}

impl OverspeedTracker {
    /// A tracker with the given thresholds.
    pub fn new(config: OverspeedConfig) -> Self {
        Self {
            config,
            devices: HashMap::new(),
        }
    }

    /// Processes one sample. `limit_kmh = None` disables the rule for the device (and
    /// resets its state). Returns an `overspeed` event dated at the start of the episode,
    /// details `{"speed_kmh": max so far, "limit_kmh": limit}`.
    pub fn update(
        &mut self,
        device_id: DeviceId,
        sample: &SpeedSample,
        limit_kmh: Option<f64>,
    ) -> Option<NewEvent> {
        let Some(limit) = limit_kmh.filter(|l| l.is_finite() && *l > 0.0) else {
            self.devices.remove(&device_id);
            return None;
        };
        let config = self.config;
        let state = self.devices.entry(device_id).or_default();
        if state.last_time.is_some_and(|last| sample.time < last) {
            return None;
        }
        state.last_time = Some(sample.time);
        let speed = sample.speed_kmh;

        if state.fired {
            if speed < limit - config.hysteresis_kmh {
                state.fired = false;
                state.run = None;
            }
            return None;
        }
        if speed.is_nan() || speed <= limit {
            state.run = None;
            return None;
        }
        let run = state.run.get_or_insert(Run {
            start: *sample,
            count: 0,
            max_speed: speed,
        });
        run.count = run.count.saturating_add(1);
        run.max_speed = run.max_speed.max(speed);
        let long_enough = sample.time - run.start.time >= config.min_duration;
        if run.count < config.min_points && !long_enough {
            return None;
        }
        let event = NewEvent::new(device_id, run.start.time, EventType::Overspeed)
            .with_position(run.start.lat, run.start.lon)
            .with_details(serde_json::json!({
                "speed_kmh": run.max_speed,
                "limit_kmh": limit,
            }));
        state.fired = true;
        state.run = None;
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-11T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn s(secs: i64, speed: f64) -> SpeedSample {
        SpeedSample {
            time: t0() + TimeDelta::seconds(secs),
            speed_kmh: speed,
            lat: -16.5 - secs as f64 * 1e-4,
            lon: -68.15,
        }
    }

    fn feed(
        tr: &mut OverspeedTracker,
        samples: &[SpeedSample],
        limit: Option<f64>,
    ) -> Vec<NewEvent> {
        samples
            .iter()
            .filter_map(|x| tr.update(1, x, limit))
            .collect()
    }

    #[test]
    fn two_points_above_limit_emit_one_event_with_max_speed() {
        let mut tr = OverspeedTracker::default();
        let ev = feed(
            &mut tr,
            &[s(0, 70.0), s(5, 85.0), s(7, 90.0), s(9, 95.0)],
            Some(80.0),
        );
        assert_eq!(ev.len(), 1);
        let e = &ev[0];
        assert_eq!(e.event_type, EventType::Overspeed);
        assert_eq!(e.time, s(5, 0.0).time);
        assert_eq!((e.lat, e.lon), (Some(s(5, 0.0).lat), Some(-68.15)));
        assert_eq!(
            e.details,
            serde_json::json!({"speed_kmh": 90.0, "limit_kmh": 80.0})
        );
    }

    #[test]
    fn single_point_above_limit_is_not_an_episode() {
        let mut tr = OverspeedTracker::default();
        let ev = feed(
            &mut tr,
            &[s(0, 85.0), s(5, 80.0), s(10, 85.0), s(15, 79.0)],
            Some(80.0),
        );
        assert!(ev.is_empty());
    }

    #[test]
    fn hysteresis_no_repeat_while_oscillating_above_limit_minus_5() {
        let mut tr = OverspeedTracker::default();
        let samples = [
            s(0, 85.0),
            s(5, 86.0), // event 1
            s(10, 78.0),
            s(15, 85.0),
            s(20, 75.0), // exactly limit - 5: still not re-armed
            s(25, 90.0),
            s(30, 91.0),
            s(35, 74.9), // re-armed
            s(40, 85.0),
            s(45, 88.0), // event 2
        ];
        let ev = feed(&mut tr, &samples, Some(80.0));
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0].time, s(0, 0.0).time);
        assert_eq!(ev[1].time, s(40, 0.0).time);
        assert_eq!(
            ev[1].details,
            serde_json::json!({"speed_kmh": 88.0, "limit_kmh": 80.0})
        );
    }

    #[test]
    fn duration_condition_triggers_before_point_count() {
        let cfg = OverspeedConfig {
            min_points: 5,
            ..Default::default()
        };
        let mut tr = OverspeedTracker::new(cfg);
        assert!(tr.update(1, &s(0, 85.0), Some(80.0)).is_none());
        assert!(tr.update(1, &s(9, 85.0), Some(80.0)).is_none());
        assert!(tr.update(1, &s(10, 85.0), Some(80.0)).is_some());
    }

    #[test]
    fn disabled_limit_and_per_device_state() {
        let mut tr = OverspeedTracker::default();
        assert!(feed(&mut tr, &[s(0, 150.0), s(5, 150.0)], None).is_empty());
        assert!(tr.update(1, &s(10, 90.0), Some(80.0)).is_none());
        assert!(tr.update(2, &s(11, 90.0), Some(80.0)).is_none());
        assert!(tr.update(1, &s(12, 90.0), Some(80.0)).is_some());
    }

    #[test]
    fn out_of_order_samples_are_ignored() {
        let mut tr = OverspeedTracker::default();
        assert!(tr.update(1, &s(10, 90.0), Some(80.0)).is_none());
        assert!(tr.update(1, &s(5, 90.0), Some(80.0)).is_none());
        assert!(tr.update(1, &s(15, 90.0), Some(80.0)).is_some());
    }
}
