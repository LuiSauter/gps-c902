//! Settings (single row). Viewers never see `command_password`.
//!
//! The navigation thresholds (`harsh_accel_kmh_per_s` ... `maintenance_interval_km`) drive
//! the computed events of the server and the trip / stop reports
//! ([`navigation_config`]).

use axum::Json;
use axum::extract::State;
use serde_json::{Value, json};
use store::{Role, Settings, SettingsPatch};

use crate::auth::{AuthUser, Operator};
use crate::error::{ApiError, ApiResult};
use crate::extract::ApiJson;
use crate::{AppState, audit};

fn for_role(settings: &Settings, role: Role) -> ApiResult<Value> {
    let mut value = serde_json::to_value(settings).map_err(ApiError::internal)?;
    if role != Role::Operator
        && let Value::Object(map) = &mut value
    {
        map.remove("command_password");
    }
    Ok(value)
}

/// Navigation thresholds: field, value in the patch, lowest and highest accepted value.
fn navigation_ranges(patch: &SettingsPatch) -> [(&'static str, Option<i32>, i32, i32); 7] {
    [
        ("harsh_accel_kmh_per_s", patch.harsh_accel_kmh_per_s, 1, 50),
        ("harsh_brake_kmh_per_s", patch.harsh_brake_kmh_per_s, 1, 50),
        ("stop_speed_kmh", patch.stop_speed_kmh, 0, 20),
        ("min_stop_minutes", patch.min_stop_minutes, 1, 120),
        ("idle_minutes", patch.idle_minutes, 1, 240),
        (
            "continuous_driving_minutes",
            patch.continuous_driving_minutes,
            15,
            720,
        ),
        (
            "maintenance_interval_km",
            patch.maintenance_interval_km,
            0,
            100_000,
        ),
    ]
}

/// The thresholds of the computed navigation events and of the trip / stop reports.
pub fn navigation_config(settings: &Settings) -> rules::NavigationConfig {
    let value = |v: i32| u32::try_from(v).unwrap_or(0);
    rules::NavigationConfig {
        harsh_accel_kmh_per_s: value(settings.harsh_accel_kmh_per_s),
        harsh_brake_kmh_per_s: value(settings.harsh_brake_kmh_per_s),
        stop_speed_kmh: value(settings.stop_speed_kmh),
        min_stop_minutes: value(settings.min_stop_minutes),
        idle_minutes: value(settings.idle_minutes),
        continuous_driving_minutes: value(settings.continuous_driving_minutes),
        maintenance_interval_km: value(settings.maintenance_interval_km),
    }
}

/// The trip / stop detection thresholds of the reports, from the stored settings.
pub(crate) async fn trip_config(state: &AppState) -> ApiResult<rules::TripConfig> {
    Ok(navigation_config(&state.store.settings().await?).trip_config())
}

fn validate(patch: &SettingsPatch) -> ApiResult<()> {
    if let Some(speed) = patch.engine_cut_max_speed_kmh
        && !(0..=120).contains(&speed)
    {
        return Err(ApiError::validation(
            "engine_cut_max_speed_kmh",
            "engine_cut_max_speed_kmh must be 0-120",
        ));
    }
    if let Some(password) = &patch.command_password {
        let valid = (1..=16).contains(&password.len())
            && password.bytes().all(|b| b.is_ascii_alphanumeric());
        if !valid {
            return Err(ApiError::validation(
                "command_password",
                "command_password must be 1-16 letters or digits",
            ));
        }
    }
    if let Some(apn) = &patch.apn
        && !apn.is_empty()
    {
        gt06::Command::Apn { apn: apn.clone() }
            .to_text()
            .map_err(|e| ApiError::validation("apn", e.to_string()))?;
    }
    if let Some(domain) = &patch.server_domain {
        gt06::Command::ServerDomain {
            domain: domain.clone(),
            port: 1,
        }
        .to_text()
        .map_err(|e| ApiError::validation("server_domain", e.to_string()))?;
    }
    if let Some(port) = patch.server_port
        && !(1..=65_535).contains(&port)
    {
        return Err(ApiError::validation(
            "server_port",
            "server_port must be 1-65535",
        ));
    }
    for (field, value, low, high) in navigation_ranges(patch) {
        if let Some(v) = value
            && !(low..=high).contains(&v)
        {
            return Err(ApiError::validation(
                field,
                format!("{field} must be {low}-{high}"),
            ));
        }
    }
    Ok(())
}

/// `GET /api/settings`.
pub(crate) async fn get(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    let settings = state.store.settings().await?;
    Ok(Json(for_role(&settings, user.user.role)?))
}

/// `PATCH /api/settings`.
pub(crate) async fn update(
    State(state): State<AppState>,
    op: Operator,
    ApiJson(mut patch): ApiJson<SettingsPatch>,
) -> ApiResult<Json<Value>> {
    for field in [&mut patch.apn, &mut patch.server_domain]
        .into_iter()
        .flatten()
    {
        *field = field.trim().to_owned();
    }
    validate(&patch)?;
    let settings = state.store.update_settings(&patch).await?;
    let fields: Vec<&str> = [
        (
            "engine_cut_max_speed_kmh",
            patch.engine_cut_max_speed_kmh.is_some(),
        ),
        ("command_password", patch.command_password.is_some()),
        ("apn", patch.apn.is_some()),
        ("server_domain", patch.server_domain.is_some()),
        ("server_port", patch.server_port.is_some()),
    ]
    .into_iter()
    .chain(
        navigation_ranges(&patch)
            .into_iter()
            .map(|(name, value, _, _)| (name, value.is_some())),
    )
    .filter_map(|(name, set)| set.then_some(name))
    .collect();
    // The new values, without the command password.
    let mut values = for_role(&settings, Role::Viewer)?;
    if let Value::Object(map) = &mut values {
        map.retain(|k, _| fields.contains(&k.as_str()));
    }
    audit::record(
        &state.store,
        Some(op.email()),
        "settings.update",
        Some("settings".to_owned()),
        json!({"fields": fields, "values": values}),
    )
    .await;
    Ok(Json(for_role(&settings, Role::Operator)?))
}
