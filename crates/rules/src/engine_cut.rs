//! Engine-cut guard (`docs/api.md`, "Engine cut guard"; plan D10).

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

/// A last position younger than this is "fresh" (2 minutes).
pub const ENGINE_CUT_FRESHNESS: TimeDelta = TimeDelta::minutes(2);

/// Default `settings.engine_cut_max_speed_kmh` (D10).
pub const DEFAULT_ENGINE_CUT_MAX_SPEED_KMH: f64 = 20.0;

/// Guard decision.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum EngineCutDecision {
    /// The cut may be queued.
    Allowed,
    /// Refuse with `409 {"error": {"code": "speed_too_high"}}`.
    SpeedTooHigh {
        /// Speed of the last position.
        speed_kmh: f64,
        /// Configured maximum.
        max_speed_kmh: f64,
    },
}

impl EngineCutDecision {
    /// The API error code when refused.
    pub const fn error_code(&self) -> Option<&'static str> {
        match self {
            EngineCutDecision::Allowed => None,
            EngineCutDecision::SpeedTooHigh { .. } => Some("speed_too_high"),
        }
    }
}

/// Refuses the cut when the last position is fresher than 2 minutes (`now - time <
/// 2 min`, a device clock ahead of the server counts as fresh) and its speed is above
/// `max_speed_kmh`. A stale position or a speed at or below the maximum is allowed.
pub fn check_engine_cut(
    last_position_time: DateTime<Utc>,
    last_speed_kmh: f64,
    now: DateTime<Utc>,
    max_speed_kmh: f64,
) -> EngineCutDecision {
    let fresh = now - last_position_time < ENGINE_CUT_FRESHNESS;
    if fresh && last_speed_kmh > max_speed_kmh {
        EngineCutDecision::SpeedTooHigh {
            speed_kmh: last_speed_kmh,
            max_speed_kmh,
        }
    } else {
        EngineCutDecision::Allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-11T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn ago(secs: i64) -> DateTime<Utc> {
        now() - TimeDelta::seconds(secs)
    }

    #[test]
    fn freshness_boundary_two_minutes() {
        let max = DEFAULT_ENGINE_CUT_MAX_SPEED_KMH;
        assert_eq!(
            check_engine_cut(ago(119), 25.0, now(), max),
            EngineCutDecision::SpeedTooHigh {
                speed_kmh: 25.0,
                max_speed_kmh: 20.0
            }
        );
        assert_eq!(
            check_engine_cut(ago(120), 25.0, now(), max),
            EngineCutDecision::Allowed
        );
        assert_eq!(
            check_engine_cut(ago(3600), 90.0, now(), max),
            EngineCutDecision::Allowed
        );
        // Device clock ahead of server time: still fresh.
        assert!(matches!(
            check_engine_cut(ago(-30), 25.0, now(), max),
            EngineCutDecision::SpeedTooHigh { .. }
        ));
    }

    #[test]
    fn speed_boundary() {
        assert_eq!(
            check_engine_cut(ago(10), 20.0, now(), 20.0),
            EngineCutDecision::Allowed
        );
        assert_eq!(
            check_engine_cut(ago(10), 0.0, now(), 20.0),
            EngineCutDecision::Allowed
        );
        let refused = check_engine_cut(ago(10), 20.1, now(), 20.0);
        assert_eq!(
            refused,
            EngineCutDecision::SpeedTooHigh {
                speed_kmh: 20.1,
                max_speed_kmh: 20.0
            }
        );
        assert_eq!(refused.error_code(), Some("speed_too_high"));
        assert_eq!(EngineCutDecision::Allowed.error_code(), None);
    }
}
