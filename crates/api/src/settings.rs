//! Settings (single row). Viewers never see `command_password`.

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
    .filter_map(|(name, set)| set.then_some(name))
    .collect();
    // The new values, without the command password.
    let mut values = for_role(&settings, Role::Viewer)?;
    if let Value::Object(map) = &mut values {
        map.retain(|k, _| fields.contains(&k.as_str()));
    }
    audit::record(
        &state.store,
        Some(op.username()),
        "settings.update",
        Some("settings".to_owned()),
        json!({"fields": fields, "values": values}),
    )
    .await;
    Ok(Json(for_role(&settings, Role::Operator)?))
}
