//! Event taxonomy (`docs/api.md`, "Event types" and "Severity") and the mapping from
//! device alarm codes and heartbeat alarm bits (`docs/c902-device.md` §5).

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::DeviceId;

/// Every event type of the API contract. Serialized as the exact `snake_case` strings
/// of `docs/api.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    /// SOS panic button (F18).
    Sos,
    /// External power cut (F14).
    PowerCut,
    /// Vibration / shock (F15).
    Vibration,
    /// Ignition on (F16).
    AccOn,
    /// Ignition off (F17).
    AccOff,
    /// Internal backup battery low (F22).
    LowBattery,
    /// Vehicle battery low voltage (F21, device code or server-side fallback).
    ExternalLowVoltage,
    /// Device removal / tamper (F23).
    Removal,
    /// Harsh acceleration (F24).
    HarshAcceleration,
    /// Harsh braking (F24).
    HarshBraking,
    /// Jammer detected (F25). The device alarm code is unknown until field test T1;
    /// see [`JAMMER_ALARM_CODE`].
    Jammer,
    /// Overspeed (F19), server rule or device code `0x06`.
    Overspeed,
    /// Geofence enter (F20).
    GeofenceEnter,
    /// Geofence exit (F20).
    GeofenceExit,
    /// Device connected.
    DeviceOnline,
    /// Device disconnected.
    DeviceOffline,
    /// Fuel / power cut applied (F27, F29).
    FuelCut,
    /// Fuel / power restored (F28, F29).
    FuelRestore,
    /// Anything else (door code `0x14`, device-side fence `0x09`, unknown codes).
    Other,
    /// The vehicle moved after a stop of `min_stop_minutes` (computed).
    TripStart,
    /// A stop reached `min_stop_minutes` and ended the trip (computed).
    TripEnd,
    /// ACC on and stopped for `idle_minutes` (computed).
    Idle,
    /// Driving for `continuous_driving_minutes` without a stop (computed).
    ContinuousDriving,
    /// The odometer crossed a multiple of `maintenance_interval_km` (computed).
    MaintenanceDue,
}

/// Event severity (`docs/api.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Needs immediate attention.
    Critical,
    /// Needs attention.
    Warning,
    /// Informational.
    Info,
}

/// Error returned when parsing an unknown event type string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown event type: {0}")]
pub struct UnknownEventType(pub String);

impl EventType {
    /// All event types, in the order of `docs/api.md`.
    pub const ALL: [EventType; 24] = [
        EventType::Sos,
        EventType::PowerCut,
        EventType::Vibration,
        EventType::AccOn,
        EventType::AccOff,
        EventType::LowBattery,
        EventType::ExternalLowVoltage,
        EventType::Removal,
        EventType::HarshAcceleration,
        EventType::HarshBraking,
        EventType::Jammer,
        EventType::Overspeed,
        EventType::GeofenceEnter,
        EventType::GeofenceExit,
        EventType::DeviceOnline,
        EventType::DeviceOffline,
        EventType::FuelCut,
        EventType::FuelRestore,
        EventType::Other,
        EventType::TripStart,
        EventType::TripEnd,
        EventType::Idle,
        EventType::ContinuousDriving,
        EventType::MaintenanceDue,
    ];

    /// The API string, for example `"external_low_voltage"`.
    pub const fn as_str(self) -> &'static str {
        match self {
            EventType::Sos => "sos",
            EventType::PowerCut => "power_cut",
            EventType::Vibration => "vibration",
            EventType::AccOn => "acc_on",
            EventType::AccOff => "acc_off",
            EventType::LowBattery => "low_battery",
            EventType::ExternalLowVoltage => "external_low_voltage",
            EventType::Removal => "removal",
            EventType::HarshAcceleration => "harsh_acceleration",
            EventType::HarshBraking => "harsh_braking",
            EventType::Jammer => "jammer",
            EventType::Overspeed => "overspeed",
            EventType::GeofenceEnter => "geofence_enter",
            EventType::GeofenceExit => "geofence_exit",
            EventType::DeviceOnline => "device_online",
            EventType::DeviceOffline => "device_offline",
            EventType::FuelCut => "fuel_cut",
            EventType::FuelRestore => "fuel_restore",
            EventType::Other => "other",
            EventType::TripStart => "trip_start",
            EventType::TripEnd => "trip_end",
            EventType::Idle => "idle",
            EventType::ContinuousDriving => "continuous_driving",
            EventType::MaintenanceDue => "maintenance_due",
        }
    }

    /// Severity per `docs/api.md`.
    pub const fn severity(self) -> Severity {
        match self {
            EventType::Sos
            | EventType::PowerCut
            | EventType::Removal
            | EventType::Jammer
            | EventType::FuelCut => Severity::Critical,
            EventType::Vibration
            | EventType::LowBattery
            | EventType::ExternalLowVoltage
            | EventType::Overspeed
            | EventType::HarshAcceleration
            | EventType::HarshBraking
            | EventType::GeofenceEnter
            | EventType::GeofenceExit
            | EventType::DeviceOffline
            | EventType::Idle
            | EventType::ContinuousDriving
            | EventType::MaintenanceDue => Severity::Warning,
            EventType::AccOn
            | EventType::AccOff
            | EventType::DeviceOnline
            | EventType::FuelRestore
            | EventType::Other
            | EventType::TripStart
            | EventType::TripEnd => Severity::Info,
        }
    }

    /// Spanish label used in report files.
    pub const fn label_es(self) -> &'static str {
        match self {
            EventType::Sos => "SOS",
            EventType::PowerCut => "Corte de alimentación",
            EventType::Vibration => "Vibración",
            EventType::AccOn => "Encendido",
            EventType::AccOff => "Apagado",
            EventType::LowBattery => "Batería interna baja",
            EventType::ExternalLowVoltage => "Batería del vehículo baja",
            EventType::Removal => "Retiro del equipo",
            EventType::HarshAcceleration => "Aceleración brusca",
            EventType::HarshBraking => "Frenado brusco",
            EventType::Jammer => "Inhibidor de señal",
            EventType::Overspeed => "Exceso de velocidad",
            EventType::GeofenceEnter => "Entrada a geocerca",
            EventType::GeofenceExit => "Salida de geocerca",
            EventType::DeviceOnline => "Equipo en línea",
            EventType::DeviceOffline => "Equipo sin conexión",
            EventType::FuelCut => "Corte de combustible",
            EventType::FuelRestore => "Combustible restablecido",
            EventType::Other => "Otro",
            EventType::TripStart => "Inicio de viaje",
            EventType::TripEnd => "Fin de viaje",
            EventType::Idle => "Ralentí prolongado",
            EventType::ContinuousDriving => "Conducción continua",
            EventType::MaintenanceDue => "Mantenimiento por km",
        }
    }
}

impl fmt::Display for EventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for EventType {
    type Err = UnknownEventType;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        EventType::ALL
            .into_iter()
            .find(|t| t.as_str() == s)
            .ok_or_else(|| UnknownEventType(s.to_owned()))
    }
}

impl Severity {
    /// The API string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Severity::Critical => "critical",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }

    /// Spanish label used in report files.
    pub const fn label_es(self) -> &'static str {
        match self {
            Severity::Critical => "Crítica",
            Severity::Warning => "Advertencia",
            Severity::Info => "Informativa",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Device alarm code of the jammer alarm (F25).
///
/// **Unknown until field test T1**: the vendor protocol document lists no code for it.
/// Fill this in once T1 captures a real jammer alarm; [`event_from_alarm_code`] then maps
/// it to [`EventType::Jammer`] before any other mapping.
pub const JAMMER_ALARM_CODE: Option<u8> = None;

/// Every alarm code of `docs/c902-device.md` §5 and its event (`None` = normal, no event).
///
/// Device-side fence codes carry no geofence id: `0x04` / `0x05` map to
/// enter / exit, `0x09` ("out of fence") to [`EventType::Other`]. Door (`0x14`) is not
/// wired on the 8-wire unit and maps to [`EventType::Other`].
pub const ALARM_CODES: &[(u8, Option<EventType>)] = &[
    (0x00, None),
    (0x01, Some(EventType::Sos)),
    (0x02, Some(EventType::PowerCut)),
    (0x03, Some(EventType::Vibration)),
    (0x04, Some(EventType::GeofenceEnter)),
    (0x05, Some(EventType::GeofenceExit)),
    (0x06, Some(EventType::Overspeed)),
    (0x09, Some(EventType::Other)),
    (0x0E, Some(EventType::ExternalLowVoltage)),
    (0x13, Some(EventType::Removal)),
    (0x14, Some(EventType::Other)),
    (0x19, Some(EventType::LowBattery)),
    (0xF0, Some(EventType::HarshAcceleration)),
    (0xF1, Some(EventType::HarshBraking)),
    (0xFE, Some(EventType::AccOn)),
    (0xFF, Some(EventType::AccOff)),
];

/// Maps an alarm code of packet `0x16` (or `0x26`) to an event type.
///
/// `0x00` (normal) yields `None`. Codes not listed in [`ALARM_CODES`] yield
/// [`EventType::Other`] so nothing the device reports is dropped silently; keep the raw
/// code in the event details.
pub fn event_from_alarm_code(code: u8) -> Option<EventType> {
    if JAMMER_ALARM_CODE == Some(code) {
        return Some(EventType::Jammer);
    }
    ALARM_CODES
        .iter()
        .find(|(c, _)| *c == code)
        .map_or(Some(EventType::Other), |(_, event)| *event)
}

/// Maps the alarm bits (5–3) of the heartbeat terminal-info byte to an event type.
///
/// `100` SOS, `011` low battery, `010` power cut, `001` shock (vibration), `000` normal
/// (`None`). The undocumented values `101`–`111` yield [`EventType::Other`].
pub fn event_from_terminal_info(info: u8) -> Option<EventType> {
    match (info >> 3) & 0b111 {
        0b000 => None,
        0b001 => Some(EventType::Vibration),
        0b010 => Some(EventType::PowerCut),
        0b011 => Some(EventType::LowBattery),
        0b100 => Some(EventType::Sos),
        _ => Some(EventType::Other),
    }
}

/// An event produced by a rule, ready to be stored (the store assigns `id`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewEvent {
    /// Device.
    pub device_id: DeviceId,
    /// Event time (device time of the triggering position or packet).
    pub time: DateTime<Utc>,
    /// Event type.
    #[serde(rename = "type")]
    pub event_type: EventType,
    /// Severity, always `event_type.severity()`.
    pub severity: Severity,
    /// Latitude, when known.
    pub lat: Option<f64>,
    /// Longitude, when known.
    pub lon: Option<f64>,
    /// Type-specific details, an object (`{}` when empty).
    pub details: serde_json::Value,
}

impl NewEvent {
    /// A new event without position and with empty details.
    pub fn new(device_id: DeviceId, time: DateTime<Utc>, event_type: EventType) -> Self {
        Self {
            device_id,
            time,
            event_type,
            severity: event_type.severity(),
            lat: None,
            lon: None,
            details: serde_json::Value::Object(serde_json::Map::new()),
        }
    }

    /// Sets the position.
    pub fn with_position(mut self, lat: f64, lon: f64) -> Self {
        self.lat = Some(lat);
        self.lon = Some(lon);
        self
    }

    /// Sets the details object.
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = details;
        self
    }
}

/// A stored event, as in the `Event` model of `docs/api.md`. Input of the reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventRecord {
    /// Event id.
    pub id: i64,
    /// Device.
    pub device_id: DeviceId,
    /// Event time.
    pub time: DateTime<Utc>,
    /// Event type.
    #[serde(rename = "type")]
    pub event_type: EventType,
    /// Severity.
    pub severity: Severity,
    /// Latitude, when known.
    #[serde(default)]
    pub lat: Option<f64>,
    /// Longitude, when known.
    #[serde(default)]
    pub lon: Option<f64>,
    /// Type-specific details.
    #[serde(default)]
    pub details: serde_json::Value,
    /// When an operator acknowledged it.
    #[serde(default)]
    pub acknowledged_at: Option<DateTime<Utc>>,
    /// Who acknowledged it.
    #[serde(default)]
    pub acknowledged_by: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serde_strings_match_api_contract() {
        let api = [
            "sos",
            "power_cut",
            "vibration",
            "acc_on",
            "acc_off",
            "low_battery",
            "external_low_voltage",
            "removal",
            "harsh_acceleration",
            "harsh_braking",
            "jammer",
            "overspeed",
            "geofence_enter",
            "geofence_exit",
            "device_online",
            "device_offline",
            "fuel_cut",
            "fuel_restore",
            "other",
            "trip_start",
            "trip_end",
            "idle",
            "continuous_driving",
            "maintenance_due",
        ];
        assert_eq!(EventType::ALL.len(), api.len());
        for (t, s) in EventType::ALL.iter().zip(api) {
            assert_eq!(serde_json::to_value(t).unwrap(), serde_json::json!(s));
            assert_eq!(t.as_str(), s);
            assert_eq!(s.parse::<EventType>().unwrap(), *t);
            assert_eq!(
                serde_json::from_value::<EventType>(serde_json::json!(s)).unwrap(),
                *t
            );
        }
        assert_eq!(
            "nope".parse::<EventType>(),
            Err(UnknownEventType("nope".into()))
        );
    }

    #[test]
    fn severities_match_api_contract() {
        use EventType::*;
        let critical = [Sos, PowerCut, Removal, Jammer, FuelCut];
        let warning = [
            Vibration,
            LowBattery,
            ExternalLowVoltage,
            Overspeed,
            HarshAcceleration,
            HarshBraking,
            GeofenceEnter,
            GeofenceExit,
            DeviceOffline,
            Idle,
            ContinuousDriving,
            MaintenanceDue,
        ];
        for t in EventType::ALL {
            let expected = if critical.contains(&t) {
                Severity::Critical
            } else if warning.contains(&t) {
                Severity::Warning
            } else {
                Severity::Info
            };
            assert_eq!(t.severity(), expected, "{t}");
        }
        assert_eq!(
            serde_json::to_value(Severity::Critical).unwrap(),
            serde_json::json!("critical")
        );
    }

    #[test]
    fn alarm_code_table_covers_every_code_of_device_doc() {
        use EventType::*;
        // docs/c902-device.md §5 "Alarm code", in document order.
        let doc: [(u8, Option<EventType>); 16] = [
            (0x00, None),
            (0x01, Some(Sos)),
            (0x02, Some(PowerCut)),
            (0x03, Some(Vibration)),
            (0x04, Some(GeofenceEnter)),
            (0x05, Some(GeofenceExit)),
            (0x06, Some(Overspeed)),
            (0x09, Some(Other)),
            (0x0E, Some(ExternalLowVoltage)),
            (0x13, Some(Removal)),
            (0x14, Some(Other)),
            (0x19, Some(LowBattery)),
            (0xF0, Some(HarshAcceleration)),
            (0xF1, Some(HarshBraking)),
            (0xFE, Some(AccOn)),
            (0xFF, Some(AccOff)),
        ];
        assert_eq!(ALARM_CODES, &doc[..]);
        for (code, expected) in doc {
            assert_eq!(event_from_alarm_code(code), expected, "code {code:#04x}");
        }
        // Undocumented codes are kept as `other`, never dropped.
        assert_eq!(event_from_alarm_code(0x07), Some(Other));
        assert_eq!(event_from_alarm_code(0x80), Some(Other));
    }

    #[test]
    fn jammer_code_is_unknown_until_field_test() {
        assert_eq!(JAMMER_ALARM_CODE, None);
        assert_eq!(EventType::Jammer.severity(), Severity::Critical);
    }

    #[test]
    fn heartbeat_terminal_info_alarm_bits() {
        // Bits 5-3; other bits (fuel cut, GPS, charging, ACC, armed) are ignored.
        assert_eq!(event_from_terminal_info(0b0000_0000), None);
        assert_eq!(event_from_terminal_info(0x44), None); // verified heartbeat example
        assert_eq!(event_from_terminal_info(0b0010_0000), Some(EventType::Sos));
        assert_eq!(
            event_from_terminal_info(0b0001_1000),
            Some(EventType::LowBattery)
        );
        assert_eq!(
            event_from_terminal_info(0b0001_0000),
            Some(EventType::PowerCut)
        );
        assert_eq!(
            event_from_terminal_info(0b0000_1000),
            Some(EventType::Vibration)
        );
        assert_eq!(event_from_terminal_info(0b1110_0111), Some(EventType::Sos));
        assert_eq!(
            event_from_terminal_info(0b0010_1000),
            Some(EventType::Other)
        );
    }

    #[test]
    fn new_event_serializes_like_api_event() {
        let t = DateTime::parse_from_rfc3339("2026-12-11T15:04:05Z")
            .unwrap()
            .with_timezone(&Utc);
        let e = NewEvent::new(1, t, EventType::Overspeed)
            .with_position(-16.5, -68.15)
            .with_details(serde_json::json!({"speed_kmh": 95.0, "limit_kmh": 80.0}));
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({
                "device_id": 1, "time": "2026-12-11T15:04:05Z", "type": "overspeed",
                "severity": "warning", "lat": -16.5, "lon": -68.15,
                "details": {"speed_kmh": 95.0, "limit_kmh": 80.0}
            })
        );
    }
}
