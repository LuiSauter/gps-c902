//! Public row and model types.
//!
//! Every type that the API returns serializes to exactly the JSON fields of
//! `docs/api.md`. Storage-only columns are kept on the structs for server use
//! but are marked `skip_serializing`.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{FromRow, Row};

/// A text value that is not one of the allowed values of a text enum.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {kind}: {value:?}")]
pub struct ParseEnumError {
    pub kind: &'static str,
    pub value: String,
}

/// Declares an enum stored as `TEXT` (with a `CHECK` in the schema) and
/// serialized as the same snake_case string.
macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $($(#[$vmeta])* #[serde(rename = $text)] $variant),+
        }

        impl $name {
            /// Every value, in declaration order.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// The stored and serialized text.
            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl std::str::FromStr for $name {
            type Err = ParseEnumError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($text => Ok($name::$variant),)+
                    _ => Err(ParseEnumError { kind: stringify!($name), value: s.to_owned() }),
                }
            }
        }

        impl sqlx::Type<sqlx::Postgres> for $name {
            fn type_info() -> sqlx::postgres::PgTypeInfo {
                <&str as sqlx::Type<sqlx::Postgres>>::type_info()
            }

            fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
                <&str as sqlx::Type<sqlx::Postgres>>::compatible(ty)
            }
        }

        impl<'q> sqlx::Encode<'q, sqlx::Postgres> for $name {
            fn encode_by_ref(
                &self,
                buf: &mut sqlx::postgres::PgArgumentBuffer,
            ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
                <&str as sqlx::Encode<sqlx::Postgres>>::encode(self.as_str(), buf)
            }
        }

        impl<'r> sqlx::Decode<'r, sqlx::Postgres> for $name {
            fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
                let text = <&str as sqlx::Decode<sqlx::Postgres>>::decode(value)?;
                Ok(text.parse::<$name>()?)
            }
        }
    };
}

text_enum! {
    /// User role (`docs/api.md` Roles).
    Role { Viewer => "viewer", Operator => "operator" }
}

text_enum! {
    /// Raw packet direction relative to the server.
    Direction { In => "in", Out => "out" }
}

text_enum! {
    /// Position source.
    PositionSource { Gps => "gps", Lbs => "lbs" }
}

text_enum! {
    /// Event severity.
    Severity { Critical => "critical", Warning => "warning", Info => "info" }
}

text_enum! {
    /// Event types of `docs/api.md`.
    EventType {
        Sos => "sos",
        PowerCut => "power_cut",
        Vibration => "vibration",
        AccOn => "acc_on",
        AccOff => "acc_off",
        LowBattery => "low_battery",
        ExternalLowVoltage => "external_low_voltage",
        Removal => "removal",
        HarshAcceleration => "harsh_acceleration",
        HarshBraking => "harsh_braking",
        Jammer => "jammer",
        Overspeed => "overspeed",
        GeofenceEnter => "geofence_enter",
        GeofenceExit => "geofence_exit",
        DeviceOnline => "device_online",
        DeviceOffline => "device_offline",
        FuelCut => "fuel_cut",
        FuelRestore => "fuel_restore",
        Other => "other",
        TripStart => "trip_start",
        TripEnd => "trip_end",
        Idle => "idle",
        ContinuousDriving => "continuous_driving",
        MaintenanceDue => "maintenance_due",
    }
}

impl EventType {
    /// Severity defined by `docs/api.md` for this event type.
    pub fn severity(self) -> Severity {
        use EventType::*;
        match self {
            Sos | PowerCut | Removal | Jammer | FuelCut => Severity::Critical,
            Vibration | LowBattery | ExternalLowVoltage | Overspeed | HarshAcceleration
            | HarshBraking | GeofenceEnter | GeofenceExit | DeviceOffline | Idle
            | ContinuousDriving | MaintenanceDue => Severity::Warning,
            AccOn | AccOff | DeviceOnline | FuelRestore | Other | TripStart | TripEnd => {
                Severity::Info
            }
        }
    }
}

text_enum! {
    /// Command lifecycle (design rule 5).
    CommandStatus {
        Pending => "pending",
        Sent => "sent",
        Acknowledged => "acknowledged",
        Failed => "failed",
        Expired => "expired",
    }
}

text_enum! {
    /// Geofence shape.
    GeofenceKind { Polygon => "polygon", Circle => "circle" }
}

text_enum! {
    /// Device-side alarm delivery mode in a [`ConfigProfile`].
    AlarmMode { Gprs => "gprs", GprsSms => "gprs_sms", GprsSmsCall => "gprs_sms_call" }
}

/// Final state of a command whose device reply arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOutcome {
    Acknowledged,
    Failed,
}

impl CommandOutcome {
    pub fn status(self) -> CommandStatus {
        match self {
            CommandOutcome::Acknowledged => CommandStatus::Acknowledged,
            CommandOutcome::Failed => CommandStatus::Failed,
        }
    }
}

// ------------------------------------------------------------------ users

/// `User` model (never carries the password hash).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct User {
    pub id: i64,
    /// Login e-mail address (unique without regard to case).
    pub email: String,
    pub role: Role,
    pub created_at: DateTime<Utc>,
}

/// A user with its password hash, for login verification only.
#[derive(Debug, Clone, FromRow)]
pub struct UserCredentials {
    #[sqlx(flatten)]
    pub user: User,
    pub password_hash: String,
}

/// A login session. The raw token never reaches the store; only its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: i64,
    pub user_id: i64,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

/// A valid session joined with its user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionWithUser {
    pub session: Session,
    pub user: User,
}

impl<'r> FromRow<'r, PgRow> for SessionWithUser {
    fn from_row(row: &'r PgRow) -> sqlx::Result<Self> {
        Ok(SessionWithUser {
            session: Session {
                id: row.try_get("session_id")?,
                user_id: row.try_get("user_id")?,
                created_at: row.try_get("session_created_at")?,
                expires_at: row.try_get("expires_at")?,
                last_seen_at: row.try_get("last_seen_at")?,
            },
            user: User {
                id: row.try_get("user_id")?,
                email: row.try_get("email")?,
                role: row.try_get("role")?,
                created_at: row.try_get("user_created_at")?,
            },
        })
    }
}

// ------------------------------------------------------------------ devices

/// One device-side alarm in a [`ConfigProfile`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlarmSetting {
    pub enabled: bool,
    pub mode: AlarmMode,
}

impl Default for AlarmSetting {
    fn default() -> Self {
        AlarmSetting {
            enabled: true,
            mode: AlarmMode::Gprs,
        }
    }
}

/// Device-side alarms in a [`ConfigProfile`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ProfileAlarms {
    pub vibration: AlarmSetting,
    pub power_cut: AlarmSetting,
    pub acc_on: AlarmSetting,
    pub acc_off: AlarmSetting,
    pub sos: AlarmSetting,
}

/// `ConfigProfile` of `docs/api.md`. `Default` is the profile of a new device
/// and equals the `devices.profile` column default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigProfile {
    pub timer_acc_on_secs: u32,
    pub timer_acc_off_secs: u32,
    pub alarms: ProfileAlarms,
    pub center_numbers: Vec<String>,
    pub v3_protocol: bool,
    pub ext_voltage_report: bool,
    pub iccid_report: bool,
    pub timezone: String,
    pub overspeed_kmh: Option<u32>,
}

impl Default for ConfigProfile {
    fn default() -> Self {
        ConfigProfile {
            timer_acc_on_secs: 10,
            timer_acc_off_secs: 300,
            alarms: ProfileAlarms::default(),
            center_numbers: Vec::new(),
            v3_protocol: true,
            ext_voltage_report: true,
            iccid_report: true,
            timezone: "W,4,0".to_owned(),
            overspeed_kmh: Some(80),
        }
    }
}

/// `Device` model with its latest position and status.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Device {
    pub id: i64,
    pub imei: String,
    pub name: String,
    pub plate: String,
    pub sim_phone: String,
    pub iccid: Option<String>,
    #[serde(skip_serializing)]
    pub imsi: Option<String>,
    pub operator: String,
    pub notes: String,
    pub online: bool,
    pub last_seen_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing)]
    pub last_login_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing)]
    pub firmware_version: Option<String>,
    pub last_position: Option<Position>,
    pub status: Option<DeviceStatus>,
    pub profile: ConfigProfile,
    #[serde(skip_serializing)]
    pub profile_updated_at: DateTime<Utc>,
    pub profile_applied_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl Device {
    /// True when the current profile has not been applied to the device yet
    /// (never applied, or changed after the last apply).
    pub fn profile_pending(&self) -> bool {
        self.profile_applied_at
            .is_none_or(|applied| applied < self.profile_updated_at)
    }
}

impl<'r> FromRow<'r, PgRow> for Device {
    fn from_row(row: &'r PgRow) -> sqlx::Result<Self> {
        let profile: Json<ConfigProfile> = row.try_get("profile")?;
        let last_position: Option<Json<Position>> = row.try_get("last_position")?;
        let status: Option<Json<DeviceStatus>> = row.try_get("status")?;
        Ok(Device {
            id: row.try_get("id")?,
            imei: row.try_get("imei")?,
            name: row.try_get("name")?,
            plate: row.try_get("plate")?,
            sim_phone: row.try_get("sim_phone")?,
            iccid: row.try_get("iccid")?,
            imsi: row.try_get("imsi")?,
            operator: row.try_get("operator")?,
            notes: row.try_get("notes")?,
            online: row.try_get("online")?,
            last_seen_at: row.try_get("last_seen_at")?,
            last_login_at: row.try_get("last_login_at")?,
            firmware_version: row.try_get("firmware_version")?,
            last_position: last_position.map(|p| p.0),
            status: status.map(|s| s.0),
            profile: profile.0,
            profile_updated_at: row.try_get("profile_updated_at")?,
            profile_applied_at: row.try_get("profile_applied_at")?,
            created_at: row.try_get("created_at")?,
        })
    }
}

/// Fields of `POST /api/devices`. Deserializable from the request body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct NewDevice {
    pub imei: String,
    pub name: String,
    pub plate: String,
    pub sim_phone: String,
    pub operator: String,
    pub notes: String,
    /// `None` = the default profile.
    pub profile: Option<ConfigProfile>,
}

/// Fields of `PATCH /api/devices/{id}`; `None` leaves a field unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DevicePatch {
    pub imei: Option<String>,
    pub name: Option<String>,
    pub plate: Option<String>,
    pub sim_phone: Option<String>,
    pub operator: Option<String>,
    pub notes: Option<String>,
    pub profile: Option<ConfigProfile>,
}

/// An unknown IMEI that connected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct QuarantineEntry {
    pub imei: String,
    pub first_seen: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
    pub packet_count: i64,
    pub remote_addr: Option<String>,
}

// ------------------------------------------------------------------ raw packets

/// A stored raw frame.
#[derive(Debug, Clone, PartialEq, Eq, FromRow)]
pub struct RawPacket {
    pub id: i64,
    pub imei: Option<String>,
    pub received_at: DateTime<Utc>,
    pub remote_addr: Option<String>,
    pub direction: Direction,
    pub bytes: Vec<u8>,
    pub decoded: bool,
    pub error: Option<String>,
}

impl RawPacket {
    /// Cursor that continues a [`crate::Store::raw_packets_page`] scan after this packet.
    pub fn cursor(&self) -> RawCursor {
        RawCursor {
            received_at: self.received_at,
            id: self.id,
        }
    }
}

/// A raw frame to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRawPacket {
    /// `None` before the login packet identified the device.
    pub imei: Option<String>,
    pub received_at: DateTime<Utc>,
    pub remote_addr: Option<String>,
    pub direction: Direction,
    pub bytes: Vec<u8>,
    pub decoded: bool,
    pub error: Option<String>,
}

/// Keyset position in a raw packet scan, ordered by `(received_at, id)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawCursor {
    pub received_at: DateTime<Utc>,
    pub id: i64,
}

// ------------------------------------------------------------------ positions

/// `Position` model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, FromRow)]
pub struct Position {
    #[serde(skip_serializing)]
    pub id: i64,
    pub device_id: i64,
    pub device_time: DateTime<Utc>,
    pub server_time: DateTime<Utc>,
    pub lat: f64,
    pub lon: f64,
    pub speed_kmh: i16,
    pub course: i16,
    pub satellites: i16,
    pub valid_fix: bool,
    pub source: PositionSource,
    pub acc: Option<bool>,
    pub mileage_km: Option<f64>,
    pub reupload: bool,
    pub upload_mode: Option<i16>,
    #[serde(skip_serializing)]
    pub mcc: Option<i32>,
    #[serde(skip_serializing)]
    pub mnc: Option<i32>,
    #[serde(skip_serializing)]
    pub lac: Option<i32>,
    #[serde(skip_serializing)]
    pub cell_id: Option<i64>,
    pub address: Option<String>,
    #[serde(skip_serializing)]
    pub serial: i32,
}

/// A decoded position to store. `(device_id, device_time, serial)` is its
/// idempotency key.
#[derive(Debug, Clone, PartialEq)]
pub struct NewPosition {
    pub device_id: i64,
    pub device_time: DateTime<Utc>,
    pub server_time: DateTime<Utc>,
    pub lat: f64,
    pub lon: f64,
    pub speed_kmh: i16,
    pub course: i16,
    pub satellites: i16,
    pub valid_fix: bool,
    pub source: PositionSource,
    pub acc: Option<bool>,
    pub mileage_km: Option<f64>,
    pub reupload: bool,
    pub upload_mode: Option<i16>,
    pub mcc: Option<i32>,
    pub mnc: Option<i32>,
    pub lac: Option<i32>,
    pub cell_id: Option<i64>,
    pub address: Option<String>,
    pub serial: i32,
}

/// Result of an upsert: the stored row and whether it was new.
#[derive(Debug, Clone, PartialEq)]
pub struct Upserted<T> {
    pub row: T,
    /// `true` when the row was inserted, `false` when an existing row was updated.
    pub inserted: bool,
}

// ------------------------------------------------------------------ status

/// `DeviceStatus` model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, FromRow)]
pub struct DeviceStatus {
    #[serde(skip_serializing)]
    pub id: i64,
    pub device_id: i64,
    pub time: DateTime<Utc>,
    pub acc: bool,
    pub fuel_cut: bool,
    pub charging: bool,
    pub gps_tracking: bool,
    pub armed: bool,
    pub battery_level: i16,
    pub gsm_level: i16,
    pub external_voltage: Option<f64>,
    #[serde(skip_serializing)]
    pub alarm_code: Option<i16>,
}

/// A decoded heartbeat or alarm status to store.
#[derive(Debug, Clone, PartialEq)]
pub struct NewStatus {
    pub device_id: i64,
    pub time: DateTime<Utc>,
    pub acc: bool,
    pub fuel_cut: bool,
    pub charging: bool,
    pub gps_tracking: bool,
    pub armed: bool,
    pub battery_level: i16,
    pub gsm_level: i16,
    pub external_voltage: Option<f64>,
    pub alarm_code: Option<i16>,
}

// ------------------------------------------------------------------ events

/// `Event` model.
#[derive(Debug, Clone, PartialEq, Serialize, FromRow)]
pub struct Event {
    pub id: i64,
    pub device_id: i64,
    pub time: DateTime<Utc>,
    #[serde(rename = "type")]
    #[sqlx(rename = "type")]
    pub event_type: EventType,
    pub severity: Severity,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub details: Value,
    #[serde(skip_serializing)]
    pub dedup_key: Option<String>,
    #[serde(skip_serializing)]
    pub created_at: DateTime<Utc>,
    pub acknowledged_at: Option<DateTime<Utc>>,
    pub acknowledged_by: Option<String>,
}

/// An event to store. Severity follows [`EventType::severity`].
#[derive(Debug, Clone, PartialEq)]
pub struct NewEvent {
    pub device_id: i64,
    pub time: DateTime<Utc>,
    pub event_type: EventType,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub details: Value,
    /// Events of the same device with the same key collapse into the first
    /// one. Embed the dedup window in the key (see [`dedup_window_key`]) or use
    /// a packet identity (device time + serial) for replay idempotency.
    /// `None` never collapses.
    pub dedup_key: Option<String>,
}

/// Builds a dedup key that collapses events of `event_type` within fixed
/// windows of `window_secs` seconds (`"<type>:<window start epoch>"`).
/// Two events just across a window boundary are not collapsed.
pub fn dedup_window_key(event_type: EventType, time: DateTime<Utc>, window_secs: i64) -> String {
    let window = window_secs.max(1);
    let start = time.timestamp().div_euclid(window) * window;
    format!("{}:{start}", event_type.as_str())
}

/// Filters of `GET /api/events`. Results are newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct EventFilter {
    /// Inclusive.
    pub from: DateTime<Utc>,
    /// Exclusive.
    pub to: DateTime<Utc>,
    pub device_id: Option<i64>,
    pub event_type: Option<EventType>,
    pub unacknowledged_only: bool,
    pub limit: i64,
}

// ------------------------------------------------------------------ commands

/// `Command` model.
#[derive(Debug, Clone, PartialEq, Serialize, FromRow)]
pub struct Command {
    pub id: i64,
    pub device_id: i64,
    #[serde(rename = "type")]
    #[sqlx(rename = "type")]
    pub kind: String,
    pub params: Value,
    pub text: String,
    pub status: CommandStatus,
    #[serde(skip_serializing)]
    pub server_flag: Option<i64>,
    pub requested_by: String,
    pub requested_at: DateTime<Utc>,
    pub sent_at: Option<DateTime<Utc>>,
    pub replied_at: Option<DateTime<Utc>>,
    pub reply: Option<String>,
    pub error: Option<String>,
    #[serde(skip_serializing)]
    pub expires_at: DateTime<Utc>,
}

/// Command types that act on the vehicle (fuel / engine cut and restore). They are only
/// accepted for an online device and are never delivered late (see
/// [`crate::Store::expire_engine_commands`]).
pub const ENGINE_COMMAND_KINDS: &[&str] = &["engine_cut", "engine_restore"];

/// A command to queue as `pending`.
#[derive(Debug, Clone, PartialEq)]
pub struct NewCommand {
    pub device_id: i64,
    /// Command type, for example `engine_cut` (`docs/api.md`).
    pub kind: String,
    pub params: Value,
    /// Exact text sent in the `0x80` packet.
    pub text: String,
    pub requested_by: String,
    pub requested_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

// ------------------------------------------------------------------ geofences

/// A WGS84 point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

fn default_color() -> String {
    "#3b82f6".to_owned()
}

/// `Geofence` model.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Geofence {
    pub id: i64,
    pub name: String,
    pub kind: GeofenceKind,
    /// Polygon ring as `[lon, lat]` pairs; empty for circles.
    pub coordinates: Vec<[f64; 2]>,
    pub center: Option<LatLon>,
    pub radius_m: Option<f64>,
    pub color: String,
    /// Empty = all devices.
    pub device_ids: Vec<i64>,
}

impl<'r> FromRow<'r, PgRow> for Geofence {
    fn from_row(row: &'r PgRow) -> sqlx::Result<Self> {
        let coordinates: Json<Vec<[f64; 2]>> = row.try_get("coordinates")?;
        let center_lat: Option<f64> = row.try_get("center_lat")?;
        let center_lon: Option<f64> = row.try_get("center_lon")?;
        Ok(Geofence {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            kind: row.try_get("kind")?,
            coordinates: coordinates.0,
            center: center_lat
                .zip(center_lon)
                .map(|(lat, lon)| LatLon { lat, lon }),
            radius_m: row.try_get("radius_m")?,
            color: row.try_get("color")?,
            device_ids: row.try_get("device_ids")?,
        })
    }
}

/// A geofence without `id`: the body of `POST /api/geofences`, and the full
/// replacement used by [`crate::Store::update_geofence`] (the API merges a
/// partial `PATCH` into the current geofence first).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeofenceInput {
    pub name: String,
    pub kind: GeofenceKind,
    #[serde(default)]
    pub coordinates: Vec<[f64; 2]>,
    #[serde(default)]
    pub center: Option<LatLon>,
    #[serde(default)]
    pub radius_m: Option<f64>,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub device_ids: Vec<i64>,
}

impl From<Geofence> for GeofenceInput {
    fn from(g: Geofence) -> Self {
        GeofenceInput {
            name: g.name,
            kind: g.kind,
            coordinates: g.coordinates,
            center: g.center,
            radius_m: g.radius_m,
            color: g.color,
            device_ids: g.device_ids,
        }
    }
}

/// Whether a device is inside a geofence, and since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, FromRow)]
pub struct GeofenceState {
    pub device_id: i64,
    pub geofence_id: i64,
    pub inside: bool,
    pub since: DateTime<Utc>,
}

// ------------------------------------------------------------------ settings

/// `Settings` model (single row). The API omits `command_password` for viewers.
///
/// The last seven fields are the fleet-wide navigation event thresholds
/// (`docs/api.md`, "Navigation events").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Settings {
    pub engine_cut_max_speed_kmh: i32,
    pub command_password: String,
    pub apn: String,
    pub server_domain: String,
    pub server_port: i32,
    pub harsh_accel_kmh_per_s: i32,
    pub harsh_brake_kmh_per_s: i32,
    pub stop_speed_kmh: i32,
    pub min_stop_minutes: i32,
    pub idle_minutes: i32,
    pub continuous_driving_minutes: i32,
    pub maintenance_interval_km: i32,
}

/// Body of `PATCH /api/settings`; `None` leaves a field unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SettingsPatch {
    pub engine_cut_max_speed_kmh: Option<i32>,
    pub command_password: Option<String>,
    pub apn: Option<String>,
    pub server_domain: Option<String>,
    pub server_port: Option<i32>,
    pub harsh_accel_kmh_per_s: Option<i32>,
    pub harsh_brake_kmh_per_s: Option<i32>,
    pub stop_speed_kmh: Option<i32>,
    pub min_stop_minutes: Option<i32>,
    pub idle_minutes: Option<i32>,
    pub continuous_driving_minutes: Option<i32>,
    pub maintenance_interval_km: Option<i32>,
}

// ------------------------------------------------------------------ push, cells, audit

/// A browser push subscription.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct PushSubscription {
    pub id: i64,
    pub user_id: i64,
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub created_at: DateTime<Utc>,
}

/// A cell tower location (OpenCellID).
#[derive(Debug, Clone, PartialEq, Serialize, FromRow)]
pub struct CellTower {
    pub mcc: i32,
    pub mnc: i32,
    pub lac: i32,
    pub cell_id: i64,
    pub radio: String,
    pub lat: f64,
    pub lon: f64,
    pub range_m: i32,
    pub samples: i32,
}

/// Counters of a cell tower import.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CellImportStats {
    /// Data rows read (header excluded).
    pub rows: u64,
    /// Rows inserted or updated.
    pub imported: u64,
    /// Rows skipped by the MCC filter.
    pub filtered: u64,
    /// Rows that could not be parsed.
    pub invalid: u64,
}

/// An audit log entry.
#[derive(Debug, Clone, PartialEq, Serialize, FromRow)]
pub struct AuditEntry {
    pub id: i64,
    pub time: DateTime<Utc>,
    /// E-mail of the user who acted; `None` for actions of the server itself.
    pub username: Option<String>,
    pub action: String,
    pub target: Option<String>,
    pub details: Value,
}

/// An audit log entry to store.
#[derive(Debug, Clone, PartialEq)]
pub struct NewAudit {
    pub time: DateTime<Utc>,
    /// E-mail of the user who acted; `None` for actions of the server itself.
    pub username: Option<String>,
    pub action: String,
    pub target: Option<String>,
    pub details: Value,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn text_enums_round_trip_and_reject_unknown_values() {
        for role in Role::ALL {
            assert_eq!(role.as_str().parse::<Role>(), Ok(*role));
            assert_eq!(serde_json::to_value(role).unwrap(), role.as_str());
        }
        assert_eq!(
            "admin".parse::<Role>(),
            Err(ParseEnumError {
                kind: "Role",
                value: "admin".into()
            })
        );
        assert_eq!(EventType::ALL.len(), 24);
        assert_eq!(
            serde_json::to_value(AlarmMode::GprsSmsCall).unwrap(),
            "gprs_sms_call"
        );
    }

    #[test]
    fn severity_follows_the_api_contract() {
        let critical = [
            EventType::Sos,
            EventType::PowerCut,
            EventType::Removal,
            EventType::Jammer,
            EventType::FuelCut,
        ];
        for t in EventType::ALL {
            let expected = if critical.contains(t) {
                Severity::Critical
            } else if matches!(
                t,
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
                    | EventType::MaintenanceDue
            ) {
                Severity::Warning
            } else {
                Severity::Info
            };
            assert_eq!(t.severity(), expected, "{t}");
        }
    }

    #[test]
    fn dedup_window_key_buckets_by_window() {
        let at = |s| Utc.with_ymd_and_hms(2026, 12, 11, 15, 0, s).unwrap();
        assert_eq!(
            dedup_window_key(EventType::Sos, at(0), 60),
            dedup_window_key(EventType::Sos, at(59), 60)
        );
        assert_ne!(
            dedup_window_key(EventType::Sos, at(0), 30),
            dedup_window_key(EventType::Sos, at(30), 30)
        );
        assert_ne!(
            dedup_window_key(EventType::Sos, at(0), 60),
            dedup_window_key(EventType::PowerCut, at(0), 60)
        );
    }

    #[test]
    fn default_profile_matches_the_api_example() {
        let v = serde_json::to_value(ConfigProfile::default()).unwrap();
        assert_eq!(v["timer_acc_on_secs"], 10);
        assert_eq!(v["timer_acc_off_secs"], 300);
        assert_eq!(
            v["alarms"]["power_cut"],
            serde_json::json!({"enabled": true, "mode": "gprs"})
        );
        assert_eq!(v["timezone"], "W,4,0");
        assert_eq!(v["overspeed_kmh"], 80);
        assert!(v.get("jammer").is_none(), "no anti-jamming setting");
    }
}
