//! Alarm de-duplication: the C902 repeats an alarm while its condition lasts, and
//! re-uploads buffered ones. Repeats of the same (device, type) collapse into one event.

use std::collections::HashMap;

use chrono::{DateTime, TimeDelta, Utc};

use crate::DeviceId;
use crate::events::EventType;

/// Default collapse window: 5 minutes.
pub const DEFAULT_DEDUP_WINDOW: TimeDelta = TimeDelta::minutes(5);

/// Outcome of [`AlarmDeduper::observe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dedup {
    /// First alarm of a new group: create an event with this key.
    New {
        /// Stable key of the group (see [`dedup_key`]).
        dedup_key: String,
    },
    /// Repeat of an open group: do not create an event.
    Duplicate {
        /// Key of the group the repeat belongs to.
        dedup_key: String,
        /// Alarms seen in the group so far, including the first one.
        count: u32,
    },
}

impl Dedup {
    /// The group key.
    pub fn dedup_key(&self) -> &str {
        match self {
            Dedup::New { dedup_key } | Dedup::Duplicate { dedup_key, .. } => dedup_key,
        }
    }

    /// `true` for [`Dedup::New`].
    pub fn is_new(&self) -> bool {
        matches!(self, Dedup::New { .. })
    }
}

/// Stable key of an alarm group: `"{device_id}:{type}:{unix seconds of the first alarm}"`.
///
/// Reprocessing the same raw packets produces the same keys, so the store can use it as
/// a unique key for idempotent inserts.
pub fn dedup_key(device_id: DeviceId, event_type: EventType, first_time: DateTime<Utc>) -> String {
    format!("{device_id}:{event_type}:{}", first_time.timestamp())
}

#[derive(Debug, Clone)]
struct Group {
    first: DateTime<Utc>,
    last_seen: DateTime<Utc>,
    count: u32,
    key: String,
}

/// Collapses repeats of the same (device, event type).
///
/// An alarm is a duplicate when it falls less than `window` after the latest alarm of the
/// open group (sliding window), or less than `window` before its first alarm (a late
/// re-upload). At exactly `window` a new group starts.
#[derive(Debug, Clone)]
pub struct AlarmDeduper {
    window: TimeDelta,
    groups: HashMap<(DeviceId, EventType), Group>,
}

impl Default for AlarmDeduper {
    fn default() -> Self {
        Self::new()
    }
}

impl AlarmDeduper {
    /// A deduper with [`DEFAULT_DEDUP_WINDOW`].
    pub fn new() -> Self {
        Self::with_window(DEFAULT_DEDUP_WINDOW)
    }

    /// A deduper with a custom window.
    pub fn with_window(window: TimeDelta) -> Self {
        Self {
            window,
            groups: HashMap::new(),
        }
    }

    /// The collapse window.
    pub fn window(&self) -> TimeDelta {
        self.window
    }

    /// Records an alarm and says whether it starts a new event.
    pub fn observe(
        &mut self,
        device_id: DeviceId,
        event_type: EventType,
        time: DateTime<Utc>,
    ) -> Dedup {
        let window = self.window;
        let slot = (device_id, event_type);
        if let Some(group) = self.groups.get_mut(&slot) {
            if time > group.first - window && time < group.last_seen + window {
                group.count = group.count.saturating_add(1);
                group.last_seen = group.last_seen.max(time);
                return Dedup::Duplicate {
                    dedup_key: group.key.clone(),
                    count: group.count,
                };
            }
            if time <= group.first - window {
                // An old re-uploaded alarm: its own event, the open group stays.
                return Dedup::New {
                    dedup_key: dedup_key(device_id, event_type, time),
                };
            }
        }
        let key = dedup_key(device_id, event_type, time);
        self.groups.insert(
            slot,
            Group {
                first: time,
                last_seen: time,
                count: 1,
                key: key.clone(),
            },
        );
        Dedup::New { dedup_key: key }
    }

    /// Drops groups whose latest alarm is at least `window` before `now` (bounds memory).
    pub fn prune(&mut self, now: DateTime<Utc>) {
        let window = self.window;
        self.groups.retain(|_, g| now - g.last_seen < window);
    }

    /// Number of open groups.
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    /// `true` when no group is open.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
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

    #[test]
    fn key_is_stable_and_readable() {
        let key = dedup_key(7, EventType::Sos, t0());
        assert_eq!(key, format!("7:sos:{}", t0().timestamp()));
        assert_eq!(key, dedup_key(7, EventType::Sos, t0()));
    }

    #[test]
    fn window_boundaries() {
        let mut d = AlarmDeduper::new();
        let first = d.observe(1, EventType::PowerCut, t0());
        let key = dedup_key(1, EventType::PowerCut, t0());
        assert_eq!(
            first,
            Dedup::New {
                dedup_key: key.clone()
            }
        );

        // Just inside the window: duplicate of the same group.
        let t1 = t0() + TimeDelta::seconds(299);
        assert_eq!(
            d.observe(1, EventType::PowerCut, t1),
            Dedup::Duplicate {
                dedup_key: key.clone(),
                count: 2
            }
        );
        // Sliding: measured from the latest repeat, not the first alarm.
        let t2 = t1 + TimeDelta::seconds(299);
        assert_eq!(
            d.observe(1, EventType::PowerCut, t2),
            Dedup::Duplicate {
                dedup_key: key,
                count: 3
            }
        );
        // Exactly one window after the latest repeat: a new group.
        let t3 = t2 + TimeDelta::minutes(5);
        assert_eq!(
            d.observe(1, EventType::PowerCut, t3),
            Dedup::New {
                dedup_key: dedup_key(1, EventType::PowerCut, t3)
            }
        );
    }

    #[test]
    fn different_device_or_type_is_a_new_group() {
        let mut d = AlarmDeduper::new();
        assert!(d.observe(1, EventType::Sos, t0()).is_new());
        assert!(d.observe(2, EventType::Sos, t0()).is_new());
        assert!(d.observe(1, EventType::Vibration, t0()).is_new());
        assert!(!d.observe(1, EventType::Sos, t0()).is_new());
        assert_eq!(d.len(), 3);
    }

    #[test]
    fn late_reupload_inside_window_is_a_duplicate_and_older_one_is_new() {
        let mut d = AlarmDeduper::new();
        let key = dedup_key(1, EventType::Vibration, t0());
        assert!(d.observe(1, EventType::Vibration, t0()).is_new());
        let early = t0() - TimeDelta::seconds(120);
        assert_eq!(
            d.observe(1, EventType::Vibration, early),
            Dedup::Duplicate {
                dedup_key: key.clone(),
                count: 2
            }
        );
        // An hour earlier: a separate historical event that does not replace the group.
        let old = t0() - TimeDelta::hours(1);
        assert_eq!(
            d.observe(1, EventType::Vibration, old),
            Dedup::New {
                dedup_key: dedup_key(1, EventType::Vibration, old)
            }
        );
        let later = t0() + TimeDelta::seconds(60);
        assert_eq!(d.observe(1, EventType::Vibration, later).dedup_key(), key);
    }

    #[test]
    fn custom_window_and_prune() {
        let mut d = AlarmDeduper::with_window(TimeDelta::seconds(30));
        assert_eq!(d.window(), TimeDelta::seconds(30));
        assert!(d.observe(1, EventType::Sos, t0()).is_new());
        assert!(
            d.observe(1, EventType::Sos, t0() + TimeDelta::seconds(30))
                .is_new()
        );
        d.prune(t0() + TimeDelta::seconds(59));
        assert_eq!(d.len(), 1);
        d.prune(t0() + TimeDelta::seconds(60));
        assert!(d.is_empty());
    }
}
