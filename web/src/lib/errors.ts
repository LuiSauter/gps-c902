// API error code → Spanish message (docs/api.md "Error codes"). The server `message` is English
// text for logs and is never shown; unknown codes get a generic Spanish error.
import { ApiError } from '../api/client';
import { es } from '../i18n/es';

const KNOWN: Record<string, string> = {
  invalid_request: es.errors.invalid_request,
  unauthorized: es.errors.unauthorized,
  invalid_credentials: es.login.invalid,
  forbidden: es.errors.forbidden,
  not_found: es.errors.not_found,
  imei_taken: es.errors.imei_taken,
  email_taken: es.errors.email_taken,
  device_has_history: es.errors.device_has_history,
  cannot_delete_self: es.errors.cannot_delete_self,
  last_operator: es.errors.last_operator,
  invalid_imei: es.devices.errors.imei,
  confirmation_required: es.errors.confirmation_required,
  device_offline: es.errors.device_offline,
  range_too_long: es.time.rangeTooLong,
  rate_limited: es.login.rateLimited,
  network_error: es.errors.network,
};

/** Spanish labels for `validation_failed` `details.field` (profile fields arrive as `profile.<name>`). */
const FIELDS: Record<string, string> = {
  imei: es.vehicle.imei,
  name: es.vehicle.name,
  plate: es.vehicle.plate,
  sim_phone: es.vehicle.simPhone,
  operator: es.vehicle.operator,
  notes: es.vehicle.notes,
  email: es.users.email,
  password: es.users.password,
  role: es.users.role,
  color: es.geofences.color,
  kind: es.geofences.kind,
  coordinates: es.geofences.polygon,
  center: es.geofences.circle,
  radius_m: es.geofences.radius,
  device_ids: es.geofences.devices,
  engine_cut_max_speed_kmh: es.settings.engineCutMax,
  command_password: es.settings.commandPassword,
  apn: es.settings.apn,
  server_domain: es.settings.serverDomain,
  server_port: es.settings.serverPort,
  harsh_accel_kmh_per_s: es.settings.harshAccel,
  harsh_brake_kmh_per_s: es.settings.harshBrake,
  stop_speed_kmh: es.settings.stopSpeed,
  min_stop_minutes: es.settings.minStop,
  idle_minutes: es.settings.idleMinutes,
  continuous_driving_minutes: es.settings.continuousDriving,
  maintenance_interval_km: es.settings.maintenanceKm,
  from: es.time.from,
  to: es.time.to,
  type: es.commands.col.type,
  'profile.timer_acc_on_secs': es.profile.timerOn,
  'profile.timer_acc_off_secs': es.profile.timerOff,
  'profile.center_numbers': es.profile.centerNumbers,
  'profile.timezone': es.profile.timezone,
  'profile.overspeed_kmh': es.profile.overspeed,
  'params.acc_on_secs': es.profile.timerOn,
  'params.acc_off_secs': es.profile.timerOff,
  'params.numbers': es.profile.centerNumbers,
  'params.value': es.profile.timezone,
  'params.text': es.commands.raw,
};

const num = (v: unknown): number | undefined => (typeof v === 'number' && Number.isFinite(v) ? v : undefined);

/** User-facing (Spanish) message for an error. `maxSpeedKmh` (settings) backs up a speed_too_high without details. */
export function errorMessage(e: unknown, ctx: { maxSpeedKmh?: number | undefined } = {}): string {
  if (!(e instanceof ApiError)) return es.errors.generic;
  if (e.status === 0) return es.errors.network;
  if (e.code === 'speed_too_high') {
    return es.errors.speed_too_high(num(e.details.speed_kmh), num(e.details.limit_kmh) ?? ctx.maxSpeedKmh);
  }
  if (e.code === 'validation_failed') {
    const field = typeof e.details.field === 'string' ? e.details.field : undefined;
    // `text` is only refused for a vehicle-control raw text (RELAY, DYD, HFYD, JAMMER).
    if (field === 'text') return es.commands.rawVehicleControl;
    return es.errors.validation_failed(field ? (FIELDS[field] ?? field) : undefined);
  }
  return KNOWN[e.code] ?? es.errors.generic;
}
