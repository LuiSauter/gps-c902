//! Plausibility filter (plan §10): GT06 has no authentication, and receivers glitch.
//! Rejects invalid coordinates, timestamps from the future and impossible jumps.

use std::collections::{BTreeMap, HashMap};
use std::ops::Bound;

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

use crate::DeviceId;
use crate::geodesy::{haversine_m, is_valid_coordinate};

/// Where a position comes from (`Position.source` in `docs/api.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PositionSource {
    /// Satellite fix.
    Gps,
    /// Cell-tower estimate (F03): approximate, never used as a speed reference.
    Lbs,
}

/// Filter thresholds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlausibilityConfig {
    /// Maximum device-time lead over server time (default 10 min).
    pub max_future: TimeDelta,
    /// Maximum implied speed between accepted GPS points (default 300 km/h).
    pub max_speed_kmh: f64,
    /// After this many consecutive speed rejections the filter trusts the new point and
    /// drops its references (default 10), so one bad reference cannot lock a device out.
    pub reanchor_after: u32,
}

impl Default for PlausibilityConfig {
    fn default() -> Self {
        Self {
            max_future: TimeDelta::minutes(10),
            max_speed_kmh: 300.0,
            reanchor_after: 10,
        }
    }
}

/// A decoded position to check.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    /// Device time (UTC).
    pub device_time: DateTime<Utc>,
    /// Latitude (negative in Bolivia).
    pub lat: f64,
    /// Longitude (negative in Bolivia).
    pub lon: f64,
    /// GPS or LBS.
    pub source: PositionSource,
}

/// Why a position was rejected.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum RejectReason {
    /// NaN, out of range, or `(0, 0)`.
    #[error("invalid coordinates")]
    InvalidCoordinates,
    /// Device time too far ahead of server time.
    #[error("device time {ahead_s} s ahead of server time")]
    FutureTimestamp {
        /// Seconds ahead of server time.
        ahead_s: i64,
    },
    /// The jump from a neighbouring accepted point implies an impossible speed.
    #[error("implied speed {speed_kmh:.0} km/h")]
    ImpossibleSpeed {
        /// Implied speed in km/h.
        speed_kmh: f64,
    },
}

impl RejectReason {
    /// Stable `snake_case` code for logs and metrics.
    pub const fn code(&self) -> &'static str {
        match self {
            RejectReason::InvalidCoordinates => "invalid_coordinates",
            RejectReason::FutureTimestamp { .. } => "future_timestamp",
            RejectReason::ImpossibleSpeed { .. } => "impossible_speed",
        }
    }
}

/// Filter decision.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    /// Store the position.
    Accepted {
        /// `true` for LBS positions: show them as approximate.
        approximate: bool,
    },
    /// Keep the raw packet, but do not store the position.
    Rejected(RejectReason),
}

impl Verdict {
    /// `true` for [`Verdict::Accepted`].
    pub fn is_accepted(&self) -> bool {
        matches!(self, Verdict::Accepted { .. })
    }
}

/// Implied speed in km/h between two points; time differences under one second count as
/// one second, so a duplicate point at the same place yields 0.
pub fn implied_speed_kmh(
    t1: DateTime<Utc>,
    lat1: f64,
    lon1: f64,
    t2: DateTime<Utc>,
    lat2: f64,
    lon2: f64,
) -> f64 {
    let secs = (t2 - t1).num_milliseconds().unsigned_abs().max(1000) as f64 / 1000.0;
    let km = haversine_m(lat1, lon1, lat2, lon2) / 1000.0;
    km / (secs / 3600.0)
}

/// Accepted GPS points kept per device as speed references.
const MAX_ANCHORS: usize = 256;

#[derive(Debug, Clone, Default)]
struct DeviceTrack {
    anchors: BTreeMap<DateTime<Utc>, (f64, f64)>,
    speed_rejects: u32,
}

/// Stateful filter. References are accepted GPS points ordered by **device time**, so a
/// re-uploaded point (F04) is compared with its device-time neighbours, not with
/// whatever arrived last.
#[derive(Debug, Clone, Default)]
pub struct PlausibilityFilter {
    config: PlausibilityConfig,
    devices: HashMap<DeviceId, DeviceTrack>,
}

impl PlausibilityFilter {
    /// A filter with the given thresholds.
    pub fn new(config: PlausibilityConfig) -> Self {
        Self {
            config,
            devices: HashMap::new(),
        }
    }

    /// The thresholds.
    pub fn config(&self) -> &PlausibilityConfig {
        &self.config
    }

    /// Seeds a reference point, for example the last stored position after a restart.
    pub fn seed(&mut self, device_id: DeviceId, time: DateTime<Utc>, lat: f64, lon: f64) {
        if is_valid_coordinate(lat, lon) {
            self.devices
                .entry(device_id)
                .or_default()
                .insert(time, lat, lon);
        }
    }

    /// Checks a position; accepted GPS points become references.
    pub fn check(
        &mut self,
        device_id: DeviceId,
        candidate: &Candidate,
        server_now: DateTime<Utc>,
    ) -> Verdict {
        let Candidate {
            device_time,
            lat,
            lon,
            source,
        } = *candidate;
        if !is_valid_coordinate(lat, lon) {
            return Verdict::Rejected(RejectReason::InvalidCoordinates);
        }
        let ahead = device_time - server_now;
        if ahead > self.config.max_future {
            return Verdict::Rejected(RejectReason::FutureTimestamp {
                ahead_s: ahead.num_seconds(),
            });
        }
        if source == PositionSource::Lbs {
            return Verdict::Accepted { approximate: true };
        }

        let track = self.devices.entry(device_id).or_default();
        let speed_kmh = track.max_neighbour_speed(device_time, lat, lon);
        if speed_kmh > self.config.max_speed_kmh {
            track.speed_rejects = track.speed_rejects.saturating_add(1);
            if track.speed_rejects < self.config.reanchor_after {
                return Verdict::Rejected(RejectReason::ImpossibleSpeed { speed_kmh });
            }
            // The device consistently disagrees with its references: trust it again.
            track.anchors.clear();
        }
        track.speed_rejects = 0;
        track.insert(device_time, lat, lon);
        Verdict::Accepted { approximate: false }
    }
}

impl DeviceTrack {
    fn insert(&mut self, time: DateTime<Utc>, lat: f64, lon: f64) {
        self.anchors.insert(time, (lat, lon));
        while self.anchors.len() > MAX_ANCHORS {
            self.anchors.pop_first();
        }
    }

    /// Highest implied speed to the nearest references before and after `time`
    /// (0 without references).
    fn max_neighbour_speed(&self, time: DateTime<Utc>, lat: f64, lon: f64) -> f64 {
        let before = self.anchors.range(..=time).next_back();
        let after = self
            .anchors
            .range((Bound::Excluded(time), Bound::Unbounded))
            .next();
        before
            .into_iter()
            .chain(after)
            .map(|(t, (alat, alon))| implied_speed_kmh(*t, *alat, *alon, time, lat, lon))
            .fold(0.0, f64::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn gps(time: &str, lat: f64, lon: f64) -> Candidate {
        Candidate {
            device_time: t(time),
            lat,
            lon,
            source: PositionSource::Gps,
        }
    }

    const NOW: &str = "2026-12-11T16:00:00Z";

    #[test]
    fn rejects_invalid_coordinates() {
        let mut f = PlausibilityFilter::default();
        for (lat, lon) in [
            (0.0, 0.0),
            (91.0, -68.0),
            (-16.5, -181.0),
            (f64::NAN, -68.0),
        ] {
            assert_eq!(
                f.check(1, &gps("2026-12-11T15:00:00Z", lat, lon), t(NOW)),
                Verdict::Rejected(RejectReason::InvalidCoordinates),
                "{lat},{lon}"
            );
        }
    }

    #[test]
    fn future_timestamp_boundary() {
        let mut f = PlausibilityFilter::default();
        assert_eq!(
            f.check(1, &gps("2026-12-11T16:10:00Z", -16.5, -68.15), t(NOW)),
            Verdict::Accepted { approximate: false }
        );
        assert_eq!(
            f.check(2, &gps("2026-12-11T16:10:01Z", -16.5, -68.15), t(NOW)),
            Verdict::Rejected(RejectReason::FutureTimestamp { ahead_s: 601 })
        );
    }

    #[test]
    fn rejects_1000_km_jump_in_one_minute() {
        let mut f = PlausibilityFilter::default();
        assert!(
            f.check(1, &gps("2026-12-11T15:00:00Z", -16.5, -68.15), t(NOW))
                .is_accepted()
        );
        // ~1000 km south in 60 s.
        let v = f.check(1, &gps("2026-12-11T15:01:00Z", -25.5, -68.15), t(NOW));
        match v {
            Verdict::Rejected(RejectReason::ImpossibleSpeed { speed_kmh }) => {
                assert!(speed_kmh > 50_000.0, "{speed_kmh}")
            }
            other => panic!("expected rejection, got {other:?}"),
        }
        assert_eq!(
            RejectReason::ImpossibleSpeed { speed_kmh: 1.0 }.code(),
            "impossible_speed"
        );
        // The rejected point is not a reference: a normal next point is accepted.
        assert!(
            f.check(1, &gps("2026-12-11T15:02:00Z", -16.51, -68.15), t(NOW))
                .is_accepted()
        );
    }

    #[test]
    fn accepts_reuploaded_point_arriving_late_in_device_time_order() {
        let mut f = PlausibilityFilter::default();
        // Real-time points 10:00 and 10:30 (UTC 15:00 / 15:30), ~30 km apart.
        assert!(
            f.check(1, &gps("2026-12-11T15:00:00Z", -16.50, -68.15), t(NOW))
                .is_accepted()
        );
        assert!(
            f.check(1, &gps("2026-12-11T15:30:00Z", -16.77, -68.15), t(NOW))
                .is_accepted()
        );
        // Buffered point re-uploaded afterwards, in between in device time.
        assert!(
            f.check(1, &gps("2026-12-11T15:15:00Z", -16.63, -68.15), t(NOW))
                .is_accepted()
        );
        // Re-uploaded point older than every reference.
        assert!(
            f.check(1, &gps("2026-12-11T14:00:00Z", -16.20, -68.10), t(NOW))
                .is_accepted()
        );
        // A late point that is impossible relative to its device-time neighbours.
        let v = f.check(1, &gps("2026-12-11T15:16:00Z", -18.50, -68.15), t(NOW));
        assert!(
            matches!(v, Verdict::Rejected(RejectReason::ImpossibleSpeed { .. })),
            "{v:?}"
        );
    }

    #[test]
    fn lbs_points_are_approximate_and_not_references() {
        let mut f = PlausibilityFilter::default();
        assert!(
            f.check(1, &gps("2026-12-11T15:00:00Z", -16.5, -68.15), t(NOW))
                .is_accepted()
        );
        // Cell-tower estimate 5 km away 10 s later: accepted, approximate.
        let lbs = Candidate {
            device_time: t("2026-12-11T15:00:10Z"),
            lat: -16.545,
            lon: -68.15,
            source: PositionSource::Lbs,
        };
        assert_eq!(
            f.check(1, &lbs, t(NOW)),
            Verdict::Accepted { approximate: true }
        );
        // Next GPS point is compared with the GPS reference, not the LBS estimate.
        assert!(
            f.check(1, &gps("2026-12-11T15:00:20Z", -16.5001, -68.15), t(NOW))
                .is_accepted()
        );
        // LBS still needs valid coordinates.
        let bad = Candidate {
            lat: 0.0,
            lon: 0.0,
            ..lbs
        };
        assert_eq!(
            f.check(1, &bad, t(NOW)),
            Verdict::Rejected(RejectReason::InvalidCoordinates)
        );
    }

    #[test]
    fn duplicate_point_same_time_same_place_is_accepted() {
        let mut f = PlausibilityFilter::default();
        let p = gps("2026-12-11T15:00:00Z", -16.5, -68.15);
        assert!(f.check(1, &p, t(NOW)).is_accepted());
        assert!(f.check(1, &p, t(NOW)).is_accepted());
    }

    #[test]
    fn reanchors_after_consecutive_rejections() {
        let cfg = PlausibilityConfig {
            reanchor_after: 3,
            ..Default::default()
        };
        let mut f = PlausibilityFilter::new(cfg);
        f.seed(1, t("2026-12-11T15:00:00Z"), 10.0, 10.0); // a bad reference
        let p1 = gps("2026-12-11T15:01:00Z", -16.5, -68.15);
        let p2 = gps("2026-12-11T15:01:10Z", -16.5, -68.15);
        let p3 = gps("2026-12-11T15:01:20Z", -16.5, -68.15);
        assert!(!f.check(1, &p1, t(NOW)).is_accepted());
        assert!(!f.check(1, &p2, t(NOW)).is_accepted());
        assert_eq!(
            f.check(1, &p3, t(NOW)),
            Verdict::Accepted { approximate: false }
        );
        assert!(
            f.check(1, &gps("2026-12-11T15:01:30Z", -16.5, -68.15), t(NOW))
                .is_accepted()
        );
    }

    #[test]
    fn implied_speed() {
        let s = implied_speed_kmh(
            t("2026-12-11T15:00:00Z"),
            -16.0,
            -68.0,
            t("2026-12-11T16:00:00Z"),
            -17.0,
            -68.0,
        );
        assert!((s - 111.195).abs() < 0.01, "{s}");
        let same = t("2026-12-11T15:00:00Z");
        assert_eq!(
            implied_speed_kmh(same, -16.5, -68.1, same, -16.5, -68.1),
            0.0
        );
    }
}
