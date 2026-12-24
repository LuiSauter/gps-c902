//! Devices, setup SMS, positions, trips and stops.

use std::collections::HashMap;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use rules::{Activity, TrackPoint, TripConfig, detect_trips_and_stops};
use serde::Serialize;
use serde_json::{Value, json};
use store::{Device, DevicePatch, NewDevice, Position, StoreError};

use crate::auth::{AuthUser, Operator};
use crate::commands::{mark_applied, profile_commands, queue_commands, validate_profile};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, Id, Params, TimeRange};
use crate::live::{DeviceDeleted, LiveMessage};
use crate::{AppState, audit};

/// The device as answered: `online` comes from the gateway session table.
pub fn present(state: &AppState, mut device: Device) -> Device {
    device.online = state.gateway.is_online(&device.imei);
    device
}

pub(crate) async fn load(state: &AppState, id: i64) -> ApiResult<Device> {
    state
        .store
        .device(id)
        .await?
        .ok_or_else(|| ApiError::not_found("device"))
}

fn check_imei(imei: &str) -> ApiResult<()> {
    if imei.len() == 15 && imei.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err(ApiError::unprocessable(
            "invalid_imei",
            "the IMEI must be exactly 15 digits",
        ))
    }
}

fn check_name(name: &str) -> ApiResult<()> {
    if name.trim().is_empty() || name.chars().count() > 100 {
        Err(ApiError::validation(
            "name",
            "the name is required (max 100 characters)",
        ))
    } else {
        Ok(())
    }
}

fn store_error(err: StoreError) -> ApiError {
    match err {
        StoreError::Conflict { constraint } if constraint.contains("imei") => {
            ApiError::conflict("imei_taken", "this IMEI is already registered")
        }
        other => other.into(),
    }
}

fn trim(value: &mut String) {
    let trimmed = value.trim();
    if trimmed.len() != value.len() {
        *value = trimmed.to_owned();
    }
}

/// `GET /api/devices`.
pub(crate) async fn list(
    State(state): State<AppState>,
    _: AuthUser,
) -> ApiResult<Json<Vec<Device>>> {
    let devices = state.store.list_devices().await?;
    Ok(Json(
        devices.into_iter().map(|d| present(&state, d)).collect(),
    ))
}

/// `GET /api/devices/{id}`.
pub(crate) async fn get(
    State(state): State<AppState>,
    _: AuthUser,
    Id(id): Id,
) -> ApiResult<Json<Device>> {
    let device = load(&state, id).await?;
    Ok(Json(present(&state, device)))
}

/// `POST /api/devices` (default profile unless `profile` is given).
pub(crate) async fn create(
    State(state): State<AppState>,
    op: Operator,
    ApiJson(mut body): ApiJson<NewDevice>,
) -> ApiResult<(StatusCode, Json<Device>)> {
    for field in [
        &mut body.imei,
        &mut body.name,
        &mut body.plate,
        &mut body.sim_phone,
        &mut body.operator,
        &mut body.notes,
    ] {
        trim(field);
    }
    check_imei(&body.imei)?;
    check_name(&body.name)?;
    if let Some(profile) = &body.profile {
        validate_profile(profile)?;
    }
    let device = state
        .store
        .create_device(&body)
        .await
        .map_err(store_error)?;
    audit::record(
        &state.store,
        Some(op.email()),
        "device.create",
        Some(format!("device:{}", device.id)),
        json!({"imei": device.imei, "name": device.name}),
    )
    .await;
    let device = present(&state, device);
    state
        .live
        .publish(LiveMessage::DeviceUpdated(Box::new(device.clone())));
    Ok((StatusCode::CREATED, Json(device)))
}

/// `PATCH /api/devices/{id}`. A changed profile of a device whose profile
/// was already applied queues the commands of the settings that changed (and
/// marks it applied); a never-applied profile waits for the device's first
/// login.
pub(crate) async fn update(
    State(state): State<AppState>,
    op: Operator,
    Id(id): Id,
    ApiJson(mut patch): ApiJson<DevicePatch>,
) -> ApiResult<Json<Device>> {
    for field in [
        &mut patch.imei,
        &mut patch.name,
        &mut patch.plate,
        &mut patch.sim_phone,
        &mut patch.operator,
        &mut patch.notes,
    ]
    .into_iter()
    .flatten()
    {
        trim(field);
    }
    if let Some(imei) = &patch.imei {
        check_imei(imei)?;
    }
    if let Some(name) = &patch.name {
        check_name(name)?;
    }
    if let Some(profile) = &patch.profile {
        validate_profile(profile)?;
    }
    let before = load(&state, id).await?;
    let mut device = state
        .store
        .update_device(id, &patch)
        .await
        .map_err(store_error)?
        .ok_or_else(|| ApiError::not_found("device"))?;

    let mut fields: Vec<&str> = Vec::new();
    for (name, set) in [
        ("imei", patch.imei.is_some()),
        ("name", patch.name.is_some()),
        ("plate", patch.plate.is_some()),
        ("sim_phone", patch.sim_phone.is_some()),
        ("operator", patch.operator.is_some()),
        ("notes", patch.notes.is_some()),
        ("profile", patch.profile.is_some()),
    ] {
        if set {
            fields.push(name);
        }
    }
    audit::record(
        &state.store,
        Some(op.email()),
        "device.update",
        Some(format!("device:{id}")),
        json!({"fields": fields, "profile": patch.profile}),
    )
    .await;

    let profile_changed = before.profile != device.profile;
    if profile_changed && before.profile_applied_at.is_some() {
        let settings = state.store.settings().await?;
        let old = profile_commands(&before.profile, &settings)?;
        let changed: Vec<_> = profile_commands(&device.profile, &settings)?
            .into_iter()
            .filter(|c| !old.iter().any(|o| o.text == c.text))
            .collect();
        queue_commands(&state, id, changed, op.email(), None).await?;
        mark_applied(&state, &device).await?;
        device = load(&state, id).await?;
    } else {
        state
            .live
            .publish(LiveMessage::DeviceUpdated(Box::new(present(
                &state,
                device.clone(),
            ))));
    }
    Ok(Json(present(&state, device)))
}

/// `DELETE /api/devices/{id}`: `409 device_has_history` when it has positions.
pub(crate) async fn delete(
    State(state): State<AppState>,
    op: Operator,
    Id(id): Id,
) -> ApiResult<StatusCode> {
    let device = load(&state, id).await?;
    if state.store.device_has_positions(id).await? {
        return Err(ApiError::conflict(
            "device_has_history",
            "the device has stored positions; it cannot be deleted",
        ));
    }
    if !state.store.delete_device(id).await? {
        return Err(ApiError::not_found("device"));
    }
    audit::record(
        &state.store,
        Some(op.email()),
        "device.delete",
        Some(format!("device:{id}")),
        json!({"imei": device.imei, "name": device.name}),
    )
    .await;
    state
        .live
        .publish(LiveMessage::DeviceDeleted(DeviceDeleted { device_id: id }));
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub(crate) struct SetupSms {
    phone: String,
    messages: Vec<String>,
}

/// `GET /api/devices/{id}/setup-sms`: the 2 first-time SMS (plan D6).
pub(crate) async fn setup_sms(
    State(state): State<AppState>,
    _: Operator,
    Id(id): Id,
) -> ApiResult<Json<SetupSms>> {
    let device = load(&state, id).await?;
    let settings = state.store.settings().await?;
    if settings.apn.trim().is_empty() {
        return Err(ApiError::validation(
            "apn",
            "configure the APN in the settings first",
        ));
    }
    let apn = gt06::Command::Apn { apn: settings.apn }
        .to_text()
        .map_err(|e| ApiError::validation("apn", e.to_string()))?;
    let port = u16::try_from(settings.server_port)
        .map_err(|_| ApiError::validation("server_port", "invalid server port"))?;
    // An IP address is sent as `SERVER,0,...`; a host name as `SERVER,1,...`.
    let server = match settings.server_domain.trim().parse::<std::net::Ipv4Addr>() {
        Ok(ip) => gt06::Command::ServerIp { ip, port },
        Err(_) => gt06::Command::ServerDomain {
            domain: settings.server_domain,
            port,
        },
    }
    .to_text()
    .map_err(|e| ApiError::validation("server_domain", e.to_string()))?;
    Ok(Json(SetupSms {
        phone: device.sim_phone,
        messages: vec![apn, server],
    }))
}

/// `GET /api/devices/{id}/positions`: ordered by device time.
pub(crate) async fn positions(
    State(state): State<AppState>,
    _: AuthUser,
    Id(id): Id,
    params: Params,
) -> ApiResult<Json<Vec<Position>>> {
    let range = params.range()?;
    load(&state, id).await?;
    Ok(Json(state.store.positions(id, range.from, range.to).await?))
}

/// Positions as trip-detection input.
pub(crate) fn track_points(positions: &[Position]) -> Vec<TrackPoint> {
    positions
        .iter()
        .map(|p| TrackPoint {
            time: p.device_time,
            lat: p.lat,
            lon: p.lon,
            speed_kmh: f64::from(p.speed_kmh),
            acc: p.acc,
            valid_fix: p.valid_fix,
            mileage_km: p.mileage_km,
        })
        .collect()
}

/// Trips and stops of a device with the thresholds of the settings, with
/// addresses taken from the stored positions at the same coordinates (when
/// reverse-geocoded).
pub(crate) fn activity(device_id: i64, positions: &[Position], config: &TripConfig) -> Activity {
    let mut activity = detect_trips_and_stops(device_id, &track_points(positions), config);
    let mut addresses: HashMap<(u64, u64), &str> = HashMap::new();
    for p in positions {
        if let Some(address) = &p.address {
            addresses
                .entry((p.lat.to_bits(), p.lon.to_bits()))
                .or_insert(address);
        }
    }
    let lookup = |lat: f64, lon: f64| {
        addresses
            .get(&(lat.to_bits(), lon.to_bits()))
            .map(|a| (*a).to_owned())
    };
    for trip in &mut activity.trips {
        trip.start.address = trip
            .start
            .address
            .take()
            .or_else(|| lookup(trip.start.lat, trip.start.lon));
        trip.end.address = trip
            .end
            .address
            .take()
            .or_else(|| lookup(trip.end.lat, trip.end.lon));
    }
    for stop in &mut activity.stops {
        stop.address = stop.address.take().or_else(|| lookup(stop.lat, stop.lon));
    }
    activity
}

async fn device_activity(state: &AppState, id: i64, range: TimeRange) -> ApiResult<Activity> {
    load(state, id).await?;
    let config = crate::settings::trip_config(state).await?;
    let positions = state.store.positions(id, range.from, range.to).await?;
    Ok(activity(id, &positions, &config))
}

/// `GET /api/devices/{id}/trips`.
pub(crate) async fn trips(
    State(state): State<AppState>,
    _: AuthUser,
    Id(id): Id,
    params: Params,
) -> ApiResult<Json<Value>> {
    let range = params.range()?;
    let activity = device_activity(&state, id, range).await?;
    Ok(Json(json!(activity.trips)))
}

/// `GET /api/devices/{id}/stops`.
pub(crate) async fn stops(
    State(state): State<AppState>,
    _: AuthUser,
    Id(id): Id,
    params: Params,
) -> ApiResult<Json<Value>> {
    let range = params.range()?;
    let activity = device_activity(&state, id, range).await?;
    Ok(Json(json!(activity.stops)))
}
