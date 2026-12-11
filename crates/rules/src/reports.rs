//! Reports (T10): row types for every `GET /api/reports/{kind}`, the summary aggregator
//! and the CSV / XLSX writers.
//!
//! Files use Spanish column headers (D15) and show times in Bolivia time
//! (`America/La_Paz`, a fixed UTC−4 without daylight saving) as `dd/mm/yyyy HH:MM:SS`.
//! JSON rows keep UTC ISO 8601 like the rest of the API.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, FixedOffset, Utc};
use rust_xlsxwriter::{Format, Workbook, XlsxError};
use serde::{Deserialize, Serialize};

use crate::events::{EventRecord, EventType, Severity};
use crate::trips::{Stop, TrackPoint, Trip, TripConfig, detect_trips_and_stops, engine_seconds};
use crate::{DeviceId, GeofenceId};

/// Bolivia's UTC offset in seconds west of Greenwich (UTC−4).
pub const LA_PAZ_WEST_OFFSET_SECS: i32 = 4 * 3600;

/// The `America/La_Paz` offset (fixed UTC−4, no daylight saving).
pub fn la_paz() -> FixedOffset {
    match FixedOffset::west_opt(LA_PAZ_WEST_OFFSET_SECS) {
        Some(offset) => offset,
        None => unreachable!("UTC-4 is a valid offset"),
    }
}

/// Renders a UTC time in Bolivia time as `dd/mm/yyyy HH:MM:SS`.
pub fn format_local_time(time: DateTime<Utc>) -> String {
    time.with_timezone(&la_paz())
        .format("%d/%m/%Y %H:%M:%S")
        .to_string()
}

/// Renders seconds as `HH:MM:SS` (hours may exceed 24; negative counts as 0).
pub fn format_duration(seconds: i64) -> String {
    let s = seconds.max(0);
    format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}

/// Report kinds of `GET /api/reports/{kind}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    /// One [`SummaryRow`] per device.
    Summary,
    /// [`Trip`] rows.
    Trips,
    /// [`Stop`] rows.
    Stops,
    /// [`OverspeedRow`] rows.
    Overspeed,
    /// [`EventRecord`] rows.
    Events,
    /// [`GeofenceVisitRow`] rows.
    GeofenceVisits,
}

/// Error returned when parsing an unknown report kind.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown report kind: {0}")]
pub struct UnknownReportKind(pub String);

impl ReportKind {
    /// All kinds, in the order of `docs/api.md`.
    pub const ALL: [ReportKind; 6] = [
        ReportKind::Summary,
        ReportKind::Trips,
        ReportKind::Stops,
        ReportKind::Overspeed,
        ReportKind::Events,
        ReportKind::GeofenceVisits,
    ];

    /// The path segment, for example `"geofence_visits"`.
    pub const fn as_str(self) -> &'static str {
        match self {
            ReportKind::Summary => "summary",
            ReportKind::Trips => "trips",
            ReportKind::Stops => "stops",
            ReportKind::Overspeed => "overspeed",
            ReportKind::Events => "events",
            ReportKind::GeofenceVisits => "geofence_visits",
        }
    }

    /// Spanish title, used as the XLSX sheet name.
    pub const fn title_es(self) -> &'static str {
        match self {
            ReportKind::Summary => "Resumen",
            ReportKind::Trips => "Viajes",
            ReportKind::Stops => "Paradas",
            ReportKind::Overspeed => "Excesos de velocidad",
            ReportKind::Events => "Eventos",
            ReportKind::GeofenceVisits => "Visitas a geocercas",
        }
    }
}

impl fmt::Display for ReportKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ReportKind {
    type Err = UnknownReportKind;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        ReportKind::ALL
            .into_iter()
            .find(|k| k.as_str() == s)
            .ok_or_else(|| UnknownReportKind(s.to_owned()))
    }
}

/// Summary row, exactly the fields of `docs/api.md`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SummaryRow {
    /// Device.
    pub device_id: DeviceId,
    /// Sum of the trip distances (GPS haversine), km, 2 decimals.
    pub distance_km: f64,
    /// Engine hours (ACC on), 2 decimals.
    pub engine_hours: f64,
    /// Number of trips.
    pub trips: u32,
    /// Number of stops.
    pub stops: u32,
    /// Maximum trip speed, km/h.
    pub max_speed_kmh: f64,
    /// Number of `overspeed` events.
    pub overspeed_count: u32,
    /// Number of `critical` or `warning` events (overspeed included).
    pub alarm_count: u32,
}

/// Overspeed report row, built from `overspeed` events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverspeedRow {
    /// Device.
    pub device_id: DeviceId,
    /// Start of the episode.
    pub time: DateTime<Utc>,
    /// Latitude.
    pub lat: Option<f64>,
    /// Longitude.
    pub lon: Option<f64>,
    /// Maximum speed of the episode (`details.speed_kmh`).
    pub speed_kmh: Option<f64>,
    /// Limit in force (`details.limit_kmh`).
    pub limit_kmh: Option<f64>,
}

/// Geofence visit row, built from `geofence_enter` / `geofence_exit` events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeofenceVisitRow {
    /// Device.
    pub device_id: DeviceId,
    /// Geofence.
    pub geofence_id: GeofenceId,
    /// Geofence name, when known.
    pub geofence_name: Option<String>,
    /// Entry; `None` when the device was already inside at the start of the range.
    pub enter_time: Option<DateTime<Utc>>,
    /// Exit; `None` when the device is still inside at the end of the range.
    pub exit_time: Option<DateTime<Utc>>,
    /// Visit duration when both ends are known, seconds.
    pub duration_s: Option<i64>,
}

/// Aggregates one device's summary over the requested range.
pub fn summarize(
    device_id: DeviceId,
    points: &[TrackPoint],
    events: &[EventRecord],
    config: &TripConfig,
) -> SummaryRow {
    let activity = detect_trips_and_stops(device_id, points, config);
    let distance: f64 = activity.trips.iter().map(|t| t.distance_km).sum();
    let max_speed = activity
        .trips
        .iter()
        .map(|t| t.max_speed_kmh)
        .fold(0.0, f64::max);
    let engine_hours = engine_seconds(points, config.max_engine_gap) as f64 / 3600.0;
    let own = || events.iter().filter(|e| e.device_id == device_id);
    SummaryRow {
        device_id,
        distance_km: round_to(distance, 2),
        engine_hours: round_to(engine_hours, 2),
        trips: count(activity.trips.len()),
        stops: count(activity.stops.len()),
        max_speed_kmh: max_speed,
        overspeed_count: count(
            own()
                .filter(|e| e.event_type == EventType::Overspeed)
                .count(),
        ),
        alarm_count: count(
            own()
                .filter(|e| e.event_type.severity() != Severity::Info)
                .count(),
        ),
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn round_to(value: f64, decimals: i32) -> f64 {
    let scale = 10f64.powi(decimals);
    (value * scale).round() / scale
}

/// Overspeed rows from events (other types are skipped), ordered by device and time.
pub fn overspeed_rows(events: &[EventRecord]) -> Vec<OverspeedRow> {
    let mut rows: Vec<OverspeedRow> = events
        .iter()
        .filter(|e| e.event_type == EventType::Overspeed)
        .map(|e| OverspeedRow {
            device_id: e.device_id,
            time: e.time,
            lat: e.lat,
            lon: e.lon,
            speed_kmh: e
                .details
                .get("speed_kmh")
                .and_then(serde_json::Value::as_f64),
            limit_kmh: e
                .details
                .get("limit_kmh")
                .and_then(serde_json::Value::as_f64),
        })
        .collect();
    rows.sort_by_key(|r| (r.device_id, r.time));
    rows
}

/// Pairs enter / exit events into visits per (device, geofence), ordered by device and
/// time. Events without a numeric `details.geofence_id` are skipped.
pub fn geofence_visits(
    events: &[EventRecord],
    names: &HashMap<GeofenceId, String>,
) -> Vec<GeofenceVisitRow> {
    // (device, geofence) -> (time, entering) transitions.
    type Transitions = Vec<(DateTime<Utc>, bool)>;
    let mut by_pair: BTreeMap<(DeviceId, GeofenceId), Transitions> = BTreeMap::new();
    for e in events {
        let entering = match e.event_type {
            EventType::GeofenceEnter => true,
            EventType::GeofenceExit => false,
            _ => continue,
        };
        let Some(geofence_id) = e
            .details
            .get("geofence_id")
            .and_then(serde_json::Value::as_i64)
        else {
            continue;
        };
        by_pair
            .entry((e.device_id, geofence_id))
            .or_default()
            .push((e.time, entering));
    }

    let mut rows = Vec::new();
    for ((device_id, geofence_id), mut transitions) in by_pair {
        transitions.sort_by_key(|(time, _)| *time);
        let mut visit = |enter_time: Option<DateTime<Utc>>, exit_time: Option<DateTime<Utc>>| {
            let duration_s = enter_time
                .zip(exit_time)
                .map(|(enter, exit)| (exit - enter).num_seconds());
            rows.push(GeofenceVisitRow {
                device_id,
                geofence_id,
                geofence_name: names.get(&geofence_id).cloned(),
                enter_time,
                exit_time,
                duration_s,
            });
        };
        let mut open: Option<DateTime<Utc>> = None;
        for (time, entering) in transitions {
            if entering {
                // Two enters in a row: the exit was missed, close the first one open-ended.
                if let Some(enter) = open.replace(time) {
                    visit(Some(enter), None);
                }
            } else {
                visit(open.take(), Some(time));
            }
        }
        if let Some(enter) = open {
            visit(Some(enter), None);
        }
    }
    rows.sort_by_key(|r| (r.device_id, r.enter_time.or(r.exit_time), r.geofence_id));
    rows
}

/// One spreadsheet cell.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// Text.
    Text(String),
    /// Integer.
    Int(i64),
    /// Number with a fixed number of decimals.
    Float {
        /// Value (non-finite renders empty).
        value: f64,
        /// Decimals.
        decimals: usize,
    },
    /// Time, rendered in Bolivia time.
    Time(DateTime<Utc>),
    /// Duration in seconds, rendered `HH:MM:SS`.
    Duration(i64),
    /// Yes / no, rendered `Sí` / `No`.
    Bool(bool),
    /// Nothing.
    Empty,
}

impl Cell {
    fn float(value: f64, decimals: usize) -> Cell {
        Cell::Float { value, decimals }
    }

    fn opt_float(value: Option<f64>, decimals: usize) -> Cell {
        value.map_or(Cell::Empty, |v| Cell::float(v, decimals))
    }

    fn opt_text(value: Option<&str>) -> Cell {
        value.map_or(Cell::Empty, |v| Cell::Text(v.to_owned()))
    }

    fn opt_time(value: Option<DateTime<Utc>>) -> Cell {
        value.map_or(Cell::Empty, Cell::Time)
    }

    /// The text form used in CSV files.
    pub fn render(&self) -> String {
        match self {
            Cell::Text(s) => s.clone(),
            Cell::Int(n) => n.to_string(),
            Cell::Float { value, decimals } if value.is_finite() => format!("{value:.decimals$}"),
            Cell::Float { .. } | Cell::Empty => String::new(),
            Cell::Time(t) => format_local_time(*t),
            Cell::Duration(s) => format_duration(*s),
            Cell::Bool(true) => "Sí".to_owned(),
            Cell::Bool(false) => "No".to_owned(),
        }
    }
}

/// A row that can be written to a file.
pub trait ReportRow {
    /// Spanish column headers.
    const HEADERS: &'static [&'static str];

    /// The cells, one per header.
    fn cells(&self) -> Vec<Cell>;
}

impl ReportRow for SummaryRow {
    const HEADERS: &'static [&'static str] = &[
        "Dispositivo",
        "Distancia (km)",
        "Horas de motor",
        "Viajes",
        "Paradas",
        "Velocidad máxima (km/h)",
        "Excesos de velocidad",
        "Alarmas",
    ];

    fn cells(&self) -> Vec<Cell> {
        vec![
            Cell::Int(self.device_id),
            Cell::float(self.distance_km, 2),
            Cell::float(self.engine_hours, 2),
            Cell::Int(self.trips.into()),
            Cell::Int(self.stops.into()),
            Cell::float(self.max_speed_kmh, 1),
            Cell::Int(self.overspeed_count.into()),
            Cell::Int(self.alarm_count.into()),
        ]
    }
}

impl ReportRow for Trip {
    const HEADERS: &'static [&'static str] = &[
        "Dispositivo",
        "Inicio",
        "Fin",
        "Latitud inicio",
        "Longitud inicio",
        "Dirección inicio",
        "Latitud fin",
        "Longitud fin",
        "Dirección fin",
        "Distancia (km)",
        "Duración",
        "Velocidad máxima (km/h)",
        "Velocidad promedio (km/h)",
    ];

    fn cells(&self) -> Vec<Cell> {
        vec![
            Cell::Int(self.device_id),
            Cell::Time(self.start_time),
            Cell::Time(self.end_time),
            Cell::float(self.start.lat, 6),
            Cell::float(self.start.lon, 6),
            Cell::opt_text(self.start.address.as_deref()),
            Cell::float(self.end.lat, 6),
            Cell::float(self.end.lon, 6),
            Cell::opt_text(self.end.address.as_deref()),
            Cell::float(self.distance_km, 2),
            Cell::Duration(self.duration_s),
            Cell::float(self.max_speed_kmh, 1),
            Cell::float(self.avg_speed_kmh, 1),
        ]
    }
}

impl ReportRow for Stop {
    const HEADERS: &'static [&'static str] = &[
        "Dispositivo",
        "Inicio",
        "Fin",
        "Latitud",
        "Longitud",
        "Dirección",
        "Duración",
        "Motor encendido",
    ];

    fn cells(&self) -> Vec<Cell> {
        vec![
            Cell::Int(self.device_id),
            Cell::Time(self.start_time),
            Cell::Time(self.end_time),
            Cell::float(self.lat, 6),
            Cell::float(self.lon, 6),
            Cell::opt_text(self.address.as_deref()),
            Cell::Duration(self.duration_s),
            Cell::Bool(self.engine_on),
        ]
    }
}

impl ReportRow for OverspeedRow {
    const HEADERS: &'static [&'static str] = &[
        "Dispositivo",
        "Fecha y hora",
        "Latitud",
        "Longitud",
        "Velocidad (km/h)",
        "Límite (km/h)",
    ];

    fn cells(&self) -> Vec<Cell> {
        vec![
            Cell::Int(self.device_id),
            Cell::Time(self.time),
            Cell::opt_float(self.lat, 6),
            Cell::opt_float(self.lon, 6),
            Cell::opt_float(self.speed_kmh, 1),
            Cell::opt_float(self.limit_kmh, 1),
        ]
    }
}

impl ReportRow for EventRecord {
    const HEADERS: &'static [&'static str] = &[
        "Dispositivo",
        "Fecha y hora",
        "Tipo",
        "Severidad",
        "Latitud",
        "Longitud",
        "Detalles",
        "Reconocido el",
        "Reconocido por",
    ];

    fn cells(&self) -> Vec<Cell> {
        let details = match &self.details {
            serde_json::Value::Null => Cell::Empty,
            serde_json::Value::Object(map) if map.is_empty() => Cell::Empty,
            other => Cell::Text(other.to_string()),
        };
        vec![
            Cell::Int(self.device_id),
            Cell::Time(self.time),
            Cell::Text(self.event_type.label_es().to_owned()),
            Cell::Text(self.severity.label_es().to_owned()),
            Cell::opt_float(self.lat, 6),
            Cell::opt_float(self.lon, 6),
            details,
            Cell::opt_time(self.acknowledged_at),
            Cell::opt_text(self.acknowledged_by.as_deref()),
        ]
    }
}

impl ReportRow for GeofenceVisitRow {
    const HEADERS: &'static [&'static str] = &[
        "Dispositivo",
        "ID geocerca",
        "Geocerca",
        "Entrada",
        "Salida",
        "Duración",
    ];

    fn cells(&self) -> Vec<Cell> {
        vec![
            Cell::Int(self.device_id),
            Cell::Int(self.geofence_id),
            Cell::opt_text(self.geofence_name.as_deref()),
            Cell::opt_time(self.enter_time),
            Cell::opt_time(self.exit_time),
            self.duration_s.map_or(Cell::Empty, Cell::Duration),
        ]
    }
}

/// XLSX writer failure.
#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    /// The spreadsheet library failed (for example more than 1,048,575 rows).
    #[error("xlsx: {0}")]
    Xlsx(#[from] XlsxError),
}

/// Writes rows as CSV: UTF-8 with a byte-order mark (so Excel shows accents), comma
/// separated, CRLF line ends (RFC 4180), header row first.
pub fn to_csv<R: ReportRow>(rows: &[R]) -> Vec<u8> {
    let mut out = "\u{feff}".as_bytes().to_vec();
    {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(&mut out);
        // Writing into a Vec<u8> cannot fail.
        let _ = writer.write_record(R::HEADERS);
        for row in rows {
            let _ = writer.write_record(row.cells().iter().map(Cell::render));
        }
        let _ = writer.flush();
    }
    out
}

/// Excel forbids `[]:*?/\` in sheet names, leading/trailing apostrophes, empty names and
/// more than 31 characters.
fn sheet_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| if "[]:*?/\\".contains(c) { '-' } else { c })
        .take(31)
        .collect();
    let trimmed = cleaned.trim().trim_matches('\'').trim();
    if trimmed.is_empty() {
        "Reporte".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn number_format(decimals: usize) -> String {
    if decimals == 0 {
        "0".to_owned()
    } else {
        format!("0.{}", "0".repeat(decimals))
    }
}

/// Writes rows as an XLSX workbook with one sheet named `sheet_title` (invalid sheet-name
/// characters are replaced and the name is cut to 31 characters). Times are real Excel
/// date-times in Bolivia time with format `dd/mm/yyyy hh:mm:ss`.
pub fn to_xlsx<R: ReportRow>(rows: &[R], sheet_title: &str) -> Result<Vec<u8>, ReportError> {
    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    sheet.set_name(sheet_name(sheet_title))?;
    let header = Format::new().set_bold();
    let datetime = Format::new().set_num_format("dd/mm/yyyy hh:mm:ss");
    let mut numbers: HashMap<usize, Format> = HashMap::new();

    for (col, title) in R::HEADERS.iter().enumerate() {
        sheet.write_string_with_format(0, column(col), *title, &header)?;
    }
    for (index, row) in rows.iter().enumerate() {
        let r = u32::try_from(index + 1).unwrap_or(u32::MAX);
        for (col, cell) in row.cells().into_iter().enumerate() {
            let c = column(col);
            match cell {
                Cell::Text(s) => {
                    sheet.write_string(r, c, s)?;
                }
                Cell::Int(n) => {
                    sheet.write_number(r, c, n as f64)?;
                }
                Cell::Float { value, decimals } if value.is_finite() => {
                    let format = numbers
                        .entry(decimals)
                        .or_insert_with(|| Format::new().set_num_format(number_format(decimals)));
                    sheet.write_number_with_format(r, c, value, format)?;
                }
                Cell::Time(t) => {
                    let local = t.with_timezone(&la_paz()).naive_local();
                    sheet.write_datetime_with_format(r, c, local, &datetime)?;
                }
                Cell::Duration(_) | Cell::Bool(_) => {
                    sheet.write_string(r, c, cell.render())?;
                }
                Cell::Float { .. } | Cell::Empty => {}
            }
        }
    }
    sheet.set_freeze_panes(1, 0)?;
    sheet.autofit();
    Ok(workbook.save_to_buffer()?)
}

fn column(index: usize) -> u16 {
    u16::try_from(index).unwrap_or(u16::MAX)
}

/// Rows of any report kind. Serializes as a plain JSON array (the JSON report format).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ReportRows {
    /// Summary rows.
    Summary(Vec<SummaryRow>),
    /// Trips.
    Trips(Vec<Trip>),
    /// Stops.
    Stops(Vec<Stop>),
    /// Overspeed rows.
    Overspeed(Vec<OverspeedRow>),
    /// Events.
    Events(Vec<EventRecord>),
    /// Geofence visits.
    GeofenceVisits(Vec<GeofenceVisitRow>),
}

impl ReportRows {
    /// The report kind.
    pub fn kind(&self) -> ReportKind {
        match self {
            ReportRows::Summary(_) => ReportKind::Summary,
            ReportRows::Trips(_) => ReportKind::Trips,
            ReportRows::Stops(_) => ReportKind::Stops,
            ReportRows::Overspeed(_) => ReportKind::Overspeed,
            ReportRows::Events(_) => ReportKind::Events,
            ReportRows::GeofenceVisits(_) => ReportKind::GeofenceVisits,
        }
    }

    /// Number of rows.
    pub fn len(&self) -> usize {
        match self {
            ReportRows::Summary(r) => r.len(),
            ReportRows::Trips(r) => r.len(),
            ReportRows::Stops(r) => r.len(),
            ReportRows::Overspeed(r) => r.len(),
            ReportRows::Events(r) => r.len(),
            ReportRows::GeofenceVisits(r) => r.len(),
        }
    }

    /// `true` without rows.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// CSV file ([`to_csv`]).
    pub fn to_csv(&self) -> Vec<u8> {
        match self {
            ReportRows::Summary(r) => to_csv(r),
            ReportRows::Trips(r) => to_csv(r),
            ReportRows::Stops(r) => to_csv(r),
            ReportRows::Overspeed(r) => to_csv(r),
            ReportRows::Events(r) => to_csv(r),
            ReportRows::GeofenceVisits(r) => to_csv(r),
        }
    }

    /// XLSX file ([`to_xlsx`]) with the kind's Spanish title as sheet name.
    pub fn to_xlsx(&self) -> Result<Vec<u8>, ReportError> {
        let title = self.kind().title_es();
        match self {
            ReportRows::Summary(r) => to_xlsx(r, title),
            ReportRows::Trips(r) => to_xlsx(r, title),
            ReportRows::Stops(r) => to_xlsx(r, title),
            ReportRows::Overspeed(r) => to_xlsx(r, title),
            ReportRows::Events(r) => to_xlsx(r, title),
            ReportRows::GeofenceVisits(r) => to_xlsx(r, title),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trips::tests::synthetic_day;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn event(
        id: i64,
        device_id: DeviceId,
        time: &str,
        ty: EventType,
        details: serde_json::Value,
    ) -> EventRecord {
        EventRecord {
            id,
            device_id,
            time: t(time),
            event_type: ty,
            severity: ty.severity(),
            lat: Some(-16.5),
            lon: Some(-68.15),
            details,
            acknowledged_at: None,
            acknowledged_by: None,
        }
    }

    fn summary_fixture() -> Vec<SummaryRow> {
        vec![
            SummaryRow {
                device_id: 1,
                distance_km: 53.84,
                engine_hours: 1.25,
                trips: 2,
                stops: 1,
                max_speed_kmh: 60.0,
                overspeed_count: 1,
                alarm_count: 3,
            },
            SummaryRow {
                device_id: 2,
                distance_km: 0.0,
                engine_hours: 0.0,
                trips: 0,
                stops: 0,
                max_speed_kmh: 0.0,
                overspeed_count: 0,
                alarm_count: 0,
            },
        ]
    }

    #[test]
    fn local_time_and_duration_rendering() {
        assert_eq!(
            format_local_time(t("2026-12-11T15:04:05Z")),
            "11/12/2026 11:04:05"
        );
        assert_eq!(
            format_local_time(t("2026-01-01T02:00:00Z")),
            "31/12/2025 22:00:00"
        );
        assert_eq!(format_duration(0), "00:00:00");
        assert_eq!(format_duration(3 * 3600 + 30 * 60 + 5), "03:30:05");
        assert_eq!(format_duration(100 * 3600), "100:00:00");
        assert_eq!(format_duration(-5), "00:00:00");
    }

    #[test]
    fn cell_rendering() {
        assert_eq!(Cell::float(1.005, 2).render(), "1.00");
        assert_eq!(Cell::float(-16.5, 6).render(), "-16.500000");
        assert_eq!(Cell::float(f64::NAN, 2).render(), "");
        assert_eq!(Cell::Bool(true).render(), "Sí");
        assert_eq!(Cell::Bool(false).render(), "No");
        assert_eq!(Cell::Empty.render(), "");
        assert_eq!(Cell::Int(-3).render(), "-3");
    }

    #[test]
    fn summary_json_has_exactly_the_api_fields() {
        let v = serde_json::to_value(&summary_fixture()[0]).unwrap();
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        let mut expected = vec![
            "device_id",
            "distance_km",
            "engine_hours",
            "trips",
            "stops",
            "max_speed_kmh",
            "overspeed_count",
            "alarm_count",
        ];
        expected.sort();
        assert_eq!(keys, expected);
    }

    #[test]
    fn csv_summary_exact_text() {
        let csv = String::from_utf8(to_csv(&summary_fixture())).unwrap();
        assert_eq!(
            csv,
            "\u{feff}Dispositivo,Distancia (km),Horas de motor,Viajes,Paradas,\
             Velocidad máxima (km/h),Excesos de velocidad,Alarmas\r\n\
             1,53.84,1.25,2,1,60.0,1,3\r\n\
             2,0.00,0.00,0,0,0.0,0,0\r\n"
        );
    }

    #[test]
    fn csv_stops_exact_text_with_quoting_and_local_times() {
        let stops = vec![
            Stop {
                device_id: 7,
                start_time: t("2026-12-11T12:30:00Z"),
                end_time: t("2026-12-11T16:00:00Z"),
                lat: -16.5,
                lon: -67.9,
                address: Some("Av. 16 de Julio, La Paz".into()),
                duration_s: 12_600,
                engine_on: false,
            },
            Stop {
                device_id: 7,
                start_time: t("2026-12-11T17:02:00Z"),
                end_time: t("2026-12-11T17:08:00Z"),
                lat: -16.4955,
                lon: -68.1332,
                address: None,
                duration_s: 360,
                engine_on: true,
            },
        ];
        let csv = String::from_utf8(ReportRows::Stops(stops).to_csv()).unwrap();
        assert_eq!(
            csv,
            "\u{feff}Dispositivo,Inicio,Fin,Latitud,Longitud,Dirección,Duración,Motor encendido\r\n\
             7,11/12/2026 08:30:00,11/12/2026 12:00:00,-16.500000,-67.900000,\"Av. 16 de Julio, La Paz\",03:30:00,No\r\n\
             7,11/12/2026 13:02:00,11/12/2026 13:08:00,-16.495500,-68.133200,,00:06:00,Sí\r\n"
        );
    }

    #[test]
    fn csv_events_and_empty_report() {
        let mut e = event(
            1,
            3,
            "2026-12-11T15:04:05Z",
            EventType::Overspeed,
            serde_json::json!({"speed_kmh": 95.0, "limit_kmh": 80.0}),
        );
        e.acknowledged_at = Some(t("2026-12-11T15:10:00Z"));
        e.acknowledged_by = Some("admin".into());
        let e2 = event(
            2,
            3,
            "2026-12-11T15:05:00Z",
            EventType::AccOff,
            serde_json::json!({}),
        );
        let csv = String::from_utf8(to_csv(&[e, e2])).unwrap();
        assert_eq!(
            csv,
            "\u{feff}Dispositivo,Fecha y hora,Tipo,Severidad,Latitud,Longitud,Detalles,Reconocido el,Reconocido por\r\n\
             3,11/12/2026 11:04:05,Exceso de velocidad,Advertencia,-16.500000,-68.150000,\"{\"\"limit_kmh\"\":80.0,\"\"speed_kmh\"\":95.0}\",11/12/2026 11:10:00,admin\r\n\
             3,11/12/2026 11:05:00,Apagado,Informativa,-16.500000,-68.150000,,,\r\n"
        );
        let empty: Vec<GeofenceVisitRow> = vec![];
        assert_eq!(
            String::from_utf8(to_csv(&empty)).unwrap(),
            "\u{feff}Dispositivo,ID geocerca,Geocerca,Entrada,Salida,Duración\r\n"
        );
    }

    #[test]
    fn xlsx_is_a_zip_for_every_kind() {
        let day = synthetic_day(true);
        let activity = detect_trips_and_stops(1, &day, &TripConfig::default());
        let ev = vec![event(
            1,
            1,
            "2026-12-11T15:04:05Z",
            EventType::Sos,
            serde_json::json!({}),
        )];
        let all = [
            ReportRows::Summary(summary_fixture()),
            ReportRows::Trips(activity.trips),
            ReportRows::Stops(activity.stops),
            ReportRows::Overspeed(vec![]),
            ReportRows::Events(ev),
            ReportRows::GeofenceVisits(vec![]),
        ];
        for rows in &all {
            let bytes = rows.to_xlsx().unwrap();
            assert!(bytes.len() > 1000, "{:?}", rows.kind());
            assert_eq!(&bytes[..4], b"PK\x03\x04", "{:?}", rows.kind());
        }
        // Invalid sheet-name characters and overlong titles are tolerated.
        let bytes = to_xlsx(
            &summary_fixture(),
            "Resumen [dic/2026]: flota * ? nextlog larga",
        )
        .unwrap();
        assert_eq!(&bytes[..4], b"PK\x03\x04");
        assert!(to_xlsx(&summary_fixture(), "").is_ok());
    }

    #[test]
    fn report_rows_serialize_as_plain_arrays_and_kinds_parse() {
        let rows = ReportRows::Summary(summary_fixture());
        assert_eq!(rows.len(), 2);
        assert!(!rows.is_empty());
        assert!(serde_json::to_value(&rows).unwrap().is_array());
        for k in ReportKind::ALL {
            assert_eq!(k.as_str().parse::<ReportKind>(), Ok(k));
            assert_eq!(
                serde_json::to_value(k).unwrap(),
                serde_json::json!(k.as_str())
            );
        }
        assert!("alarms".parse::<ReportKind>().is_err());
    }

    #[test]
    fn summary_aggregates_trips_engine_hours_and_events() {
        let day = synthetic_day(true);
        let events = vec![
            event(
                1,
                1,
                "2026-12-11T12:10:00Z",
                EventType::Overspeed,
                serde_json::json!({"speed_kmh": 95.0, "limit_kmh": 80.0}),
            ),
            event(
                2,
                1,
                "2026-12-11T12:30:00Z",
                EventType::AccOff,
                serde_json::json!({}),
            ),
            event(
                3,
                1,
                "2026-12-11T13:00:00Z",
                EventType::Vibration,
                serde_json::json!({}),
            ),
            event(
                4,
                1,
                "2026-12-11T13:00:00Z",
                EventType::Sos,
                serde_json::json!({}),
            ),
            event(
                5,
                2,
                "2026-12-11T13:00:00Z",
                EventType::Sos,
                serde_json::json!({}),
            ),
        ];
        let s = summarize(1, &day, &events, &TripConfig::default());
        let a = detect_trips_and_stops(1, &day, &TripConfig::default());
        let dist: f64 = a.trips.iter().map(|t| t.distance_km).sum();
        assert_eq!(s.device_id, 1);
        assert_eq!((s.trips, s.stops), (2, 1));
        assert!((s.distance_km - (dist * 100.0).round() / 100.0).abs() < 1e-9);
        assert!((s.distance_km - 53.85).abs() < 0.1, "{}", s.distance_km);
        // ACC on 08:00–08:30 (30 min) and 12:00–12:39 (39 min) = 1.15 h.
        assert_eq!(s.engine_hours, 1.15);
        assert_eq!(s.max_speed_kmh, 60.0);
        assert_eq!(s.overspeed_count, 1);
        // overspeed + vibration + sos (device 1); acc_off is info.
        assert_eq!(s.alarm_count, 3);

        let empty = summarize(9, &[], &[], &TripConfig::default());
        assert_eq!(
            empty,
            SummaryRow {
                device_id: 9,
                distance_km: 0.0,
                engine_hours: 0.0,
                trips: 0,
                stops: 0,
                max_speed_kmh: 0.0,
                overspeed_count: 0,
                alarm_count: 0,
            }
        );
    }

    #[test]
    fn overspeed_rows_from_events() {
        let events = vec![
            event(
                2,
                1,
                "2026-12-11T16:00:00Z",
                EventType::Overspeed,
                serde_json::json!({"speed_kmh": 101.0, "limit_kmh": 80.0}),
            ),
            event(
                1,
                1,
                "2026-12-11T15:00:00Z",
                EventType::Overspeed,
                serde_json::json!({"speed_kmh": 95.0, "limit_kmh": 80.0}),
            ),
            event(
                3,
                1,
                "2026-12-11T15:30:00Z",
                EventType::Sos,
                serde_json::json!({}),
            ),
            event(
                4,
                1,
                "2026-12-11T15:40:00Z",
                EventType::Overspeed,
                serde_json::json!({}),
            ),
        ];
        let rows = overspeed_rows(&events);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].time, t("2026-12-11T15:00:00Z"));
        assert_eq!(
            (rows[0].speed_kmh, rows[0].limit_kmh),
            (Some(95.0), Some(80.0))
        );
        assert_eq!((rows[1].speed_kmh, rows[1].limit_kmh), (None, None));
        assert_eq!(rows[2].speed_kmh, Some(101.0));
    }

    #[test]
    fn geofence_visits_pair_enter_and_exit() {
        let g = |id: i64| serde_json::json!({ "geofence_id": id });
        let events = vec![
            // Device 1, fence 3: already inside at range start, then a full visit, then still inside.
            event(1, 1, "2026-12-11T13:00:00Z", EventType::GeofenceExit, g(3)),
            event(2, 1, "2026-12-11T14:00:00Z", EventType::GeofenceEnter, g(3)),
            event(3, 1, "2026-12-11T14:45:00Z", EventType::GeofenceExit, g(3)),
            event(4, 1, "2026-12-11T18:00:00Z", EventType::GeofenceEnter, g(3)),
            // Device 1, fence 5 (no name), and noise.
            event(5, 1, "2026-12-11T15:00:00Z", EventType::GeofenceEnter, g(5)),
            event(6, 1, "2026-12-11T15:10:00Z", EventType::GeofenceExit, g(5)),
            event(
                7,
                1,
                "2026-12-11T15:20:00Z",
                EventType::Sos,
                serde_json::json!({}),
            ),
            event(
                8,
                1,
                "2026-12-11T15:30:00Z",
                EventType::GeofenceEnter,
                serde_json::json!({}),
            ),
        ];
        let names = HashMap::from([(3, "Depósito".to_owned())]);
        let v = geofence_visits(&events, &names);
        let summary: Vec<_> = v
            .iter()
            .map(|r| (r.geofence_id, r.enter_time, r.exit_time, r.duration_s))
            .collect();
        assert_eq!(
            summary,
            vec![
                (3, None, Some(t("2026-12-11T13:00:00Z")), None),
                (
                    3,
                    Some(t("2026-12-11T14:00:00Z")),
                    Some(t("2026-12-11T14:45:00Z")),
                    Some(2700)
                ),
                (
                    5,
                    Some(t("2026-12-11T15:00:00Z")),
                    Some(t("2026-12-11T15:10:00Z")),
                    Some(600)
                ),
                (3, Some(t("2026-12-11T18:00:00Z")), None, None),
            ]
        );
        assert_eq!(v[0].geofence_name.as_deref(), Some("Depósito"));
        assert_eq!(v[2].geofence_name, None);
    }
}
