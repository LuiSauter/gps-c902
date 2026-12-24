# Fleet server HTTP API (contract v1)

The contract between `crates/server` (task T9) and the web app in `web/` (task T11). Both sides implement exactly this. Change it here first.

## Conventions

- Base path `/api`, JSON bodies, `snake_case` fields.
- **Times:** ISO 8601 UTC, for example `2026-12-11T15:04:05Z`. The web displays them in `America/La_Paz`.
- **IDs:** integers.
- **Auth:** session cookie `fleet_session` (HttpOnly, Secure, SameSite=Strict), set by login. Every endpoint except `POST /api/auth/login` requires it; without it the server answers `401`.
- **Roles:** `viewer` (read only) and `operator` (also commands, configuration and user admin). A write by a viewer answers `403`.
- **Errors:** `{"error": {"code": "snake_case_code", "message": "English text for logs", "details": {}}}`. `details` is optional. The web translates `code` to Spanish; it never shows `message`.
- **Lists** return arrays. Time-range queries use `from` (required) and `to` (optional, default now), half-open `[from, to)`, and are capped at 31 days.

### Error codes

| Status | Code | When |
|--------|------|------|
| 400 | `invalid_request` | Malformed JSON or query |
| 401 | `unauthorized` | No or expired session (also on the WebSocket upgrade) |
| 401 | `invalid_credentials` | Wrong e-mail or password |
| 403 | `forbidden` | Viewer attempting a write |
| 404 | `not_found` | Unknown id or `/api` path |
| 409 | `speed_too_high` | Engine cut refused; `details: {"speed_kmh", "limit_kmh"}` |
| 409 | `device_offline` | `engine_cut` / `engine_restore` for a device that is not connected (nothing is stored) |
| 409 | `imei_taken`, `email_taken` | Duplicate (`email_taken` ignores letter case) |
| 409 | `device_has_history` | Delete of a device with positions |
| 409 | `cannot_delete_self`, `last_operator` | User admin guards |
| 422 | `validation_failed` | Field validation; `details: {"field": "..."}` |
| 422 | `invalid_imei` | IMEI is not 15 digits |
| 422 | `confirmation_required` | `engine_cut` or `engine_restore` without `"confirm": true` |
| 422 | `range_too_long` | Time range over 31 days |
| 429 | `rate_limited` | Login attempts |

## Models

```jsonc
// User (logs in with email + password; the email is stored in lower case)
{ "id": 1, "email": "admin@nextlogsrl.com", "role": "operator", "created_at": "..." }

// Position
{
  "device_id": 1, "device_time": "...", "server_time": "...",
  "lat": -16.5, "lon": -68.15, "speed_kmh": 42, "course": 270,
  "satellites": 9, "valid_fix": true, "source": "gps",          // "gps" | "lbs"
  "acc": true, "mileage_km": 1234.5, "reupload": false,          // acc, mileage_km nullable
  "upload_mode": 0,   // report reason, nullable: 0 interval, 1 distance, 2 heading change, 3 ACC change, 4 static last point, 5 network recovery
  "address": "Av. 16 de Julio, La Paz"                           // nullable
}

// DeviceStatus (latest heartbeat / alarm state)
{
  "device_id": 1, "time": "...", "acc": true, "fuel_cut": false, "charging": true,
  "gps_tracking": true, "armed": false,
  "battery_level": 5,              // 0-6
  "gsm_level": 4,                  // 0-4
  "external_voltage": 12.6         // nullable, volts
}

// Device
{
  "id": 1, "imei": "860000000000001", "name": "Camión 01", "plate": "1234-ABC",
  "sim_phone": "+59170000000", "iccid": "8959...", "operator": "Entel", "notes": "",
  "online": true, "last_seen_at": "...",
  "last_position": Position | null, "status": DeviceStatus | null,
  "profile": ConfigProfile, "profile_applied_at": "..." | null,
  "created_at": "..."
}

// ConfigProfile (applied automatically on first login and whenever it changes; T5)
{
  "timer_acc_on_secs": 10,          // 5-60
  "timer_acc_off_secs": 300,        // 5-1800
  "alarms": {
    "vibration":  { "enabled": true,  "mode": "gprs" },   // mode: "gprs" | "gprs_sms" | "gprs_sms_call"
    "power_cut":  { "enabled": true,  "mode": "gprs" },
    "acc_on":     { "enabled": true,  "mode": "gprs" },
    "acc_off":    { "enabled": true,  "mode": "gprs" },
    "sos":        { "enabled": true,  "mode": "gprs" }
  },
  "center_numbers": ["+59170000000"],  // max 3
  "v3_protocol": true, "ext_voltage_report": true, "iccid_report": true,
  "timezone": "W,4,0",
  "overspeed_kmh": 80                  // nullable; server-side rule
}
// No anti-jamming setting: `JAMMER,ON#` makes the C902 cut the fuel by itself, so the
// platform always keeps it off. An unknown key such as "jammer" in a profile sent with
// POST / PATCH is ignored (like any unknown profile key) and never stored.

// Event
{
  "id": 1, "device_id": 1, "time": "...", "type": "sos",
  "severity": "critical",           // "critical" | "warning" | "info"
  "lat": -16.5, "lon": -68.15,      // nullable
  "details": { },                   // type-specific, e.g. {"speed_kmh": 95, "limit_kmh": 80} or {"geofence_id": 3}
  "acknowledged_at": null, "acknowledged_by": null
}
```

**Event types:** `sos`, `power_cut`, `vibration`, `acc_on`, `acc_off`, `low_battery`, `external_low_voltage`, `removal`, `harsh_acceleration`, `harsh_braking`, `jammer`, `overspeed`, `geofence_enter`, `geofence_exit`, `device_online`, `device_offline`, `fuel_cut`, `fuel_restore`, `other`, `trip_start`, `trip_end`, `idle`, `continuous_driving`, `maintenance_due` (the last five are computed by the server, see "Navigation events").

**Severity:**
- **critical:** `sos`, `power_cut`, `removal`, `jammer`, `fuel_cut`.
- **warning:** `vibration`, `low_battery`, `external_low_voltage`, `overspeed`, `harsh_*`, `geofence_*`, `device_offline`, `idle`, `continuous_driving`, `maintenance_due`.
- **info:** everything else (including `trip_start` and `trip_end`).

**Navigation events** are computed by the server from the accepted GPS fixes of each device (speed, distance, ACC and odometer) with the fleet-wide thresholds of `Settings`. They are stored, published on the WebSocket and pushed like every other event; re-uploads, duplicate packets and reprocessing never store one twice.

| Type | Threshold (Settings field, default) | When | `time` | `details` |
|------|-------------------------------------|------|--------|-----------|
| `harsh_acceleration` / `harsh_braking` | `harsh_accel_kmh_per_s` 8 / `harsh_brake_kmh_per_s` 10 | Two consecutive real-time (not re-uploaded) valid GPS fixes 1–30 s apart (device time): rate = speed change / seconds, at or above the threshold | second fix | `{"source": "computed", "from_kmh": 20.0, "to_kmh": 40.0, "rate_kmh_per_s": 10.0}` (rate as a positive number, 1 decimal). Device alarms `0xF0` / `0xF1` give the same types with `{"alarm_code": 240, "source": "device"}` |
| `trip_start` | `stop_speed_kmh` 3, `min_stop_minutes` 3 | First moving fix (speed above `stop_speed_kmh` with ACC not off) after a stop of at least `min_stop_minutes`, or the first movement of a device without a trip in progress | that fix | `{}` |
| `trip_end` | `stop_speed_kmh` 3, `min_stop_minutes` 3 | A stop (speed at or below `stop_speed_kmh`, or ACC off) reaches `min_stop_minutes` | when the stop began | `{"distance_km": 12.345, "duration_secs": 1500}` of the trip (same distance as the trip report) |
| `idle` | `idle_minutes` 5 | Once per stop: ACC on and speed at or below `stop_speed_kmh` for `idle_minutes` | when idling began | `{"duration_secs": 300}` at emission |
| `continuous_driving` | `continuous_driving_minutes` 240 | Once per trip: a moving fix `continuous_driving_minutes` after the trip start (shorter stops do not reset it) | that fix | `{"duration_secs": 14400}` |
| `maintenance_due` | `maintenance_interval_km` 5000 (0 = off) | The device odometer (`mileage_km`) goes from below to at or above a multiple of the interval | that fix | `{"odometer_km": 5001.0, "milestone_km": 5000}` |

The trip and stop endpoints and reports use the same `stop_speed_kmh` and `min_stop_minutes` (a report point is stationary below `stop_speed_kmh`, as before; the defaults give the same trips and stops as the former fixed thresholds).

```jsonc
// Command
{
  "id": 1, "device_id": 1, "type": "engine_cut", "params": {},
  "text": "DYD,000000#",
  "status": "pending",              // "pending" | "sent" | "acknowledged" | "failed" | "expired"
  "requested_by": "admin@nextlogsrl.com", "requested_at": "...", "sent_at": null, "replied_at": null,
  "reply": null, "error": null
}
```

**Command types and params:**

| type | params |
|------|--------|
| `engine_cut` | `{"confirm": true}` (required) |
| `engine_restore` | `{"confirm": true}` (required) |
| `position_query`, `status_query`, `param_query`, `version_query`, `reset` | `{}` |
| `set_timer` | `{"acc_on_secs": 10, "acc_off_secs": 300}` |
| `set_alarm` | `{"alarm": "vibration", "enabled": true, "mode": "gprs"}` |
| `set_center_numbers` | `{"numbers": ["+591..."]}` (empty list deletes them) |
| `set_timezone` | `{"value": "W,4,0"}` |
| `set_v3`, `set_ext_voltage_report`, `set_iccid_report` | `{"enabled": true}` |
| `apply_profile` | `{}`: sends the whole profile as several commands |
| `raw` | `{"text": "PARAM#"}` (operator only, audited; no vehicle-control texts, see below) |

`set_jammer` is not a type an operator can send (`422 validation_failed`, `details.field` `"type"`, like any unknown type); it only appears in the history as the fixed `JAMMER,OFF#` (`{"enabled": false}`) of every profile application, and in older rows.

**Vehicle control is manual only.** Nothing in the platform cuts or restores the engine or fuel by itself or from a setting; only an operator's confirmed `engine_cut` / `engine_restore` does:

- **Confirmation:** `engine_cut` and `engine_restore` need `{"confirm": true}`; without it the answer is `422 confirmation_required` and nothing is stored.
- **Online only, never queued:** both are accepted only while the device is connected; otherwise `409 device_offline` and nothing is stored. An accepted one expires `FLEET_COMMAND_TIMEOUT_SECS` after the request (`expires_at`) instead of after 24 h. If it was not written to the device by then, or the device disconnects or logs in again, or the server restarts before it was written, it ends `expired` (with an `error` saying why, except for the plain timeout) and is never sent afterwards.
- **Engine cut guard:** if the last position is fresher than 2 minutes and its speed is above `settings.engine_cut_max_speed_kmh`, the server answers `409 {"error": {"code": "speed_too_high"}}`. The guard only refuses; it never sends anything.
- **`raw` restrictions:** a text whose command word (after trimming, the leading letters, any letter case, with or without arguments and `#`) is `RELAY`, `DYD`, `HFYD` or `JAMMER` answers `422 validation_failed` with `details.field` `"text"` (message: use `engine_cut` / `engine_restore`) and nothing is stored. Every other raw text behaves as before.

Every other command type for an offline device stays `pending` until the device reconnects or the command expires after 24 h (`FLEET_COMMAND_EXPIRY_HOURS`).

```jsonc
// Trip
{ "device_id": 1, "start_time": "...", "end_time": "...",
  "start": {"lat": 0, "lon": 0, "address": null}, "end": {"lat": 0, "lon": 0, "address": null},
  "distance_km": 12.3, "duration_s": 1800, "max_speed_kmh": 80, "avg_speed_kmh": 25 }

// Stop
{ "device_id": 1, "start_time": "...", "end_time": "...", "lat": 0, "lon": 0, "address": null,
  "duration_s": 600, "engine_on": false }

// Geofence
{ "id": 1, "name": "Depósito", "kind": "polygon",            // "polygon" | "circle"
  "coordinates": [[-68.15, -16.5], ...],                        // polygon: [lon, lat] ring
  "center": null, "radius_m": null,                             // circle: {"lat":..,"lon":..}, metres
  "color": "#3b82f6", "device_ids": [] }                        // empty = all devices

// Settings (single row)
{ "engine_cut_max_speed_kmh": 20, "command_password": "000000",
  "apn": "", "server_domain": "gps.nextlogsrl.com", "server_port": 5023,
  // Navigation event thresholds (fleet-wide; see "Navigation events")
  "harsh_accel_kmh_per_s": 8, "harsh_brake_kmh_per_s": 10,
  "stop_speed_kmh": 3, "min_stop_minutes": 3, "idle_minutes": 5,
  "continuous_driving_minutes": 240, "maintenance_interval_km": 5000 }
```

## Endpoints

| Method and path | Role | Body / query | Response |
|-----------------|------|--------------|----------|
| `POST /api/auth/login` | — | `{"email","password"}` | `200 User` + cookie. Rate limited: `429` |
| `POST /api/auth/logout` | any | — | `204` |
| `GET /api/auth/me` | any | — | `User` |
| `GET /api/devices` | any | — | `[Device]` |
| `POST /api/devices` | operator | `{"imei","name","plate","sim_phone","operator","notes"}` | `201 Device` (default profile) |
| `GET /api/devices/{id}` | any | — | `Device` |
| `PATCH /api/devices/{id}` | operator | any of the create fields, `"profile"` | `Device` |
| `DELETE /api/devices/{id}` | operator | — | `204` |
| `GET /api/devices/{id}/setup-sms` | operator | — | `{"phone": "...", "messages": ["APN,...,,#", "SERVER,0,203.0.113.10,5023,0#"]}` |
| `GET /api/devices/{id}/positions` | any | `from,to` | `[Position]` ordered by `device_time` |
| `GET /api/devices/{id}/trips` | any | `from,to` | `[Trip]` |
| `GET /api/devices/{id}/stops` | any | `from,to` | `[Stop]` |
| `POST /api/devices/{id}/commands` | operator | `{"type","params"}` | `202 Command` |
| `GET /api/devices/{id}/commands` | any | — | `[Command]` (latest 100) |
| `GET /api/commands/{id}` | any | — | `Command` |
| `GET /api/events` | any | `from,to`, optional `device_id`, `type`, `unacknowledged=true` | `[Event]` (newest first, max 500) |
| `POST /api/events/{id}/ack` | operator | — | `Event` |
| `GET /api/geofences` | any | — | `[Geofence]` |
| `POST /api/geofences` | operator | Geofence without `id` | `201 Geofence` |
| `PATCH /api/geofences/{id}` | operator | partial Geofence | `Geofence` |
| `DELETE /api/geofences/{id}` | operator | — | `204` |
| `GET /api/reports/{kind}` | any | `kind`: `summary`, `trips`, `stops`, `overspeed`, `events`, `geofence_visits`; `from,to`, optional `device_id`, `format=json\|csv\|xlsx` | JSON rows or a file download |
| `GET /api/settings` | any | — | `Settings` (`command_password` omitted for viewers) |
| `PATCH /api/settings` | operator | partial Settings | `Settings` |
| `GET /api/users` | operator | — | `[User]` |
| `POST /api/users` | operator | `{"email","password","role"}` | `201 User`; `409 email_taken`; `422 validation_failed` (`email`, `password`, `role`) |
| `PATCH /api/users/{id}` | operator | `{"password"?, "role"?}` | `User` |
| `DELETE /api/users/{id}` | operator | — | `204` |
| `GET /api/push/vapid-public-key` | any | — | `{"key": "base64url"}` |
| `POST /api/push/subscribe` | any | `{"endpoint", "keys": {"p256dh", "auth"}}` | `204` |
| `DELETE /api/push/subscribe` | any | `{"endpoint"}` | `204` |
| `GET /api/health` | — (no auth) | — | `{"status":"ok","connected_devices":N}` |

**Summary report row:** `{"device_id", "distance_km", "engine_hours", "trips", "stops", "max_speed_kmh", "overspeed_count", "alarm_count"}`. `distance_km` is the GPS trip distance; `alarm_count` counts critical and warning events.

**Other report rows** are defined by `crates/rules` (`ReportRows` JSON): `trips` and `stops` reuse the Trip and Stop models, `events` reuses Event; `overspeed` and `geofence_visits` rows are documented in `crates/rules/src/reports.rs`. Downloads use `Content-Disposition: attachment; filename="<kind>_<from date>_<to date>.<csv|xlsx>"`.

**Push payload** (sent to the service worker): `{"event": Event, "device_name": "Camión 01"}`.

**Other rules:** `iccid` is nullable until the device reports it. Polygon rings may be sent open or closed (the server closes them). Circle `radius_m` is 10 to 100,000; a circle's `coordinates` is `[]`. Passwords are at least 8 characters. Settings: `engine_cut_max_speed_kmh` 0–120, `command_password` 1–16 letters or digits, `server_port` 1–65535; whole numbers `harsh_accel_kmh_per_s` 1–50, `harsh_brake_kmh_per_s` 1–50, `stop_speed_kmh` 0–20, `min_stop_minutes` 1–120, `idle_minutes` 1–240, `continuous_driving_minutes` 15–720, `maintenance_interval_km` 0–100,000 (0 disables). An out-of-range value answers `422 validation_failed` with `details.field` and changes nothing; every settings change is audited (`settings.update`).

## Live updates: `GET /api/ws` (WebSocket, session cookie)

The server pushes JSON messages:

```jsonc
{ "type": "position", "data": Position }
{ "type": "status",   "data": DeviceStatus }
{ "type": "event",    "data": Event }
{ "type": "command",  "data": Command }
{ "type": "device",   "data": { "device_id": 1, "online": true, "last_seen_at": "..." } }
{ "type": "device_updated", "data": Device }          // created, edited, profile applied
{ "type": "device_deleted", "data": { "device_id": 1 } }
{ "type": "resync" }                                  // the client fell behind: refetch everything
```

The client sends nothing; it reconnects with backoff and refetches lists after reconnecting or on `resync`.

## Implementation notes

Interpretations the server makes where this contract leaves room. The web relies on them; change them here first.

**API layer (`crates/api`)**

- **`online`** in `Device` and `device` messages comes from the gateway's live session table, not from the database. `GET /api/health` counts the same sessions.
- **Errors:** a body that is not a JSON object, has bad syntax or wrong field types is `400 invalid_request`; a non-numeric `{id}` and any unknown `/api` path or method are `404 not_found`. A database constraint without a specific code is `409 conflict`; database-side validation is `422 validation_failed`; anything unexpected is `500 internal_error` (cause logged, never sent). The database being down makes `GET /api/health` answer `503 internal_error`.
- **Push without VAPID keys:** `GET /api/push/vapid-public-key`, `POST` and `DELETE /api/push/subscribe` answer `404 not_found`; the web treats that as "notifications not configured".
- **Command password for viewers:** `GET /api/settings` omits `command_password`, and every `Command.text` a viewer receives (lists, `GET /api/commands/{id}`, live `command` messages) shows `DYD`, `HFYD` and `DWXX` passwords as `******`. Audit entries are always masked.
- **`apply_profile`** queues 12 commands in this order: `set_timer`, `set_alarm` for vibration, power_cut, acc_on, acc_off and sos, `set_center_numbers` (an empty list sends `CENTER,D#`), `set_v3`, `set_ext_voltage_report`, `set_iccid_report`, `set_jammer` (always `JAMMER,OFF#`), `set_timezone`. It answers `202` with the **first** command; the rest appear in `GET /api/devices/{id}/commands` and on the live stream. `overspeed_kmh` is a server rule and sends nothing.
- **Profile `PATCH`:** a never-applied profile only changes the stored profile (it is sent on the device's first login). An applied profile re-queues only the settings whose device text changed.
- **`set_alarm`:** `mode` is optional (default `gprs`). `power_cut` also accepts `detect_secs` and `min_charge_secs` (`POWERALM` T1/T2; defaults 5 s and 300 s, to be confirmed in field test T1).
- **Field limits:** device and geofence `name` 1–100 characters (create and edit trim surrounding spaces); geofence `color` `#rrggbb`; center numbers: up to 3, optional `+` and 6–15 digits; `timer_acc_on_secs` 5–60, `timer_acc_off_secs` 5–1800, `overspeed_kmh` 1–250 or `null`; `timezone` `E|W,hours,minutes`; user `email`: one `@`, no spaces, a dot in the domain, at most 254 characters, trimmed and stored in lower case (field `email` of `validation_failed`); `GET /api/events` returns at most 500 rows; `GET /api/devices/{id}/commands` the latest 100. `GET /api/devices/{id}/setup-sms` answers `422 validation_failed` (`apn`) until the APN is set in the settings.
- **Users and e-mail:** login matches the e-mail without regard to letter case or surrounding spaces; the e-mail cannot be changed with `PATCH` (create a new user instead). `Command.requested_by`, `Event.acknowledged_by` and audit entries hold the user's e-mail (`requested_by` is `"system"` for commands the server queues itself). The first operator comes from `ADMIN_EMAIL` / `ADMIN_PASSWORD` (`docs/config.md`).
- **User rules:** an operator cannot delete themself (`cannot_delete_self`); the last operator can be neither deleted nor demoted (`last_operator`). Changing another user's password ends that user's sessions. Sessions last 30 days and slide while used.
- **Login rate limit:** 5 attempts per minute per client IP **and** e-mail (lower-cased, so letter case does not reset the count). The IP is the last `X-Forwarded-For` entry (set by Caddy), else the TCP peer. `429 rate_limited` carries `Retry-After`; a successful login clears the counter.
- **Report file names** use dates in Bolivia time; the `to` date is the last day included in the half-open range.

**Server (`crates/server`)**

- **Command lifecycle:** `pending` → `sent` (when the `0x80` frame is written) → `acknowledged`, or `failed` when the device reply contains `error`, `fail`, `invalid` or `wrong`, or when no reply arrives within `FLEET_COMMAND_TIMEOUT_SECS`. The firmware's "Already in the state…" replies count as `acknowledged` but create no `fuel_cut` / `fuel_restore` event. Commands left `sent` by a stopped server are `failed` on the next start. The live `pending` message is always published before `sent`.
- **Engine commands are never delivered late:** a `pending` `engine_cut` / `engine_restore` is `expired` when its device's session ends (any reason, including server shutdown), when the device logged in again after the request, when the dispatcher finds the device offline, and for every such command at server start; past its `expires_at` (`FLEET_COMMAND_TIMEOUT_SECS` after the request) the dispatcher skips it and the expiry job marks it `expired`. Each change is published as a `command` live message.
- **Profile applied:** queueing the profile sets `profile_applied_at`; when the device has acknowledged the last outstanding profile command, the server sets it again to that time and publishes `device_updated`.
- **`device_offline`** events are created when a device's session ends (closed, idle timeout, kicked), not when the server itself shuts down or a new login replaces the session.
- **Unknown IMEIs** still get ACKs and their raw packets are kept, but no position, status or event is stored until the device is registered; registering it takes effect without a reconnect.
- **Navigation thresholds** are reloaded by the event rules every 5 s, so a settings change applies to fixes processed a few seconds later. After a restart the rules replay the last 24 h of each device's GPS fixes (without emitting) to recover the trip, stop or idling in progress.
- **Addresses** (`Position.address`) are filled in the background for the latest position of each device and for event positions, so a fresh position usually arrives with `address: null`.
- **`GET /metrics`** (Prometheus text, no session) is served on the same listener; Caddy hides it from the internet.
