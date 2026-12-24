//! Pure fleet business logic for the dimax C902 platform (plan tasks T6 and T10).
//!
//! No database, no network, no async: plain functions and small state machines that
//! `crates/server` calls from its pipeline and report endpoints.
//!
//! - [`events`]: event taxonomy of `docs/api.md`, severities, device alarm code and
//!   heartbeat alarm-bit mapping (`docs/c902-device.md` §5).
//! - [`dedup`]: [`AlarmDeduper`] collapses repeated device alarms into one event.
//! - [`plausibility`]: [`PlausibilityFilter`] rejects impossible positions (plan §10).
//! - [`geofence`]: polygon / circle containment and [`GeofenceTracker`] enter/exit.
//! - [`overspeed`]: [`OverspeedTracker`] (F19) with hysteresis.
//! - [`voltage`]: [`LowVoltageMonitor`], vehicle battery low (F21 fallback).
//! - [`engine_cut`]: [`check_engine_cut`] guard (D10, `docs/api.md`).
//! - [`trips`]: trips, stops, engine hours and odometer (F47).
//! - [`navigation`]: [`NavigationTracker`], harsh driving, trips, idling, continuous
//!   driving and maintenance events from the fleet-wide [`NavigationConfig`].
//! - [`reports`]: report rows, the summary aggregator and CSV / XLSX writers (T10).
//!
//! All times are UTC ([`chrono::DateTime<Utc>`]); reports render them in Bolivia time.
#![warn(missing_docs)]

pub mod dedup;
pub mod engine_cut;
pub mod events;
pub mod geodesy;
pub mod geofence;
pub mod navigation;
pub mod overspeed;
pub mod plausibility;
pub mod reports;
pub mod trips;
pub mod voltage;

pub use dedup::{AlarmDeduper, DEFAULT_DEDUP_WINDOW, Dedup, dedup_key};
pub use engine_cut::{
    DEFAULT_ENGINE_CUT_MAX_SPEED_KMH, ENGINE_CUT_FRESHNESS, EngineCutDecision, check_engine_cut,
};
pub use events::{
    ALARM_CODES, EventRecord, EventType, JAMMER_ALARM_CODE, NewEvent, Severity, UnknownEventType,
    event_from_alarm_code, event_from_terminal_info,
};
pub use geodesy::{haversine_m, is_valid_coordinate};
pub use geofence::{
    Geofence, GeofenceError, GeofenceKind, GeofenceTracker, GeofenceTransition, LatLon, Transition,
    point_in_circle, point_in_ring,
};
pub use navigation::{KeyedEvent, NavFix, NavigationConfig, NavigationTracker};
pub use overspeed::{OverspeedConfig, OverspeedTracker, SpeedSample};
pub use plausibility::{
    Candidate, PlausibilityConfig, PlausibilityFilter, PositionSource, RejectReason, Verdict,
};
pub use reports::{
    Cell, GeofenceVisitRow, OverspeedRow, ReportError, ReportKind, ReportRow, ReportRows,
    SummaryRow, UnknownReportKind, format_duration, format_local_time, geofence_visits, la_paz,
    overspeed_rows, summarize, to_csv, to_xlsx,
};
pub use trips::{
    Activity, Place, Stop, TrackPoint, Trip, TripConfig, detect_trips_and_stops, engine_seconds,
    idle_seconds, odometer_km,
};
pub use voltage::{LowVoltageMonitor, NominalSystem, VoltageConfig};

/// Device identifier (`devices.id`, an integer per `docs/api.md`).
pub type DeviceId = i64;

/// Geofence identifier (`geofences.id`).
pub type GeofenceId = i64;
