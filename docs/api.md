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
| 401 | `invalid_credentials` | Wrong username or password |
| 403 | `forbidden` | Viewer attempting a write |
| 404 | `not_found` | Unknown id or `/api` path |
| 409 | `speed_too_high` | Engine cut refused; `details: {"speed_kmh", "limit_kmh"}` |
| 409 | `imei_taken`, `username_taken` | Duplicate |
| 409 | `device_has_history` | Delete of a device with positions |
| 409 | `cannot_delete_self`, `last_operator` | User admin guards |
| 422 | `validation_failed` | Field validation; `details: {"field": "..."}` |
| 422 | `invalid_imei` | IMEI is not 15 digits |
| 422 | `confirmation_required` | `engine_cut` without `"confirm": true` |
| 422 | `range_too_long` | Time range over 31 days |
| 429 | `rate_limited` | Login attempts |

## Models

```jsonc
// User
{ "id": 1, "username": "admin", "role": "operator", "created_at": "..." }

// Position
{
  "device_id": 1, "device_time": "...", "server_time": "...",
  "lat": -16.5, "lon": -68.15, "speed_kmh": 42, "course": 270,
  "satellites": 9, "valid_fix": true, "source": "gps",          // "gps" | "lbs"
  "acc": true, "mileage_km": 1234.5, "reupload": false,          // acc, mileage_km nullable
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
  "jammer": false,
  "timezone": "W,4,0",
  "overspeed_kmh": 80                  // nullable; server-side rule
}

// Event
{
  "id": 1, "device_id": 1, "time": "...", "type": "sos",
  "severity": "critical",           // "critical" | "warning" | "info"
  "lat": -16.5, "lon": -68.15,      // nullable
  "details": { },                   // type-specific, e.g. {"speed_kmh": 95, "limit_kmh": 80} or {"geofence_id": 3}
  "acknowledged_at": null, "acknowledged_by": null
}
```

**Event types:** `sos`, `power_cut`, `vibration`, `acc_on`, `acc_off`, `low_battery`, `external_low_voltage`, `removal`, `harsh_acceleration`, `harsh_braking`, `jammer`, `overspeed`, `geofence_enter`, `geofence_exit`, `device_online`, `device_offline`, `fuel_cut`, `fuel_restore`, `other`.

**Severity:**
- **critical:** `sos`, `power_cut`, `removal`, `jammer`, `fuel_cut`.
- **warning:** `vibration`, `low_battery`, `external_low_voltage`, `overspeed`, `harsh_*`, `geofence_*`, `device_offline`.
- **info:** everything else.

```jsonc
// Command
{
  "id": 1, "device_id": 1, "type": "engine_cut", "params": {},
  "text": "DYD,000000#",
  "status": "pending",              // "pending" | "sent" | "acknowledged" | "failed" | "expired"
  "requested_by": "admin", "requested_at": "...", "sent_at": null, "replied_at": null,
  "reply": null, "error": null
}
```

**Command types and params:**

| type | params |
|------|--------|
| `engine_cut` | `{"confirm": true}` (required) |
| `engine_restore` | `{}` |
| `position_query`, `status_query`, `param_query`, `version_query`, `reset` | `{}` |
| `set_timer` | `{"acc_on_secs": 10, "acc_off_secs": 300}` |
| `set_alarm` | `{"alarm": "vibration", "enabled": true, "mode": "gprs"}` |
| `set_jammer` | `{"enabled": false}` |
| `set_center_numbers` | `{"numbers": ["+591..."]}` (empty list deletes them) |
| `set_timezone` | `{"value": "W,4,0"}` |
| `set_v3`, `set_ext_voltage_report`, `set_iccid_report` | `{"enabled": true}` |
| `apply_profile` | `{}`: sends the whole profile as several commands |
| `raw` | `{"text": "PARAM#"}` (operator only, audited) |

**Engine cut guard:** if the last position is fresher than 2 minutes and its speed is above `settings.engine_cut_max_speed_kmh`, the server answers `409 {"error": {"code": "speed_too_high"}}`. Commands for offline devices stay `pending` until the device reconnects or the command expires after 24 h.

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
  "apn": "", "server_domain": "gps.nextlogsrl.com", "server_port": 5023 }
```

## Endpoints

| Method and path | Role | Body / query | Response |
|-----------------|------|--------------|----------|
| `POST /api/auth/login` | — | `{"username","password"}` | `200 User` + cookie. Rate limited: `429` |
| `POST /api/auth/logout` | any | — | `204` |
| `GET /api/auth/me` | any | — | `User` |
| `GET /api/devices` | any | — | `[Device]` |
| `POST /api/devices` | operator | `{"imei","name","plate","sim_phone","operator","notes"}` | `201 Device` (default profile) |
| `GET /api/devices/{id}` | any | — | `Device` |
| `PATCH /api/devices/{id}` | operator | any of the create fields, `"profile"` | `Device` |
| `DELETE /api/devices/{id}` | operator | — | `204` |
| `GET /api/devices/{id}/setup-sms` | operator | — | `{"phone": "...", "messages": ["APN,...#", "SERVER,1,gps.nextlogsrl.com,5023,0#"]}` |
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
| `POST /api/users` | operator | `{"username","password","role"}` | `201 User` |
| `PATCH /api/users/{id}` | operator | `{"password"?, "role"?}` | `User` |
| `DELETE /api/users/{id}` | operator | — | `204` |
| `GET /api/push/vapid-public-key` | any | — | `{"key": "base64url"}` |
| `POST /api/push/subscribe` | any | `{"endpoint", "keys": {"p256dh", "auth"}}` | `204` |
| `DELETE /api/push/subscribe` | any | `{"endpoint"}` | `204` |
| `GET /api/health` | — (no auth) | — | `{"status":"ok","connected_devices":N}` |

**Summary report row:** `{"device_id", "distance_km", "engine_hours", "trips", "stops", "max_speed_kmh", "overspeed_count", "alarm_count"}`. `distance_km` is the GPS trip distance; `alarm_count` counts critical and warning events.

**Other report rows** are defined by `crates/rules` (`ReportRows` JSON): `trips` and `stops` reuse the Trip and Stop models, `events` reuses Event; `overspeed` and `geofence_visits` rows are documented in `crates/rules/src/reports.rs`. Downloads use `Content-Disposition: attachment; filename="<kind>_<from date>_<to date>.<csv|xlsx>"`.

**Push payload** (sent to the service worker): `{"event": Event, "device_name": "Camión 01"}`.

**Other rules:** `iccid` is nullable until the device reports it. Polygon rings may be sent open or closed (the server closes them). Circle `radius_m` is 10 to 100,000; a circle's `coordinates` is `[]`. Passwords are at least 8 characters. Settings: `engine_cut_max_speed_kmh` 0–120, `command_password` 1–16 letters or digits, `server_port` 1–65535.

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
