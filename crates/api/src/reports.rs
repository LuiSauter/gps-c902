//! `GET /api/reports/{kind}` (T10): JSON rows or CSV / XLSX downloads built
//! with `rules`.
//!
//! Downloads are named `<kind>_<from date>_<to date>.<csv|xlsx>` with dates in
//! Bolivia time; the `to` date is the last day included in the half-open
//! range (the date of `to` minus one second).

use std::collections::HashMap;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, TimeDelta, Utc};
use rules::{
    EventRecord, ReportKind, ReportRows, geofence_visits, la_paz, overspeed_rows, summarize,
};
use store::{Device, EventFilter};

use crate::AppState;
use crate::auth::AuthUser;
use crate::devices::{activity, load, track_points};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Params, TimeRange};

/// Events read for one report (31 days of a 100-device fleet fit easily).
const REPORT_EVENT_LIMIT: i64 = 200_000;

/// CSV content type.
pub const CSV_CONTENT_TYPE: &str = "text/csv; charset=utf-8";

/// XLSX content type.
pub const XLSX_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Json,
    Csv,
    Xlsx,
}

fn local_date(time: DateTime<Utc>) -> String {
    time.with_timezone(&la_paz()).format("%Y-%m-%d").to_string()
}

/// `<kind>_<from date>_<to date>.<ext>`.
pub fn report_filename(kind: ReportKind, range: TimeRange, extension: &str) -> String {
    let last = range.to - TimeDelta::seconds(1);
    format!(
        "{}_{}_{}.{extension}",
        kind.as_str(),
        local_date(range.from),
        local_date(last.max(range.from))
    )
}

async fn events(
    state: &AppState,
    range: TimeRange,
    device_id: Option<i64>,
) -> ApiResult<Vec<EventRecord>> {
    let mut events = state
        .store
        .list_events(&EventFilter {
            from: range.from,
            to: range.to,
            device_id,
            event_type: None,
            unacknowledged_only: false,
            limit: REPORT_EVENT_LIMIT,
        })
        .await?;
    events.reverse();
    events
        .into_iter()
        .map(|e| {
            serde_json::to_value(&e)
                .and_then(serde_json::from_value::<EventRecord>)
                .map_err(ApiError::internal)
        })
        .collect()
}

async fn rows(
    state: &AppState,
    kind: ReportKind,
    range: TimeRange,
    devices: &[Device],
    device_id: Option<i64>,
) -> ApiResult<ReportRows> {
    Ok(match kind {
        ReportKind::Summary => {
            let config = crate::settings::trip_config(state).await?;
            let events = events(state, range, device_id).await?;
            let mut rows = Vec::with_capacity(devices.len());
            for d in devices {
                let positions = state.store.positions(d.id, range.from, range.to).await?;
                rows.push(summarize(d.id, &track_points(&positions), &events, &config));
            }
            ReportRows::Summary(rows)
        }
        ReportKind::Trips | ReportKind::Stops => {
            let config = crate::settings::trip_config(state).await?;
            let mut trips = Vec::new();
            let mut stops = Vec::new();
            for d in devices {
                let positions = state.store.positions(d.id, range.from, range.to).await?;
                let a = activity(d.id, &positions, &config);
                trips.extend(a.trips);
                stops.extend(a.stops);
            }
            if kind == ReportKind::Trips {
                ReportRows::Trips(trips)
            } else {
                ReportRows::Stops(stops)
            }
        }
        ReportKind::Overspeed => {
            ReportRows::Overspeed(overspeed_rows(&events(state, range, device_id).await?))
        }
        ReportKind::Events => ReportRows::Events(events(state, range, device_id).await?),
        ReportKind::GeofenceVisits => {
            let names: HashMap<i64, String> = state
                .store
                .list_geofences()
                .await?
                .into_iter()
                .map(|g| (g.id, g.name))
                .collect();
            ReportRows::GeofenceVisits(geofence_visits(
                &events(state, range, device_id).await?,
                &names,
            ))
        }
    })
}

fn download(content_type: &'static str, filename: &str, bytes: Vec<u8>) -> Response {
    let mut res = Body::from(bytes).into_response();
    let headers = res.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    res
}

/// `GET /api/reports/{kind}?from&to[&device_id][&format=json|csv|xlsx]`.
pub(crate) async fn report(
    State(state): State<AppState>,
    _: AuthUser,
    Path(kind): Path<String>,
    params: Params,
) -> ApiResult<Response> {
    let kind: ReportKind = kind
        .parse()
        .map_err(|_| ApiError::not_found("report kind"))?;
    let range = params.range()?;
    let format = match params.get("format").unwrap_or("json") {
        "json" => Format::Json,
        "csv" => Format::Csv,
        "xlsx" => Format::Xlsx,
        _ => {
            return Err(ApiError::invalid_query(
                "format",
                "format must be json, csv or xlsx",
            ));
        }
    };
    let device_id = params.optional_i64("device_id")?;
    let devices = match device_id {
        Some(id) => vec![load(&state, id).await?],
        None => state.store.list_devices().await?,
    };
    let rows = rows(&state, kind, range, &devices, device_id).await?;
    Ok(match format {
        Format::Json => Json(rows).into_response(),
        Format::Csv => download(
            CSV_CONTENT_TYPE,
            &report_filename(kind, range, "csv"),
            rows.to_csv(),
        ),
        Format::Xlsx => {
            let bytes = tokio::task::spawn_blocking(move || rows.to_xlsx())
                .await
                .map_err(ApiError::internal)?
                .map_err(ApiError::internal)?;
            download(
                XLSX_CONTENT_TYPE,
                &report_filename(kind, range, "xlsx"),
                bytes,
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn filenames_use_bolivian_dates_of_the_included_days() {
        // One Bolivian day: 04:00Z to 04:00Z next day.
        let day = TimeRange {
            from: at("2026-12-01T04:00:00Z"),
            to: at("2026-12-02T04:00:00Z"),
        };
        assert_eq!(
            report_filename(ReportKind::GeofenceVisits, day, "csv"),
            "geofence_visits_2026-12-01_2026-12-01.csv"
        );
        let week = TimeRange {
            from: at("2026-12-01T04:00:00Z"),
            to: at("2026-12-08T04:00:00Z"),
        };
        assert_eq!(
            report_filename(ReportKind::Trips, week, "xlsx"),
            "trips_2026-12-01_2026-12-07.xlsx"
        );
    }
}
