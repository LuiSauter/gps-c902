//! Commands (T5): validation, device texts built with [`gt06::Command`], the
//! engine-cut guard, configuration profiles and the command endpoints.
//!
//! `POST /api/devices/{id}/commands` stores every command as `pending`, hands
//! it to the [`crate::CommandBus`], publishes a `command` live message and
//! writes a `command.create` audit entry.
//!
//! Vehicle control is manual only (odd/tasks/manual-vehicle-control.md, L3):
//! `engine_cut` and `engine_restore` need `{"confirm": true}`, are accepted only
//! while the device is online (`409 device_offline`) and expire after the
//! command timeout instead of waiting for the device; `raw` refuses
//! vehicle-control texts ([`is_vehicle_control_text`]); there is no
//! anti-jamming setting and applying a profile always sends `JAMMER,OFF#`. `apply_profile` expands the device
//! profile into one stored command per setting ([`profile_commands`], 12
//! commands) and answers `202` with the **first** one (`set_timer`); the rest
//! are visible in `GET /api/devices/{id}/commands` and on the live stream.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use chrono::Utc;
use gt06::{CommandError, Hemisphere, ParamKey, PowerAlarm};
use rules::{EngineCutDecision, check_engine_cut};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use store::{
    AlarmMode, Command, ConfigProfile, Device, ENGINE_COMMAND_KINDS, NewCommand, Role, Settings,
};

use crate::auth::{AuthUser, Operator};
use crate::error::{ApiError, ApiResult};
use crate::extract::{ApiJson, Id};
use crate::live::LiveMessage;
use crate::{AppState, audit, devices};

/// Every command type of `docs/api.md`.
pub const COMMAND_TYPES: &[&str] = &[
    "engine_cut",
    "engine_restore",
    "position_query",
    "status_query",
    "param_query",
    "version_query",
    "reset",
    "set_timer",
    "set_alarm",
    "set_center_numbers",
    "set_timezone",
    "set_v3",
    "set_ext_voltage_report",
    "set_iccid_report",
    "apply_profile",
    "raw",
];

/// `POWERALM,ON,M,T1,T2#` T1 (detection time) used when `set_alarm` gives no
/// `detect_secs`. The vendor manual gives no default; verify in field test T1.
pub const POWER_ALARM_DETECT_SECS: u16 = 5;

/// `POWERALM` T2 (minimum charge time) used when `set_alarm` gives no
/// `min_charge_secs`. Verify in field test T1.
pub const POWER_ALARM_MIN_CHARGE_SECS: u16 = 300;

/// Kind of the fixed `JAMMER,OFF#` command of every profile application (kept
/// for history; not accepted by `POST /api/devices/{id}/commands`).
pub const JAMMER_OFF_KIND: &str = "set_jammer";

/// Command words that act on the vehicle: relay, fuel cut (`DYD`), fuel restore
/// (`HFYD`) and anti-jamming (which cuts fuel by itself).
pub const VEHICLE_CONTROL_WORDS: &[&str] = &["RELAY", "DYD", "HFYD", "JAMMER"];

/// `true` when a raw text acts on the vehicle: after trimming, its command word
/// (the leading ASCII letters) is one of [`VEHICLE_CONTROL_WORDS`], in any case,
/// with or without arguments and `#`.
pub fn is_vehicle_control_text(text: &str) -> bool {
    let trimmed = text.trim();
    let end = trimmed
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(trimmed.len());
    let word = &trimmed[..end];
    VEHICLE_CONTROL_WORDS
        .iter()
        .any(|w| word.eq_ignore_ascii_case(w))
}

/// Commands returned by `GET /api/devices/{id}/commands`.
const COMMAND_LIST_LIMIT: i64 = 100;

/// A validated command ready to store: its type, normalized params and the
/// exact device text.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedCommand {
    pub kind: String,
    pub params: Value,
    pub text: String,
}

/// Replaces the password argument of `DYD`, `HFYD` and `DWXX` texts with
/// `******` (command texts shown to viewers, audit entries).
pub fn mask_command_text(text: &str) -> String {
    for prefix in ["DYD,", "HFYD,", "DWXX,"] {
        let matches = text
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix));
        if matches {
            let rest = &text[prefix.len()..];
            let end = rest.find('#').unwrap_or(rest.len());
            return format!("{}******{}", &text[..prefix.len()], &rest[end..]);
        }
    }
    text.to_owned()
}

fn invalid_params(field: &str, message: impl Into<String>) -> ApiError {
    ApiError::validation(field, message)
}

fn gt06_error(err: CommandError) -> ApiError {
    let field = match &err {
        CommandError::OutOfRange { field, .. } | CommandError::Invalid { field, .. } => {
            format!("params.{field}")
        }
        CommandError::Count { .. } => "params".to_owned(),
        CommandError::Encode(_) => "params".to_owned(),
    };
    invalid_params(&field, err.to_string())
}

fn text_of(command: gt06::Command) -> ApiResult<String> {
    command.to_text().map_err(gt06_error)
}

fn parse<T: DeserializeOwned>(params: &Value) -> ApiResult<T> {
    serde_json::from_value(params.clone())
        .map_err(|e| invalid_params("params", format!("invalid params: {e}")))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoParams {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmParams {
    #[serde(default)]
    confirm: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TimerParams {
    acc_on_secs: u32,
    acc_off_secs: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum AlarmName {
    Vibration,
    PowerCut,
    AccOn,
    AccOff,
    Sos,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AlarmParams {
    alarm: AlarmName,
    enabled: bool,
    #[serde(default)]
    mode: Option<AlarmMode>,
    #[serde(default)]
    detect_secs: Option<u16>,
    #[serde(default)]
    min_charge_secs: Option<u16>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnabledParams {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NumbersParams {
    numbers: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TimezoneParams {
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawParams {
    text: String,
}

fn gt06_mode(mode: AlarmMode) -> gt06::AlarmMode {
    match mode {
        AlarmMode::Gprs => gt06::AlarmMode::Gprs,
        AlarmMode::GprsSms => gt06::AlarmMode::GprsSms,
        AlarmMode::GprsSmsCall => gt06::AlarmMode::GprsSmsCall,
    }
}

/// A center number: optional `+` and 6–15 digits.
fn valid_phone(number: &str) -> bool {
    let digits = number.strip_prefix('+').unwrap_or(number);
    (6..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
}

fn check_center_numbers(numbers: &[String], field: &str) -> ApiResult<()> {
    if numbers.len() > 3 {
        return Err(invalid_params(field, "at most 3 center numbers"));
    }
    if let Some(bad) = numbers.iter().find(|n| !valid_phone(n)) {
        return Err(invalid_params(
            field,
            format!("invalid phone number {bad:?}: optional '+' and 6-15 digits"),
        ));
    }
    Ok(())
}

/// Parses a time zone like `W,4,0` into the `GMT` command.
fn timezone_command(value: &str, field: &str) -> ApiResult<gt06::Command> {
    let parts: Vec<&str> = value.split(',').collect();
    let invalid = || invalid_params(field, "time zone must look like W,4,0 (E|W,hours,minutes)");
    let [hemisphere, hours, minutes] = parts.as_slice() else {
        return Err(invalid());
    };
    let hemisphere = match *hemisphere {
        "E" => Hemisphere::East,
        "W" => Hemisphere::West,
        _ => return Err(invalid()),
    };
    let number = |s: &str| -> ApiResult<u8> {
        if s.is_empty() || s.len() > 2 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        s.parse().map_err(|_| invalid())
    };
    let command = gt06::Command::Gmt {
        hemisphere,
        hours: number(hours)?,
        minutes: number(minutes)?,
    };
    command
        .to_text()
        .map_err(|e| invalid_params(field, e.to_string()))?;
    Ok(command)
}

fn single(kind: &str, params: Value, text: String) -> Vec<PlannedCommand> {
    vec![PlannedCommand {
        kind: kind.to_owned(),
        params,
        text,
    }]
}

/// Validates a command and builds its device text(s). `apply_profile`
/// expands `profile` ([`profile_commands`]); the others give one command.
///
/// Errors: unknown type (`set_jammer` included) → `422 validation_failed`
/// (`type`); bad params → `422 validation_failed` (`params...`);
/// `engine_cut` or `engine_restore` without `"confirm": true` →
/// `422 confirmation_required`; a vehicle-control `raw` text →
/// `422 validation_failed` (`text`). The online check and the engine-cut
/// speed guard need the gateway and the latest position and run in the
/// handler.
pub fn plan_command(
    kind: &str,
    params: Value,
    settings: &Settings,
    profile: &ConfigProfile,
) -> ApiResult<Vec<PlannedCommand>> {
    let params = match params {
        Value::Null => json!({}),
        Value::Object(_) => params,
        _ => return Err(invalid_params("params", "params must be an object")),
    };
    let password = &settings.command_password;
    let plain = |command: gt06::Command| -> ApiResult<Vec<PlannedCommand>> {
        parse::<NoParams>(&params)?;
        Ok(single(kind, json!({}), text_of(command)?))
    };
    match kind {
        "engine_cut" | "engine_restore" => {
            let p: ConfirmParams = parse(&params)?;
            if p.confirm != Some(Value::Bool(true)) {
                return Err(ApiError::unprocessable(
                    "confirmation_required",
                    format!("{kind} requires {{\"confirm\": true}}"),
                ));
            }
            let password = password.clone();
            let command = if kind == "engine_cut" {
                gt06::Command::FuelCut { password }
            } else {
                gt06::Command::FuelRestore { password }
            };
            let text = command
                .to_text()
                .map_err(|e| invalid_params("command_password", e.to_string()))?;
            Ok(single(kind, json!({"confirm": true}), text))
        }
        "position_query" => plain(gt06::Command::PositionQuery {
            password: password.clone(),
        }),
        "status_query" => plain(gt06::Command::Status),
        "param_query" => plain(gt06::Command::Param),
        "version_query" => plain(gt06::Command::Version),
        "reset" => plain(gt06::Command::Reset),
        "set_timer" => {
            let p: TimerParams = parse(&params)?;
            let secs = |field: &str, v: u32| {
                u16::try_from(v).map_err(|_| invalid_params(field, format!("{field} is too large")))
            };
            let text = text_of(gt06::Command::Timer {
                acc_on_secs: secs("params.acc_on_secs", p.acc_on_secs)?,
                acc_off_secs: secs("params.acc_off_secs", p.acc_off_secs)?,
            })?;
            Ok(single(
                kind,
                json!({"acc_on_secs": p.acc_on_secs, "acc_off_secs": p.acc_off_secs}),
                text,
            ))
        }
        "set_alarm" => {
            let p: AlarmParams = parse(&params)?;
            let mode = p.mode.unwrap_or(AlarmMode::Gprs);
            let on = p.enabled.then(|| gt06_mode(mode));
            let mut stored = json!({"alarm": p.alarm, "enabled": p.enabled, "mode": mode});
            let command = match p.alarm {
                AlarmName::Vibration => gt06::Command::VibrationAlarm(on),
                AlarmName::AccOn => gt06::Command::AccOnAlarm(on),
                AlarmName::AccOff => gt06::Command::AccOffAlarm(on),
                AlarmName::Sos => gt06::Command::SosAlarm(on),
                AlarmName::PowerCut => {
                    if let Some(secs) = p.detect_secs {
                        stored["detect_secs"] = json!(secs);
                    }
                    if let Some(secs) = p.min_charge_secs {
                        stored["min_charge_secs"] = json!(secs);
                    }
                    gt06::Command::PowerAlarm(on.map(|mode| PowerAlarm {
                        mode,
                        detect_secs: p.detect_secs.unwrap_or(POWER_ALARM_DETECT_SECS),
                        min_charge_secs: p.min_charge_secs.unwrap_or(POWER_ALARM_MIN_CHARGE_SECS),
                    }))
                }
            };
            Ok(single(kind, stored, text_of(command)?))
        }
        "set_v3" | "set_ext_voltage_report" | "set_iccid_report" => {
            let p: EnabledParams = parse(&params)?;
            let key = match kind {
                "set_v3" => ParamKey::Gt06Sel,
                "set_ext_voltage_report" => ParamKey::Gt06IexVol,
                _ => ParamKey::Gt06Iccid,
            };
            let text = text_of(gt06::Command::SetParam {
                key,
                value: u32::from(p.enabled),
            })?;
            Ok(single(kind, json!({"enabled": p.enabled}), text))
        }
        "set_center_numbers" => {
            let p: NumbersParams = parse(&params)?;
            check_center_numbers(&p.numbers, "params.numbers")?;
            let command = if p.numbers.is_empty() {
                gt06::Command::CenterDelete
            } else {
                gt06::Command::CenterAdd {
                    numbers: p.numbers.clone(),
                }
            };
            Ok(single(
                kind,
                json!({"numbers": p.numbers}),
                text_of(command)?,
            ))
        }
        "set_timezone" => {
            let p: TimezoneParams = parse(&params)?;
            let text = text_of(timezone_command(&p.value, "params.value")?)?;
            Ok(single(kind, json!({"value": p.value}), text))
        }
        "raw" => {
            let p: RawParams = parse(&params)?;
            if is_vehicle_control_text(&p.text) {
                return Err(ApiError::validation(
                    "text",
                    "vehicle-control texts (RELAY, DYD, HFYD, JAMMER) are not accepted as raw \
                     commands: use engine_cut or engine_restore (the engine buttons)",
                ));
            }
            let text = text_of(gt06::Command::Raw(p.text.clone()))?;
            Ok(single(kind, json!({"text": p.text}), text))
        }
        "apply_profile" => {
            parse::<NoParams>(&params)?;
            profile_commands(profile, settings)
        }
        other => Err(invalid_params(
            "type",
            format!("unknown command type {other:?}"),
        )),
    }
}

/// The commands that apply a whole profile, in this order: `set_timer`,
/// `set_alarm` for vibration, power_cut, acc_on, acc_off and sos,
/// `set_center_numbers` (an empty list deletes them), `set_v3`,
/// `set_ext_voltage_report`, `set_iccid_report`, `set_jammer` (always
/// `JAMMER,OFF#`: anti-jamming cuts fuel by itself, so the platform keeps it
/// off), `set_timezone`. `overspeed_kmh` is a server-side rule (no command).
pub fn profile_commands(
    profile: &ConfigProfile,
    settings: &Settings,
) -> ApiResult<Vec<PlannedCommand>> {
    let a = &profile.alarms;
    let alarm = |name: &str, s: &store::AlarmSetting| {
        (
            "set_alarm",
            json!({"alarm": name, "enabled": s.enabled, "mode": s.mode}),
        )
    };
    let specs = [
        (
            "set_timer",
            json!({"acc_on_secs": profile.timer_acc_on_secs, "acc_off_secs": profile.timer_acc_off_secs}),
        ),
        alarm("vibration", &a.vibration),
        alarm("power_cut", &a.power_cut),
        alarm("acc_on", &a.acc_on),
        alarm("acc_off", &a.acc_off),
        alarm("sos", &a.sos),
        (
            "set_center_numbers",
            json!({"numbers": profile.center_numbers}),
        ),
        ("set_v3", json!({"enabled": profile.v3_protocol})),
        (
            "set_ext_voltage_report",
            json!({"enabled": profile.ext_voltage_report}),
        ),
        ("set_iccid_report", json!({"enabled": profile.iccid_report})),
        (JAMMER_OFF_KIND, json!({"enabled": false})),
        ("set_timezone", json!({"value": profile.timezone})),
    ];
    let mut planned = Vec::with_capacity(specs.len());
    for (kind, params) in specs {
        if kind == JAMMER_OFF_KIND {
            // Not an operator command type: built here, never through plan_command.
            planned.extend(single(
                kind,
                params,
                text_of(gt06::Command::Jammer { on: false })?,
            ));
        } else {
            planned.extend(plan_command(kind, params, settings, profile)?);
        }
    }
    Ok(planned)
}

/// Validates a profile (`422 validation_failed`, field `profile.<name>`).
pub fn validate_profile(profile: &ConfigProfile) -> ApiResult<()> {
    let field = |name: &str| format!("profile.{name}");
    if !(5..=60).contains(&profile.timer_acc_on_secs) {
        return Err(ApiError::validation(
            &field("timer_acc_on_secs"),
            "timer_acc_on_secs must be 5-60",
        ));
    }
    if !(5..=1800).contains(&profile.timer_acc_off_secs) {
        return Err(ApiError::validation(
            &field("timer_acc_off_secs"),
            "timer_acc_off_secs must be 5-1800",
        ));
    }
    check_center_numbers(&profile.center_numbers, &field("center_numbers"))?;
    timezone_command(&profile.timezone, &field("timezone"))?;
    if profile
        .overspeed_kmh
        .is_some_and(|v| !(1..=250).contains(&v))
    {
        return Err(ApiError::validation(
            &field("overspeed_kmh"),
            "overspeed_kmh must be 1-250 or null",
        ));
    }
    Ok(())
}

/// Stores planned commands as `pending` for a device and, for each one,
/// publishes a `command` live message, calls the [`crate::CommandBus`] and
/// audits it (`extra` is merged into the audit details). Engine commands
/// ([`ENGINE_COMMAND_KINDS`]) expire after the command timeout
/// (`FLEET_COMMAND_TIMEOUT_SECS`), the others after the command expiry.
pub async fn queue_commands(
    state: &AppState,
    device_id: i64,
    planned: Vec<PlannedCommand>,
    requested_by: &str,
    extra: Option<&Value>,
) -> ApiResult<Vec<Command>> {
    let now = Utc::now();
    let mut created = Vec::with_capacity(planned.len());
    for p in planned {
        let lifetime = if ENGINE_COMMAND_KINDS.contains(&p.kind.as_str()) {
            state.config.command_timeout
        } else {
            state.config.command_expiry
        };
        let command = state
            .store
            .create_command(&NewCommand {
                device_id,
                kind: p.kind,
                params: p.params,
                text: p.text,
                requested_by: requested_by.to_owned(),
                requested_at: now,
                expires_at: now + lifetime,
            })
            .await?;
        // Publish before the hand-off, so the `pending` message cannot arrive after the
        // dispatcher's `sent` / `acknowledged` ones.
        state.live.publish(LiveMessage::Command(command.clone()));
        state.commands.command_created(&command).await;
        let mut details = json!({
            "command_id": command.id,
            "type": command.kind,
            "params": command.params,
            "text": mask_command_text(&command.text),
        });
        if let (Some(Value::Object(extra)), Value::Object(map)) = (extra, &mut details) {
            map.extend(extra.clone());
        }
        audit::record(
            &state.store,
            Some(requested_by),
            "command.create",
            Some(format!("device:{device_id}")),
            details,
        )
        .await;
        created.push(command);
    }
    Ok(created)
}

/// Queues the device's whole profile ([`profile_commands`]), marks it applied
/// and publishes `device_updated`. The server pipeline calls this on a
/// device's first login (and whenever [`Device::profile_pending`] is true when
/// it connects) with `requested_by = "system"`.
pub async fn queue_profile(
    state: &AppState,
    device: &Device,
    requested_by: &str,
) -> ApiResult<Vec<Command>> {
    let settings = state.store.settings().await?;
    let planned = profile_commands(&device.profile, &settings)?;
    let commands = queue_commands(state, device.id, planned, requested_by, None).await?;
    mark_applied(state, device).await?;
    Ok(commands)
}

/// `profile_applied_at` = the time the profile was queued (never before the
/// last profile change, whatever the clock skew with the database).
pub(crate) async fn mark_applied(state: &AppState, device: &Device) -> ApiResult<()> {
    let at = Utc::now().max(device.profile_updated_at);
    state.store.mark_profile_applied(device.id, at).await?;
    if let Some(updated) = state.store.device(device.id).await? {
        state
            .live
            .publish(LiveMessage::DeviceUpdated(Box::new(devices::present(
                state, updated,
            ))));
    }
    Ok(())
}

// ------------------------------------------------------------------ handlers

#[derive(Deserialize)]
pub(crate) struct CommandBody {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    params: Value,
}

/// `POST /api/devices/{id}/commands`.
pub(crate) async fn create(
    State(state): State<AppState>,
    op: Operator,
    Id(device_id): Id,
    ApiJson(body): ApiJson<CommandBody>,
) -> ApiResult<(StatusCode, Json<Command>)> {
    let device = state
        .store
        .device(device_id)
        .await?
        .ok_or_else(|| ApiError::not_found("device"))?;
    let settings = state.store.settings().await?;
    let planned = plan_command(&body.kind, body.params, &settings, &device.profile)?;
    if ENGINE_COMMAND_KINDS.contains(&body.kind.as_str()) && !state.gateway.is_online(&device.imei)
    {
        return Err(ApiError::conflict(
            "device_offline",
            format!(
                "{} is only accepted while the device is online; it is never queued",
                body.kind
            ),
        ));
    }

    let mut extra = None;
    if body.kind == "engine_cut"
        && let Some(position) = state.store.latest_position(device_id).await?
    {
        let speed = f64::from(position.speed_kmh);
        let limit = f64::from(settings.engine_cut_max_speed_kmh);
        let details = json!({
            "speed_kmh": speed,
            "max_speed_kmh": limit,
            "position_time": position.device_time,
        });
        if let EngineCutDecision::SpeedTooHigh {
            speed_kmh,
            max_speed_kmh,
        } = check_engine_cut(position.device_time, speed, Utc::now(), limit)
        {
            audit::record(
                &state.store,
                Some(op.email()),
                "command.refused",
                Some(format!("device:{device_id}")),
                json!({
                    "type": "engine_cut",
                    "reason": "speed_too_high",
                    "speed_kmh": speed_kmh,
                    "max_speed_kmh": max_speed_kmh,
                    "position_time": position.device_time,
                }),
            )
            .await;
            return Err(ApiError::conflict(
                "speed_too_high",
                format!(
                    "speed {speed_kmh} km/h is above the {max_speed_kmh} km/h engine-cut limit"
                ),
            )
            .with_details(json!({"speed_kmh": speed_kmh, "limit_kmh": max_speed_kmh})));
        }
        extra = Some(details);
    }

    let commands = queue_commands(&state, device_id, planned, op.email(), extra.as_ref()).await?;
    if body.kind == "apply_profile" {
        mark_applied(&state, &device).await?;
    }
    let first = commands
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::internal("no command planned"))?;
    Ok((StatusCode::ACCEPTED, Json(first)))
}

fn for_role(mut command: Command, role: Role) -> Command {
    if role == Role::Viewer {
        command.text = mask_command_text(&command.text);
    }
    command
}

/// `GET /api/devices/{id}/commands`: the latest 100, newest first.
pub(crate) async fn list(
    State(state): State<AppState>,
    user: AuthUser,
    Id(device_id): Id,
) -> ApiResult<Json<Vec<Command>>> {
    if state.store.device(device_id).await?.is_none() {
        return Err(ApiError::not_found("device"));
    }
    let commands = state
        .store
        .list_device_commands(device_id, COMMAND_LIST_LIMIT)
        .await?;
    Ok(Json(
        commands
            .into_iter()
            .map(|c| for_role(c, user.user.role))
            .collect(),
    ))
}

/// `GET /api/commands/{id}`.
pub(crate) async fn get(
    State(state): State<AppState>,
    user: AuthUser,
    Id(id): Id,
) -> ApiResult<Json<Command>> {
    let command = state
        .store
        .command(id)
        .await?
        .ok_or_else(|| ApiError::not_found("command"))?;
    Ok(Json(for_role(command, user.user.role)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            engine_cut_max_speed_kmh: 20,
            command_password: "000000".into(),
            apn: String::new(),
            server_domain: "gps.nextlogsrl.com".into(),
            server_port: 5023,
            harsh_accel_kmh_per_s: 8,
            harsh_brake_kmh_per_s: 10,
            stop_speed_kmh: 3,
            min_stop_minutes: 3,
            idle_minutes: 5,
            continuous_driving_minutes: 240,
            maintenance_interval_km: 5000,
        }
    }

    #[test]
    fn masking_hides_only_passwords() {
        assert_eq!(mask_command_text("DYD,123456#"), "DYD,******#");
        assert_eq!(mask_command_text("hfyd,1#"), "hfyd,******#");
        assert_eq!(mask_command_text("DWXX,000000#"), "DWXX,******#");
        assert_eq!(mask_command_text("STATUS#"), "STATUS#");
        assert_eq!(mask_command_text("DY"), "DY");
    }

    #[test]
    fn every_listed_type_is_known() {
        let profile = ConfigProfile::default();
        for kind in COMMAND_TYPES {
            let params = match *kind {
                "engine_cut" | "engine_restore" => json!({"confirm": true}),
                "set_timer" => json!({"acc_on_secs": 10, "acc_off_secs": 300}),
                "set_alarm" => json!({"alarm": "sos", "enabled": false}),
                "set_center_numbers" => json!({"numbers": []}),
                "set_timezone" => json!({"value": "W,4,0"}),
                "raw" => json!({"text": "PARAM#"}),
                k if k.starts_with("set_") => json!({"enabled": true}),
                _ => json!({}),
            };
            let planned = plan_command(kind, params, &settings(), &profile)
                .unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert!(!planned.is_empty());
        }
    }

    #[test]
    fn vehicle_control_texts_are_recognised_by_their_command_word() {
        for text in [
            "RELAY,1#",
            "relay",
            " Relay,0# ",
            "DYD,000000#",
            "dyd",
            "HFYD#",
            "hfyd,1",
            "JAMMER,ON#",
            "jammer",
            "\tJAMMER,OFF#\n",
            "RELAY 1",
        ] {
            assert!(is_vehicle_control_text(text), "{text:?}");
        }
        for text in [
            "PARAM#",
            "STATUS#",
            "RELAYS#",
            "SZCS#GT06SEL=1",
            "CXCS#GT06SEL",
            "",
            "#RELAY",
            "GMT,W,4,0#",
            "DWXX,000000#",
        ] {
            assert!(!is_vehicle_control_text(text), "{text:?}");
        }
    }

    #[test]
    fn set_jammer_is_not_an_operator_command() {
        let err = plan_command(
            "set_jammer",
            json!({"enabled": false}),
            &settings(),
            &ConfigProfile::default(),
        )
        .unwrap_err();
        assert_eq!(err.details, Some(json!({"field": "type"})));
        assert!(!COMMAND_TYPES.contains(&"set_jammer"));
    }

    #[test]
    fn profile_validation_fields() {
        let mut p = ConfigProfile::default();
        assert!(validate_profile(&p).is_ok());
        p.timezone = "W,13,0".into();
        let err = validate_profile(&p).unwrap_err();
        assert_eq!(err.details, Some(json!({"field": "profile.timezone"})));
        p.timezone = "E,5,30".into();
        p.overspeed_kmh = Some(0);
        let err = validate_profile(&p).unwrap_err();
        assert_eq!(err.details, Some(json!({"field": "profile.overspeed_kmh"})));
        p.overspeed_kmh = None;
        assert!(validate_profile(&p).is_ok());
    }
}
