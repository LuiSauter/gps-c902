//! Vehicle battery low voltage (F21 fallback) from external voltage reports (`0x94/0x00`).

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::DeviceId;
use crate::events::{EventType, NewEvent};

/// A reading above this voltage means a 24 V system (trucks, buses).
pub const AUTO_24V_ABOVE_V: f64 = 18.0;

/// Nominal electrical system of the vehicle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NominalSystem {
    /// 12 V: low below 11.8 V.
    #[serde(rename = "12v")]
    V12,
    /// 24 V: low below 23.6 V.
    #[serde(rename = "24v")]
    V24,
}

impl NominalSystem {
    /// Nominal volts (12 or 24).
    pub const fn nominal_v(self) -> f64 {
        match self {
            NominalSystem::V12 => 12.0,
            NominalSystem::V24 => 24.0,
        }
    }

    /// Low-voltage threshold: 11.8 V or 23.6 V.
    pub const fn threshold_v(self) -> f64 {
        match self {
            NominalSystem::V12 => 11.8,
            NominalSystem::V24 => 23.6,
        }
    }
}

/// Monitor settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoltageConfig {
    /// Fixed system, or `None` to auto-detect (24 V once any reading exceeds 18 V).
    pub system: Option<NominalSystem>,
    /// Re-arm hysteresis per 12 V of nominal voltage (default 0.4 V: re-arm at 12.2 V or
    /// 24.4 V).
    pub hysteresis_v_per_12v: f64,
    /// Readings below this are "disconnected" (power cut, reported by its own alarm)
    /// and ignored (default 5 V).
    pub disconnected_below_v: f64,
}

impl Default for VoltageConfig {
    fn default() -> Self {
        Self {
            system: None,
            hysteresis_v_per_12v: 0.4,
            disconnected_below_v: 5.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct DeviceState {
    seen_24v: bool,
    low: bool,
}

/// Emits `external_low_voltage` once per low episode.
#[derive(Debug, Clone, Default)]
pub struct LowVoltageMonitor {
    config: VoltageConfig,
    devices: HashMap<DeviceId, DeviceState>,
}

impl LowVoltageMonitor {
    /// A monitor with the given settings.
    pub fn new(config: VoltageConfig) -> Self {
        Self {
            config,
            devices: HashMap::new(),
        }
    }

    /// The system used for the device (configured or detected so far).
    pub fn system(&self, device_id: DeviceId) -> NominalSystem {
        let seen_24v = self.devices.get(&device_id).is_some_and(|s| s.seen_24v);
        self.config.system.unwrap_or(if seen_24v {
            NominalSystem::V24
        } else {
            NominalSystem::V12
        })
    }

    /// Processes one voltage report. The event details are
    /// `{"voltage_v", "threshold_v", "system_v"}`.
    pub fn update(
        &mut self,
        device_id: DeviceId,
        time: DateTime<Utc>,
        volts: f64,
    ) -> Option<NewEvent> {
        if !volts.is_finite() || volts < self.config.disconnected_below_v {
            return None;
        }
        let state = self.devices.entry(device_id).or_default();
        if volts > AUTO_24V_ABOVE_V {
            state.seen_24v = true;
        }
        let system = self.system(device_id);
        let threshold = system.threshold_v();
        let rearm = threshold + self.config.hysteresis_v_per_12v * system.nominal_v() / 12.0;
        let state = self.devices.entry(device_id).or_default();
        if state.low {
            // Tolerance absorbs float noise such as 11.8 + 0.4 = 12.200000000000001.
            if volts >= rearm - 1e-9 {
                state.low = false;
            }
            return None;
        }
        if volts < threshold {
            state.low = true;
            return Some(
                NewEvent::new(device_id, time, EventType::ExternalLowVoltage).with_details(
                    serde_json::json!({
                        "voltage_v": volts,
                        "threshold_v": threshold,
                        "system_v": system.nominal_v(),
                    }),
                ),
            );
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;

    fn at(min: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-11T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
            + TimeDelta::minutes(min)
    }

    fn run(m: &mut LowVoltageMonitor, dev: DeviceId, volts: &[f64]) -> Vec<f64> {
        volts
            .iter()
            .enumerate()
            .filter_map(|(i, v)| m.update(dev, at(i as i64), *v).map(|_| *v))
            .collect()
    }

    #[test]
    fn twelve_volt_threshold_and_hysteresis() {
        let mut m = LowVoltageMonitor::default();
        let fired = run(
            &mut m,
            1,
            &[12.6, 11.8, 11.79, 11.5, 12.0, 12.19, 11.0, 12.2, 11.7],
        );
        // 11.8 is not below 11.8; 11.79 fires; no re-arm until 12.2.
        assert_eq!(fired, vec![11.79, 11.7]);
        assert_eq!(m.system(1), NominalSystem::V12);
    }

    #[test]
    fn event_details() {
        let mut m = LowVoltageMonitor::default();
        let e = m.update(1, at(0), 11.5).unwrap();
        assert_eq!(e.event_type, EventType::ExternalLowVoltage);
        assert_eq!(e.time, at(0));
        assert_eq!(
            e.details,
            serde_json::json!({"voltage_v": 11.5, "threshold_v": 11.8, "system_v": 12.0})
        );
    }

    #[test]
    fn auto_detects_24_volt_systems() {
        let mut m = LowVoltageMonitor::default();
        assert_eq!(run(&mut m, 1, &[18.0, 17.0]), Vec::<f64>::new());
        assert_eq!(m.system(1), NominalSystem::V12);
        let mut m = LowVoltageMonitor::default();
        let fired = run(&mut m, 2, &[26.8, 23.7, 23.5, 24.0, 24.4, 23.0]);
        assert_eq!(fired, vec![23.5, 23.0]);
        assert_eq!(m.system(2), NominalSystem::V24);
        let e = m.update(3, at(0), 25.0);
        assert!(e.is_none());
        let e = m.update(3, at(1), 22.0).unwrap();
        assert_eq!(e.details["threshold_v"], serde_json::json!(23.6));
        assert_eq!(e.details["system_v"], serde_json::json!(24.0));
    }

    #[test]
    fn fixed_system_and_disconnected_readings() {
        let cfg = VoltageConfig {
            system: Some(NominalSystem::V24),
            ..Default::default()
        };
        let mut m = LowVoltageMonitor::new(cfg);
        assert!(m.update(1, at(0), 12.5).is_some());
        let mut m = LowVoltageMonitor::default();
        assert!(m.update(1, at(0), 0.0).is_none());
        assert!(m.update(1, at(1), 4.9).is_none());
        assert!(m.update(1, at(2), f64::NAN).is_none());
        assert!(m.update(1, at(3), 11.0).is_some());
    }
}
