// Types for the HTTP/WebSocket contract in docs/api.md (contract v1).
// Times are ISO 8601 UTC strings; IDs are integers.

export type Role = 'viewer' | 'operator';

export interface User {
  id: number;
  email: string;
  role: Role;
  created_at: string;
}

export type PositionSource = 'gps' | 'lbs';

export interface Position {
  device_id: number;
  device_time: string;
  server_time: string;
  lat: number;
  lon: number;
  speed_kmh: number;
  course: number;
  satellites: number;
  valid_fix: boolean;
  source: PositionSource;
  acc: boolean | null;
  mileage_km: number | null;
  reupload: boolean;
  /** Report reason (GT06 upload mode 0-5); null when the device does not send it. */
  upload_mode: number | null;
  address: string | null;
}

export interface DeviceStatus {
  device_id: number;
  time: string;
  acc: boolean;
  fuel_cut: boolean;
  charging: boolean;
  gps_tracking: boolean;
  armed: boolean;
  /** 0-6 */
  battery_level: number;
  /** 0-4 */
  gsm_level: number;
  /** volts, nullable */
  external_voltage: number | null;
}

export const ALARM_NAMES = ['vibration', 'power_cut', 'acc_on', 'acc_off', 'sos'] as const;
export type AlarmName = (typeof ALARM_NAMES)[number];

export const ALARM_MODES = ['gprs', 'gprs_sms', 'gprs_sms_call'] as const;
export type AlarmMode = (typeof ALARM_MODES)[number];

export interface AlarmSetting {
  enabled: boolean;
  mode: AlarmMode;
}

export interface ConfigProfile {
  timer_acc_on_secs: number;
  timer_acc_off_secs: number;
  alarms: Record<AlarmName, AlarmSetting>;
  center_numbers: string[];
  v3_protocol: boolean;
  ext_voltage_report: boolean;
  iccid_report: boolean;
  timezone: string;
  overspeed_kmh: number | null;
}

export interface Device {
  id: number;
  imei: string;
  name: string;
  plate: string;
  sim_phone: string;
  iccid: string | null;
  operator: string;
  notes: string;
  online: boolean;
  last_seen_at: string | null;
  last_position: Position | null;
  status: DeviceStatus | null;
  profile: ConfigProfile;
  profile_applied_at: string | null;
  created_at: string;
}

/** Body of POST /api/devices. */
export interface DeviceInput {
  imei: string;
  name: string;
  plate: string;
  sim_phone: string;
  operator: string;
  notes: string;
}

/** Body of PATCH /api/devices/{id}. */
export type DevicePatch = Partial<DeviceInput> & { profile?: ConfigProfile };

export const EVENT_TYPES = [
  'sos',
  'power_cut',
  'vibration',
  'acc_on',
  'acc_off',
  'low_battery',
  'external_low_voltage',
  'removal',
  'harsh_acceleration',
  'harsh_braking',
  'jammer',
  'overspeed',
  'geofence_enter',
  'geofence_exit',
  'device_online',
  'device_offline',
  'fuel_cut',
  'fuel_restore',
  'other',
  'trip_start',
  'trip_end',
  'idle',
  'continuous_driving',
  'maintenance_due',
] as const;
export type EventType = (typeof EVENT_TYPES)[number];

export type Severity = 'critical' | 'warning' | 'info';

export const CRITICAL_EVENT_TYPES: readonly EventType[] = ['sos', 'power_cut', 'removal', 'jammer', 'fuel_cut'];
const WARNING_EVENT_TYPES: readonly EventType[] = [
  'vibration',
  'low_battery',
  'external_low_voltage',
  'overspeed',
  'harsh_acceleration',
  'harsh_braking',
  'geofence_enter',
  'geofence_exit',
  'device_offline',
  'idle',
  'continuous_driving',
  'maintenance_due',
];

/** Severity table from docs/api.md. */
export function severityOf(type: EventType): Severity {
  if (CRITICAL_EVENT_TYPES.includes(type)) return 'critical';
  if (WARNING_EVENT_TYPES.includes(type)) return 'warning';
  return 'info';
}

export interface FleetEvent {
  id: number;
  device_id: number;
  time: string;
  type: EventType;
  severity: Severity;
  lat: number | null;
  lon: number | null;
  details: Record<string, unknown>;
  acknowledged_at: string | null;
  acknowledged_by: string | null;
}

export const COMMAND_TYPES = [
  'engine_cut',
  'engine_restore',
  'position_query',
  'status_query',
  'param_query',
  'version_query',
  'reset',
  'set_timer',
  'set_alarm',
  'set_center_numbers',
  'set_timezone',
  'set_v3',
  'set_ext_voltage_report',
  'set_iccid_report',
  'apply_profile',
  'raw',
] as const;
/** Types an operator can send (docs/api.md). `set_jammer` is not one of them. */
export type CommandType = (typeof COMMAND_TYPES)[number];
/** Types found in the command history: also `set_jammer`, the fixed `JAMMER,OFF#` of every profile application (and older rows). */
export type StoredCommandType = CommandType | 'set_jammer';

/** Params per command type (docs/api.md "Command types and params"). */
export interface CommandParamsMap {
  engine_cut: { confirm: true };
  engine_restore: { confirm: true };
  position_query: Record<string, never>;
  status_query: Record<string, never>;
  param_query: Record<string, never>;
  version_query: Record<string, never>;
  reset: Record<string, never>;
  set_timer: { acc_on_secs: number; acc_off_secs: number };
  set_alarm: { alarm: AlarmName; enabled: boolean; mode: AlarmMode };
  set_center_numbers: { numbers: string[] };
  set_timezone: { value: string };
  set_v3: { enabled: boolean };
  set_ext_voltage_report: { enabled: boolean };
  set_iccid_report: { enabled: boolean };
  apply_profile: Record<string, never>;
  raw: { text: string };
}

export type CommandRequest = {
  [K in CommandType]: { type: K; params: CommandParamsMap[K] };
}[CommandType];

export type CommandStatus = 'pending' | 'sent' | 'acknowledged' | 'failed' | 'expired';

export interface Command {
  id: number;
  device_id: number;
  type: StoredCommandType;
  params: Record<string, unknown>;
  text: string;
  status: CommandStatus;
  requested_by: string;
  requested_at: string;
  sent_at: string | null;
  replied_at: string | null;
  reply: string | null;
  error: string | null;
}

export interface PlaceRef {
  lat: number;
  lon: number;
  address: string | null;
}

export interface Trip {
  device_id: number;
  start_time: string;
  end_time: string;
  start: PlaceRef;
  end: PlaceRef;
  distance_km: number;
  duration_s: number;
  max_speed_kmh: number;
  avg_speed_kmh: number;
}

export interface Stop {
  device_id: number;
  start_time: string;
  end_time: string;
  lat: number;
  lon: number;
  address: string | null;
  duration_s: number;
  engine_on: boolean;
}

/** [lon, lat] */
export type LonLat = [number, number];

export interface Geofence {
  id: number;
  name: string;
  kind: 'polygon' | 'circle';
  /** polygon ring (open or closed; the server closes it); `[]` for circles */
  coordinates: LonLat[];
  center: { lat: number; lon: number } | null;
  radius_m: number | null;
  color: string;
  /** empty = all devices */
  device_ids: number[];
}

export type GeofenceInput = Omit<Geofence, 'id'>;

export interface Settings {
  engine_cut_max_speed_kmh: number;
  /** omitted for viewers */
  command_password?: string;
  apn: string;
  server_domain: string;
  server_port: number;
  /** Navigation event thresholds (fleet-wide), docs/api.md "Navigation events". */
  harsh_accel_kmh_per_s: number;
  harsh_brake_kmh_per_s: number;
  stop_speed_kmh: number;
  min_stop_minutes: number;
  idle_minutes: number;
  continuous_driving_minutes: number;
  maintenance_interval_km: number;
}

export interface SetupSms {
  phone: string;
  messages: string[];
}

export const REPORT_KINDS = ['summary', 'trips', 'stops', 'overspeed', 'events', 'geofence_visits'] as const;
export type ReportKind = (typeof REPORT_KINDS)[number];
export type ReportFormat = 'json' | 'csv' | 'xlsx';
export type ReportRow = Record<string, unknown>;

export interface SummaryRow {
  device_id: number;
  distance_km: number;
  engine_hours: number;
  trips: number;
  stops: number;
  max_speed_kmh: number;
  overspeed_count: number;
  alarm_count: number;
}

export interface PushSubscriptionBody {
  endpoint: string;
  keys: { p256dh: string; auth: string };
}

/** Payload of a browser push message (handled by public/sw.js). */
export interface PushPayload {
  event: FleetEvent;
  device_name: string;
}

export interface Health {
  status: string;
  connected_devices: number;
}

export interface DeviceLiveUpdate {
  device_id: number;
  online: boolean;
  last_seen_at: string;
}

/** Messages pushed on GET /api/ws. */
export type LiveMessage =
  | { type: 'position'; data: Position }
  | { type: 'status'; data: DeviceStatus }
  | { type: 'event'; data: FleetEvent }
  | { type: 'command'; data: Command }
  | { type: 'device'; data: DeviceLiveUpdate }
  /** created, edited, profile applied */
  | { type: 'device_updated'; data: Device }
  | { type: 'device_deleted'; data: { device_id: number } }
  /** the client fell behind: refetch everything */
  | { type: 'resync' };

/** Error body: {"error": {code, message, details?}}; `message` is English for logs and never shown. */
export interface ApiErrorBody {
  error: { code: string; message: string; details?: Record<string, unknown> };
}

/** Closed time range [from, to). */
export interface TimeRange {
  from: string;
  to: string;
}

/** Event list query: `to` is optional (the server defaults to now), so lists without it are open-ended. */
export interface EventFilter {
  from: string;
  to?: string;
  device_id?: number;
  type?: EventType;
  unacknowledged?: boolean;
}
