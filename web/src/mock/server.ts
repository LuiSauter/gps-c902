// In-browser implementation of docs/api.md for mock mode (VITE_MOCK=1 / `npm run dev:mock`).
// It keeps state in memory, simulates a moving fleet and pushes live messages with the
// same shapes as GET /api/ws. Errors use the codes and statuses of the "Error codes" table;
// only `xlsx_mock` (501) and `push_unavailable` (503) are mock-specific.
import {
  ALARM_MODES,
  ALARM_NAMES,
  COMMAND_TYPES,
  EVENT_TYPES,
  REPORT_KINDS,
  severityOf,
  type AlarmName,
  type Command,
  type CommandType,
  type ConfigProfile,
  type Device,
  type DeviceStatus,
  type EventType,
  type FleetEvent,
  type Geofence,
  type LiveMessage,
  type Position,
  type ReportKind,
  type ReportRow,
  type Role,
  type Settings,
  type User,
} from '../api/types';
import { isValidImei } from '../lib/csv';
import { closeRing, haversineMeters, pointInPolygon, validateCircle, validatePolygon } from '../lib/geo';
import { defaultProfile, validateProfile } from '../lib/profile';
import { MAX_RANGE_MS, toIsoSeconds } from '../lib/time';
import { PLACES, ROUTES, SEED_VEHICLES, addressFor, pointOnRoute, rng } from './fleet';
import { deriveTripsStops, generateTrack } from './history';

export interface MockRequest {
  method: string;
  url: string;
  body?: unknown;
}

export interface MockResponse {
  status: number;
  body?: unknown;
  /** raw text body (CSV downloads) */
  text?: string;
  headers?: Record<string, string>;
}

export interface SessionStore {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

export interface MockOptions {
  seed?: number;
  /** persists the fake session cookie across reloads (localStorage in the browser) */
  storage?: SessionStore | null;
}

type StoredUser = User & { password: string };

interface Db {
  users: StoredUser[];
  devices: Device[];
  events: FleetEvent[];
  commands: Command[];
  geofences: Geofence[];
  settings: Required<Settings>;
  tracks: Map<number, Position[]>;
}

interface SimState {
  route: number;
  dist: number;
  speed: number;
  parkedUntil: number;
  lastPositionAt: number;
  nextStatusAt: number;
  overspeeding: boolean;
  inside: Set<number>;
  nextToggleAt: number | null;
}

const SESSION_KEY = 'fleet-mock-session';
const STALE_POSITION_MS = 2 * 60_000;
const TICK_MS = 2000;
/** A simulation gap this long (e.g. a throttled background tab) means clients fell behind: emit `resync`. */
const RESYNC_GAP_MS = 30_000;
const COMMAND_PASSWORD_RE = /^[A-Za-z0-9]{1,16}$/;

class HttpError extends Error {
  readonly status: number;
  readonly code: string;
  readonly details: Record<string, unknown> | undefined;
  constructor(status: number, code: string, message: string, details?: Record<string, unknown>) {
    super(message);
    this.status = status;
    this.code = code;
    this.details = details;
  }
}

const now = () => Date.now();
const iso = (ms = now()) => toIsoSeconds(ms);
const clone = <T>(v: T): T => structuredClone(v);
const ok = (body: unknown, status = 200): MockResponse => ({ status, body });
const noContent = (): MockResponse => ({ status: 204 });

function fail(status: number, code: string, message: string, details?: Record<string, unknown>): never {
  throw new HttpError(status, code, message, details);
}

/** 422 validation_failed with details.field. */
function invalid(field: string, message: string): never {
  fail(422, 'validation_failed', message, { field });
}

function asObject(body: unknown): Record<string, unknown> {
  if (!body || typeof body !== 'object' || Array.isArray(body)) fail(400, 'invalid_request', 'JSON object expected');
  return body as Record<string, unknown>;
}

const dateOf = (ms: number) => toIsoSeconds(ms).slice(0, 10);

const ALARM_CMD: Record<AlarmName, string> = {
  vibration: 'SENALM',
  power_cut: 'POWERALM',
  acc_on: 'ACCALM',
  acc_off: 'ACCOFFALM',
  sos: 'SOSALM',
};
const MODE_DIGIT = { gprs: 0, gprs_sms: 1, gprs_sms_call: 2 } as const;
const onOff = (v: unknown) => (v ? 'ON' : 'OFF');

/** SMS-style text sent in the 0x80 packet (best effort; the server's T5 builders are authoritative). */
export function commandText(type: CommandType, params: Record<string, unknown>, password: string): string {
  switch (type) {
    case 'engine_cut':
      return `DYD,${password}#`;
    case 'engine_restore':
      return `HFYD,${password}#`;
    case 'position_query':
      return 'DWXX#';
    case 'status_query':
      return 'STATUS#';
    case 'param_query':
      return 'PARAM#';
    case 'version_query':
      return 'VERSION#';
    case 'reset':
      return 'RESET#';
    case 'set_timer':
      return `TIMER,${params.acc_on_secs},${params.acc_off_secs}#`;
    case 'set_alarm': {
      const alarm = params.alarm as AlarmName;
      const mode = MODE_DIGIT[params.mode as keyof typeof MODE_DIGIT] ?? 0;
      return `${ALARM_CMD[alarm]},${onOff(params.enabled)},${mode}#`;
    }
    case 'set_jammer':
      return `JAMMER,${onOff(params.enabled)}#`;
    case 'set_center_numbers': {
      const numbers = (params.numbers as string[]) ?? [];
      return numbers.length ? `CENTER,A,${numbers.join(',')}#` : 'CENTER,D#';
    }
    case 'set_timezone':
      return `GMT,${params.value}#`;
    case 'set_v3':
      return `SZCS#GT06SEL=${params.enabled ? 1 : 0}`;
    case 'set_ext_voltage_report':
      return `GT06IEXVOL,${onOff(params.enabled)}#`;
    case 'set_iccid_report':
      return `GT06ICCID,${onOff(params.enabled)}#`;
    case 'apply_profile':
      return 'TIMER/ALARMS/CENTER/GMT…';
    case 'raw':
      return String(params.text ?? '');
  }
}

function validateCommandParams(type: CommandType, p: Record<string, unknown>): void {
  const bad = (field: string, msg: string) => invalid(`params.${field}`, msg);
  switch (type) {
    case 'engine_cut':
      if (p.confirm !== true) fail(422, 'confirmation_required', 'engine_cut requires {"confirm": true}');
      return;
    case 'set_timer': {
      const on = p.acc_on_secs;
      const off = p.acc_off_secs;
      if (!Number.isInteger(on) || (on as number) < 5 || (on as number) > 60) bad('acc_on_secs', 'acc_on_secs must be 5-60');
      if (!Number.isInteger(off) || (off as number) < 5 || (off as number) > 1800) bad('acc_off_secs', 'acc_off_secs must be 5-1800');
      return;
    }
    case 'set_alarm':
      if (!ALARM_NAMES.includes(p.alarm as AlarmName)) bad('alarm', 'unknown alarm');
      if (!ALARM_MODES.includes(p.mode as (typeof ALARM_MODES)[number])) bad('mode', 'unknown mode');
      if (typeof p.enabled !== 'boolean') bad('enabled', 'enabled must be boolean');
      return;
    case 'set_center_numbers':
      if (!Array.isArray(p.numbers) || p.numbers.length > 3) bad('numbers', 'numbers: up to 3');
      return;
    case 'set_timezone':
      if (typeof p.value !== 'string' || !p.value) bad('value', 'value required');
      return;
    case 'set_jammer':
    case 'set_v3':
    case 'set_ext_voltage_report':
    case 'set_iccid_report':
      if (typeof p.enabled !== 'boolean') bad('enabled', 'enabled must be boolean');
      return;
    case 'raw':
      if (typeof p.text !== 'string' || !p.text.trim()) bad('text', 'text required');
      return;
    default:
      return;
  }
}

function toCsv(rows: ReportRow[]): string {
  const cols = Array.from(rows.reduce((s, r) => (Object.keys(r).forEach((k) => s.add(k)), s), new Set<string>()));
  const cell = (v: unknown) => {
    const s = v === null || v === undefined ? '' : String(v);
    return /[",\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
  };
  return [cols.join(','), ...rows.map((r) => cols.map((c) => cell(r[c])).join(','))].join('\n') + '\n';
}

export class MockServer {
  readonly db: Db;
  private sessionUserId: number | null = null;
  private readonly storage: SessionStore | null;
  private readonly listeners = new Set<(m: LiveMessage) => void>();
  private readonly timers = new Set<ReturnType<typeof setTimeout>>();
  private simTimer: ReturnType<typeof setInterval> | null = null;
  private readonly random: () => number;
  private readonly sim = new Map<number, SimState>();
  private readonly startedAt = now();
  private failedLogins: number[] = [];
  private lastTickAt: number | null = null;
  private seq = { device: 0, event: 0, command: 0, geofence: 0, user: 0 };

  constructor(opts: MockOptions = {}) {
    this.random = rng(opts.seed ?? 42);
    this.storage = opts.storage ?? null;
    this.db = this.seed();
    const saved = this.storage?.getItem(SESSION_KEY);
    if (saved && this.db.users.some((u) => u.id === Number(saved))) this.sessionUserId = Number(saved);
  }

  // ---------------------------------------------------------------- live stream

  subscribe(fn: (m: LiveMessage) => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  isAuthenticated(): boolean {
    return this.currentUser() !== null;
  }

  private emit(msg: LiveMessage): void {
    const copy = clone(msg);
    for (const fn of this.listeners) fn(copy);
  }

  private later(fn: () => void, ms: number): void {
    const t = setTimeout(() => {
      this.timers.delete(t);
      fn();
    }, ms);
    this.timers.add(t);
  }

  startSimulation(intervalMs = TICK_MS): void {
    if (this.simTimer) return;
    this.simTimer = setInterval(() => this.tick(intervalMs / 1000), intervalMs);
  }

  stop(): void {
    if (this.simTimer) clearInterval(this.simTimer);
    this.simTimer = null;
    for (const t of this.timers) clearTimeout(t);
    this.timers.clear();
  }

  // ---------------------------------------------------------------- seed

  private seed(): Db {
    const r = this.random;
    const t = now();
    const settings: Required<Settings> = {
      engine_cut_max_speed_kmh: 20,
      command_password: '000000',
      apn: 'internet.entel.bo',
      server_domain: 'gps.nextlogsrl.com',
      server_port: 5023,
    };
    const users: StoredUser[] = [
      { id: 1, username: 'admin', role: 'operator', created_at: iso(t - 30 * 86_400_000), password: 'admin' },
      { id: 2, username: 'viewer', role: 'viewer', created_at: iso(t - 20 * 86_400_000), password: 'viewer' },
    ];
    this.seq.user = 2;
    const devices: Device[] = SEED_VEHICLES.map((v, i) => {
      const id = i + 1;
      const offline = id === 5;
      const parked = id === 3;
      const dist = r() * 15_000;
      const speed = offline || parked ? 0 : id === 1 ? 45 : 20 + Math.round(r() * 30);
      const posTime = offline ? t - 3 * 3600_000 : t - 5_000;
      const { p, course } = pointOnRoute(ROUTES[v.route]!, dist);
      const lbs = id === 4;
      const position: Position = {
        device_id: id,
        device_time: iso(posTime),
        server_time: iso(posTime + 1000),
        lat: p.lat,
        lon: p.lon,
        speed_kmh: speed,
        course,
        satellites: lbs ? 0 : 8 + (id % 4),
        valid_fix: !lbs,
        source: lbs ? 'lbs' : 'gps',
        acc: !parked,
        mileage_km: 10_000 + id * 1_234.5,
        reupload: false,
        address: addressFor(p),
      };
      const status: DeviceStatus = {
        device_id: id,
        time: iso(posTime),
        acc: !parked,
        fuel_cut: false,
        charging: !offline,
        gps_tracking: true,
        armed: parked,
        battery_level: offline ? 2 : 4 + (id % 3),
        gsm_level: offline ? 0 : 2 + (id % 3),
        external_voltage: offline ? null : id === 4 ? 11.4 : 12.4 + (id % 3) * 0.4,
      };
      this.sim.set(id, {
        route: v.route,
        dist,
        speed,
        parkedUntil: parked ? t + 3 * 60_000 : 0,
        lastPositionAt: posTime,
        nextStatusAt: t + 10_000 + id * 2000,
        overspeeding: false,
        inside: new Set(),
        nextToggleAt: offline ? t + 90_000 : null,
      });
      return {
        id,
        imei: `86${String(id).padStart(13, '0')}`,
        name: v.name,
        plate: v.plate,
        sim_phone: `+5917${String(1_234_567 + id * 1_111_111).slice(-7)}`,
        iccid: `8959101${String(id).padStart(12, '0')}`,
        operator: v.operator,
        notes: '',
        online: !offline,
        last_seen_at: iso(posTime),
        last_position: position,
        status,
        profile: { ...clone(defaultProfile), center_numbers: ['+59170000000'] },
        profile_applied_at: iso(t - (10 - id) * 86_400_000),
        created_at: iso(t - 30 * 86_400_000),
      };
    });
    this.seq.device = devices.length;

    const depot = PLACES[20]!;
    const geofences: Geofence[] = [
      {
        id: 1,
        name: 'Depósito El Alto',
        kind: 'circle',
        coordinates: [],
        center: { lat: depot.lat, lon: depot.lon },
        radius_m: 400,
        color: '#22c55e',
        device_ids: [],
      },
      {
        id: 2,
        name: 'Casco urbano Centro',
        kind: 'polygon',
        coordinates: closeRing([
          [-68.1395, -16.4925],
          [-68.1265, -16.4925],
          [-68.1255, -16.5045],
          [-68.1385, -16.5045],
        ]),
        center: null,
        radius_m: null,
        color: '#3b82f6',
        device_ids: [1, 2, 4],
      },
      {
        id: 3,
        name: 'Zona Sur',
        kind: 'polygon',
        coordinates: closeRing([
          [-68.095, -16.52],
          [-68.064, -16.52],
          [-68.064, -16.548],
          [-68.095, -16.548],
        ]),
        center: null,
        radius_m: null,
        color: '#f59e0b',
        device_ids: [3, 5],
      },
    ];
    this.seq.geofence = geofences.length;

    const events: FleetEvent[] = [];
    const types: EventType[] = [
      'vibration',
      'acc_on',
      'acc_off',
      'overspeed',
      'harsh_braking',
      'harsh_acceleration',
      'geofence_enter',
      'geofence_exit',
      'low_battery',
      'external_low_voltage',
      'power_cut',
      'sos',
      'device_offline',
      'device_online',
      'removal',
      'jammer',
    ];
    for (let i = 0; i < 45; i += 1) {
      const deviceId = 1 + Math.floor(r() * devices.length);
      const type = types[Math.floor(r() * types.length)]!;
      const time = t - Math.floor(r() * 72 * 3600_000) - 600_000;
      const d = devices[deviceId - 1]!;
      const lat = d.last_position!.lat + (r() - 0.5) * 0.02;
      const lon = d.last_position!.lon + (r() - 0.5) * 0.02;
      const acked = time < t - 6 * 3600_000 && r() < 0.8;
      events.push({
        id: 0,
        device_id: deviceId,
        time: iso(time),
        type,
        severity: severityOf(type),
        lat,
        lon,
        details: this.detailsFor(type, deviceId, 60 + Math.round(r() * 40), 1 + Math.floor(r() * 3)),
        acknowledged_at: acked ? iso(time + 15 * 60_000) : null,
        acknowledged_by: acked ? 'admin' : null,
      });
    }
    events.sort((a, b) => Date.parse(a.time) - Date.parse(b.time));
    events.forEach((e) => (e.id = ++this.seq.event));

    const commands: Command[] = [];
    const histCmd = (deviceId: number, type: CommandType, agoMs: number, reply: string) => {
      const at = t - agoMs;
      commands.push({
        id: ++this.seq.command,
        device_id: deviceId,
        type,
        params: {},
        text: commandText(type, {}, settings.command_password),
        status: 'acknowledged',
        requested_by: 'admin',
        requested_at: iso(at),
        sent_at: iso(at + 1000),
        replied_at: iso(at + 4000),
        reply,
        error: null,
      });
    };
    histCmd(1, 'status_query', 26 * 3600_000, 'Battery:100%,GPRS:Link Up,GSM Signal Level:Strong,GPS:Positioning,ACC:ON');
    histCmd(1, 'version_query', 25 * 3600_000, 'C902_4G_V2.1.08');
    histCmd(3, 'param_query', 5 * 3600_000, 'IMEI:860000000000003;TIMER:10,300;SENALM:ON,0;SOSALM:ON,0;GMT:W,4,0');

    return { users, devices, events, commands, geofences, settings, tracks: new Map() };
  }

  private detailsFor(type: EventType, _deviceId: number, speed: number, geofenceId: number): Record<string, unknown> {
    if (type === 'overspeed') return { speed_kmh: speed, limit_kmh: 80 };
    if (type === 'geofence_enter' || type === 'geofence_exit') return { geofence_id: geofenceId };
    if (type === 'external_low_voltage') return { voltage: 11.2 };
    return {};
  }

  // ---------------------------------------------------------------- helpers

  private currentUser(): StoredUser | null {
    return this.db.users.find((u) => u.id === this.sessionUserId) ?? null;
  }

  private requireUser(): StoredUser {
    const u = this.currentUser();
    if (!u) fail(401, 'unauthorized', 'Login required');
    return u;
  }

  private requireOperator(): StoredUser {
    const u = this.requireUser();
    if (u.role !== 'operator') fail(403, 'forbidden', 'Operator role required');
    return u;
  }

  private device(id: number): Device {
    const d = this.db.devices.find((x) => x.id === id);
    if (!d) fail(404, 'not_found', 'Device not found');
    return d;
  }

  /** Half-open [from, to); `to` defaults to now. */
  private range(q: URLSearchParams): { from: number; to: number } {
    const from = Date.parse(q.get('from') ?? '');
    const to = q.get('to') ? Date.parse(q.get('to')!) : now();
    if (Number.isNaN(from) || Number.isNaN(to)) fail(400, 'invalid_request', 'from is required and from/to must be ISO UTC');
    if (from >= to) invalid('to', 'from must be before to');
    if (to - from > MAX_RANGE_MS) fail(422, 'range_too_long', 'Ranges are capped at 31 days');
    return { from, to };
  }

  private publicUser(u: StoredUser): User {
    return { id: u.id, username: u.username, role: u.role, created_at: u.created_at };
  }

  private addEvent(deviceId: number, type: EventType, details: Record<string, unknown> = {}): FleetEvent {
    const d = this.db.devices.find((x) => x.id === deviceId);
    const e: FleetEvent = {
      id: ++this.seq.event,
      device_id: deviceId,
      time: iso(),
      type,
      severity: severityOf(type),
      lat: d?.last_position?.lat ?? null,
      lon: d?.last_position?.lon ?? null,
      details,
      acknowledged_at: null,
      acknowledged_by: null,
    };
    this.db.events.push(e);
    if (this.db.events.length > 5000) this.db.events.shift();
    this.emit({ type: 'event', data: e });
    return e;
  }

  private setStatus(d: Device, patch: Partial<DeviceStatus>): void {
    const base: DeviceStatus = d.status ?? {
      device_id: d.id,
      time: iso(),
      acc: false,
      fuel_cut: false,
      charging: true,
      gps_tracking: true,
      armed: false,
      battery_level: 6,
      gsm_level: 4,
      external_voltage: 12.6,
    };
    d.status = { ...base, ...patch, device_id: d.id, time: iso() };
    this.emit({ type: 'status', data: d.status });
  }

  private positionsFor(d: Device, from: number, to: number): Position[] {
    const sim = this.sim.get(d.id);
    const genEnd = Math.min(to, this.startedAt - 60_000, d.id === 5 ? this.startedAt - 3 * 3600_000 : Infinity);
    const generated = sim && genEnd > from ? generateTrack(d.id, sim.route, from, genEnd) : [];
    const live = (this.db.tracks.get(d.id) ?? []).filter((p) => {
      const ms = Date.parse(p.device_time);
      return ms >= from && ms < to;
    });
    return [...generated, ...live].sort((a, b) => Date.parse(a.device_time) - Date.parse(b.device_time));
  }

  // ---------------------------------------------------------------- commands

  private createCommand(d: Device, type: CommandType, params: Record<string, unknown>, by: string): Command {
    const cmd: Command = {
      id: ++this.seq.command,
      device_id: d.id,
      type,
      params,
      text: commandText(type, params, this.db.settings.command_password),
      status: 'pending',
      requested_by: by,
      requested_at: iso(),
      sent_at: null,
      replied_at: null,
      reply: null,
      error: null,
    };
    this.db.commands.push(cmd);
    this.emit({ type: 'command', data: cmd });
    if (d.online) this.deliver(cmd);
    return cmd;
  }

  private deliver(cmd: Command): void {
    this.later(() => {
      const d = this.db.devices.find((x) => x.id === cmd.device_id);
      if (!d?.online || cmd.status !== 'pending') return;
      cmd.status = 'sent';
      cmd.sent_at = iso();
      this.emit({ type: 'command', data: cmd });
      this.later(() => this.complete(cmd), 2500);
    }, 1000);
  }

  private complete(cmd: Command): void {
    const d = this.db.devices.find((x) => x.id === cmd.device_id);
    if (!d) return;
    if (cmd.type === 'raw' && !cmd.text.trim().endsWith('#')) {
      cmd.status = 'failed';
      cmd.error = 'Device did not answer (texts must end with #)';
      cmd.replied_at = iso();
      this.emit({ type: 'command', data: cmd });
      return;
    }
    cmd.status = 'acknowledged';
    cmd.replied_at = iso();
    cmd.reply = this.replyFor(cmd, d);
    this.emit({ type: 'command', data: cmd });
    switch (cmd.type) {
      case 'engine_cut':
        this.setStatus(d, { fuel_cut: true });
        this.addEvent(d.id, 'fuel_cut', { command_id: cmd.id, requested_by: cmd.requested_by });
        break;
      case 'engine_restore':
        this.setStatus(d, { fuel_cut: false });
        this.addEvent(d.id, 'fuel_restore', { command_id: cmd.id, requested_by: cmd.requested_by });
        break;
      case 'position_query':
        if (d.last_position) {
          d.last_position = { ...d.last_position, device_time: iso(), server_time: iso() };
          this.emit({ type: 'position', data: d.last_position });
        }
        break;
      case 'status_query':
        this.setStatus(d, {});
        break;
      case 'apply_profile':
        d.profile_applied_at = iso();
        this.emit({ type: 'device_updated', data: d });
        break;
      case 'reset':
        this.setOnline(d, false, false);
        this.later(() => this.setOnline(d, true, false), 8000);
        break;
      default:
        break;
    }
  }

  private replyFor(cmd: Command, d: Device): string {
    const p = d.last_position;
    switch (cmd.type) {
      case 'engine_cut':
        return 'DYD=Success!';
      case 'engine_restore':
        return 'HFYD=Success!';
      case 'status_query':
        return `Battery:${Math.round(((d.status?.battery_level ?? 6) / 6) * 100)}%,GPRS:Link Up,GSM Signal Level:${d.status?.gsm_level ?? 4},GPS:Positioning,ACC:${d.status?.acc ? 'ON' : 'OFF'},Oil:${d.status?.fuel_cut ? 'Cut' : 'Connect'}`;
      case 'param_query':
        return `IMEI:${d.imei};TIMER:${d.profile.timer_acc_on_secs},${d.profile.timer_acc_off_secs};SENALM:${onOff(d.profile.alarms.vibration.enabled)};SOSALM:${onOff(d.profile.alarms.sos.enabled)};GMT:${d.profile.timezone};SERVER:1,${this.db.settings.server_domain},${this.db.settings.server_port}`;
      case 'version_query':
        return 'C902_4G_V2.1.08';
      case 'position_query':
        return p ? `Lat:${p.lat.toFixed(6)},Lon:${p.lon.toFixed(6)},Speed:${p.speed_kmh}` : 'No position';
      case 'reset':
        return 'Reset OK';
      default:
        return 'OK';
    }
  }

  private setOnline(d: Device, online: boolean, withEvent = true): void {
    if (d.online === online) return;
    d.online = online;
    d.last_seen_at = iso();
    this.emit({ type: 'device', data: { device_id: d.id, online, last_seen_at: d.last_seen_at } });
    if (withEvent) this.addEvent(d.id, online ? 'device_online' : 'device_offline');
    if (online) {
      for (const c of this.db.commands) if (c.device_id === d.id && c.status === 'pending') this.deliver(c);
    }
  }

  // ---------------------------------------------------------------- simulation

  /** Advances the fake fleet by dt seconds and emits live messages. */
  tick(dt = TICK_MS / 1000): void {
    const t = now();
    const r = this.random;
    if (this.lastTickAt !== null && t - this.lastTickAt > RESYNC_GAP_MS) this.emit({ type: 'resync' });
    this.lastTickAt = t;
    for (const d of this.db.devices) {
      const s = this.sim.get(d.id);
      if (!s) continue;
      if (s.nextToggleAt !== null && t >= s.nextToggleAt) {
        this.setOnline(d, !d.online);
        s.nextToggleAt = t + (d.online ? 180_000 : 120_000);
        s.lastPositionAt = 0;
      }
      if (!d.online) continue;

      const wasMoving = s.speed > 0;
      const accBefore = d.status?.acc ?? true;
      if (d.status?.fuel_cut || t < s.parkedUntil) {
        s.speed = Math.max(0, s.speed - 25);
      } else {
        if (s.speed === 0) s.speed = 12;
        s.speed = Math.max(8, Math.min(95, s.speed + (r() - 0.48) * 14));
        if (r() < 0.006) s.parkedUntil = t + (60 + r() * 120) * 1000;
        else if (r() < 0.02) s.parkedUntil = t + (10 + r() * 20) * 1000;
      }
      const longPark = s.parkedUntil - t > 50_000;
      const acc = !d.status?.fuel_cut && !(s.speed === 0 && longPark);
      if (acc !== accBefore) {
        this.setStatus(d, { acc, armed: !acc });
        const alarm = acc ? 'acc_on' : 'acc_off';
        if (d.profile.alarms[alarm].enabled) this.addEvent(d.id, alarm);
      }

      s.dist += (s.speed / 3.6) * dt;
      const moving = s.speed > 0;
      if (moving || wasMoving || t - s.lastPositionAt >= 30_000) {
        const { p, course } = pointOnRoute(ROUTES[s.route]!, s.dist);
        const lbs = d.id === 4 && r() < 0.3;
        const lat = lbs ? p.lat + (r() - 0.5) * 0.004 : p.lat;
        const lon = lbs ? p.lon + (r() - 0.5) * 0.004 : p.lon;
        const prev = d.last_position;
        const pos: Position = {
          device_id: d.id,
          device_time: iso(t),
          server_time: iso(t),
          lat,
          lon,
          speed_kmh: Math.round(s.speed),
          course: moving ? course : (prev?.course ?? course),
          satellites: lbs ? 0 : 7 + Math.floor(r() * 5),
          valid_fix: !lbs,
          source: lbs ? 'lbs' : 'gps',
          acc,
          mileage_km: Math.round(((prev?.mileage_km ?? 0) + ((s.speed / 3.6) * dt) / 1000) * 10) / 10,
          reupload: false,
          address: addressFor({ lat, lon }),
        };
        d.last_position = pos;
        d.last_seen_at = pos.device_time;
        s.lastPositionAt = t;
        const track = this.db.tracks.get(d.id) ?? [];
        track.push(pos);
        if (track.length > 20_000) track.shift();
        this.db.tracks.set(d.id, track);
        this.emit({ type: 'position', data: pos });
        this.checkRules(d, s, pos);
      }

      if (t >= s.nextStatusAt) {
        s.nextStatusAt = t + 20_000;
        this.setStatus(d, {
          gsm_level: Math.max(1, Math.min(4, (d.status?.gsm_level ?? 3) + Math.round((r() - 0.5) * 2))),
          battery_level: Math.max(3, Math.min(6, (d.status?.battery_level ?? 6) + Math.round((r() - 0.5) * 1.2))),
          external_voltage: d.id === 4 ? 11.3 + r() * 0.3 : 12.4 + r() * 1.4,
          charging: true,
        });
      }
    }

    if (r() < 1 / 40) this.randomAlarm();
  }

  private checkRules(d: Device, s: SimState, pos: Position): void {
    const limit = d.profile.overspeed_kmh;
    if (limit !== null && pos.speed_kmh > limit && !s.overspeeding) {
      s.overspeeding = true;
      this.addEvent(d.id, 'overspeed', { speed_kmh: pos.speed_kmh, limit_kmh: limit });
    } else if (limit === null || pos.speed_kmh <= limit - 5) {
      s.overspeeding = false;
    }
    for (const g of this.db.geofences) {
      if (g.device_ids.length && !g.device_ids.includes(d.id)) continue;
      const inside = this.insideGeofence(g, pos);
      const was = s.inside.has(g.id);
      if (inside && !was) {
        s.inside.add(g.id);
        this.addEvent(d.id, 'geofence_enter', { geofence_id: g.id });
      } else if (!inside && was) {
        s.inside.delete(g.id);
        this.addEvent(d.id, 'geofence_exit', { geofence_id: g.id });
      }
    }
  }

  private insideGeofence(g: Geofence, p: { lat: number; lon: number }): boolean {
    if (g.kind === 'circle' && g.center && g.radius_m) return haversineMeters(g.center, p) <= g.radius_m;
    if (g.kind === 'polygon' && g.coordinates) return pointInPolygon(p, g.coordinates);
    return false;
  }

  private randomAlarm(): void {
    const r = this.random;
    const online = this.db.devices.filter((d) => d.online);
    const d = online[Math.floor(r() * online.length)];
    if (!d) return;
    const table: [EventType, number][] = [
      ['vibration', 3],
      ['harsh_braking', 2],
      ['harsh_acceleration', 2],
      ['low_battery', 1],
      ['external_low_voltage', 1],
      ['sos', 1.2],
      ['power_cut', 1.2],
      ['removal', 0.5],
      ['jammer', 0.4],
    ];
    const total = table.reduce((a, [, w]) => a + w, 0);
    let pick = r() * total;
    let type: EventType = 'vibration';
    for (const [tp, w] of table) {
      pick -= w;
      if (pick <= 0) {
        type = tp;
        break;
      }
    }
    const alarmKey = (ALARM_NAMES as readonly string[]).includes(type) ? (type as AlarmName) : null;
    if (alarmKey && !d.profile.alarms[alarmKey].enabled) return;
    if (type === 'jammer' && d.profile.jammer && !d.status?.fuel_cut) {
      this.addEvent(d.id, 'jammer');
      this.setStatus(d, { fuel_cut: true });
      this.addEvent(d.id, 'fuel_cut', { reason: 'jammer' });
      return;
    }
    if (type === 'power_cut') {
      this.setStatus(d, { charging: false, external_voltage: 0 });
    }
    this.addEvent(d.id, type, type === 'external_low_voltage' ? { voltage: 11.1 } : {});
  }

  // ---------------------------------------------------------------- reports

  private report(kind: ReportKind, from: number, to: number, deviceId: number | null): ReportRow[] {
    const devices = this.db.devices.filter((d) => deviceId === null || d.id === deviceId);
    const events = this.db.events.filter((e) => {
      const t = Date.parse(e.time);
      return t >= from && t < to && (deviceId === null || e.device_id === deviceId);
    });
    switch (kind) {
      case 'summary':
        return devices.map((d) => {
          const { trips, stops } = deriveTripsStops(this.positionsFor(d, from, to));
          const engineSecs =
            trips.reduce((a, t) => a + t.duration_s, 0) + stops.filter((s) => s.engine_on).reduce((a, s) => a + s.duration_s, 0);
          const mine = events.filter((e) => e.device_id === d.id);
          return {
            device_id: d.id,
            distance_km: Math.round(trips.reduce((a, t) => a + t.distance_km, 0) * 10) / 10,
            engine_hours: Math.round((engineSecs / 3600) * 10) / 10,
            trips: trips.length,
            stops: stops.length,
            max_speed_kmh: Math.max(0, ...trips.map((t) => t.max_speed_kmh)),
            overspeed_count: mine.filter((e) => e.type === 'overspeed').length,
            alarm_count: mine.filter((e) => e.severity !== 'info').length,
          };
        });
      case 'trips':
        return devices.flatMap((d) =>
          deriveTripsStops(this.positionsFor(d, from, to)).trips.map((t) => ({
            device_id: t.device_id,
            start_time: t.start_time,
            end_time: t.end_time,
            start_address: t.start.address,
            end_address: t.end.address,
            distance_km: t.distance_km,
            duration_s: t.duration_s,
            max_speed_kmh: t.max_speed_kmh,
            avg_speed_kmh: t.avg_speed_kmh,
          })),
        );
      case 'stops':
        return devices.flatMap((d) =>
          deriveTripsStops(this.positionsFor(d, from, to)).stops.map((s) => ({
            device_id: s.device_id,
            start_time: s.start_time,
            end_time: s.end_time,
            address: s.address,
            duration_s: s.duration_s,
            engine_on: s.engine_on,
          })),
        );
      case 'overspeed':
        return events
          .filter((e) => e.type === 'overspeed')
          .map((e) => ({ device_id: e.device_id, time: e.time, speed_kmh: e.details.speed_kmh, limit_kmh: e.details.limit_kmh, lat: e.lat, lon: e.lon }));
      case 'events':
        return events
          .slice()
          .reverse()
          .map((e) => ({ device_id: e.device_id, time: e.time, type: e.type, severity: e.severity, lat: e.lat, lon: e.lon, acknowledged_by: e.acknowledged_by }));
      case 'geofence_visits': {
        const rows: ReportRow[] = [];
        for (const d of devices) {
          const track = this.positionsFor(d, from, to);
          for (const g of this.db.geofences) {
            if (g.device_ids.length && !g.device_ids.includes(d.id)) continue;
            // Same semantics as `geofence_visits` in crates/rules/src/reports.rs: a visit
            // already open at the start of the range has no enter_time, one still open at
            // its end has no exit_time, and duration_s needs both.
            let inside = false;
            let enter: Position | null = null;
            track.forEach((p, i) => {
              const now = this.insideGeofence(g, p);
              if (now && !inside) enter = i === 0 ? null : p;
              if (!now && inside) rows.push(this.visitRow(d.id, g, enter, p));
              inside = now;
            });
            if (inside) rows.push(this.visitRow(d.id, g, enter, null));
          }
        }
        return rows.sort(
          (a, b) => Number(a.device_id) - Number(b.device_id) || String(a.enter_time ?? '').localeCompare(String(b.enter_time ?? '')),
        );
      }
    }
  }

  /** A `GeofenceVisitRow` of crates/rules/src/reports.rs. */
  private visitRow(deviceId: number, g: Geofence, enter: Position | null, exit: Position | null): ReportRow {
    return {
      device_id: deviceId,
      geofence_id: g.id,
      geofence_name: g.name,
      enter_time: enter?.device_time ?? null,
      exit_time: exit?.device_time ?? null,
      duration_s: enter && exit ? Math.round((Date.parse(exit.device_time) - Date.parse(enter.device_time)) / 1000) : null,
    };
  }

  // ---------------------------------------------------------------- validation

  private validateDeviceFields(b: Record<string, unknown>, existingId: number | null): void {
    if ('imei' in b) {
      if (typeof b.imei !== 'string' || !isValidImei(b.imei)) fail(422, 'invalid_imei', 'IMEI must be exactly 15 digits');
      if (this.db.devices.some((d) => d.imei === b.imei && d.id !== existingId)) fail(409, 'imei_taken', 'IMEI already registered');
    }
    if ('name' in b && (typeof b.name !== 'string' || !b.name.trim())) invalid('name', 'Name is required');
    for (const k of ['plate', 'sim_phone', 'operator', 'notes']) {
      if (k in b && typeof b[k] !== 'string') invalid(k, `${k} must be a string`);
    }
    if ('profile' in b) {
      if (!b.profile || typeof b.profile !== 'object') invalid('profile', 'profile must be an object');
      const first = Object.keys(validateProfile(b.profile as ConfigProfile))[0];
      if (first) invalid(`profile.${first}`, `profile.${first} is invalid`);
    }
  }

  private validateGeofence(g: Omit<Geofence, 'id'>): void {
    if (typeof g.name !== 'string' || !g.name.trim()) invalid('name', 'Name is required');
    if (!/^#[0-9a-fA-F]{6}$/.test(g.color ?? '')) invalid('color', 'Color must be #rrggbb');
    if (g.kind === 'polygon') {
      if (validatePolygon(g.coordinates)) invalid('coordinates', 'Polygon needs at least 3 distinct points');
    } else if (g.kind === 'circle') {
      if (validateCircle(g.center, 10)) invalid('center', 'Circle needs a center');
      if (validateCircle(g.center, g.radius_m ?? Number.NaN)) invalid('radius_m', 'radius_m must be 10-100000');
    } else invalid('kind', 'kind must be polygon or circle');
    if (!Array.isArray(g.device_ids) || g.device_ids.some((id) => !this.db.devices.some((d) => d.id === id))) {
      invalid('device_ids', 'Unknown device id');
    }
  }

  /** Polygon rings may arrive open or closed (closed here); a circle's coordinates is []. */
  private normalizeGeofence(g: Omit<Geofence, 'id'>): Omit<Geofence, 'id'> {
    const coordinates = Array.isArray(g.coordinates) ? g.coordinates : [];
    return g.kind === 'polygon'
      ? { ...g, coordinates: closeRing(coordinates), center: null, radius_m: null }
      : { ...g, coordinates: [] };
  }

  /** "Delete of a device with positions" is refused (docs/api.md). */
  private hasHistory(d: Device): boolean {
    return d.last_position !== null || this.sim.has(d.id) || (this.db.tracks.get(d.id)?.length ?? 0) > 0;
  }

  private operatorCount(): number {
    return this.db.users.filter((u) => u.role === 'operator').length;
  }

  // ---------------------------------------------------------------- HTTP

  async handle(req: MockRequest): Promise<MockResponse> {
    try {
      return this.route(req);
    } catch (e) {
      if (e instanceof HttpError) {
        const error = { code: e.code, message: e.message, ...(e.details ? { details: e.details } : {}) };
        return { status: e.status, body: { error } };
      }
      return { status: 500, body: { error: { code: 'internal', message: e instanceof Error ? e.message : String(e) } } };
    }
  }

  private route(req: MockRequest): MockResponse {
    const url = new URL(req.url, 'http://mock.local');
    const path = url.pathname.replace(/\/+$/, '');
    const q = url.searchParams;
    const m = req.method.toUpperCase();
    let params: string[] = [];
    const is = (method: string, re: RegExp) => {
      if (m !== method) return false;
      const match = re.exec(path);
      if (!match) return false;
      params = match.slice(1);
      return true;
    };
    const id = () => Number(params[0]);

    // --- public
    if (is('GET', /^\/api\/health$/)) {
      return ok({ status: 'ok', connected_devices: this.db.devices.filter((d) => d.online).length });
    }
    if (is('POST', /^\/api\/auth\/login$/)) {
      const t = now();
      this.failedLogins = this.failedLogins.filter((x) => t - x < 60_000);
      if (this.failedLogins.length >= 5) fail(429, 'rate_limited', 'Too many attempts');
      const b = asObject(req.body);
      const u = this.db.users.find((x) => x.username === b.username && x.password === b.password);
      if (!u) {
        this.failedLogins.push(t);
        fail(401, 'invalid_credentials', 'Invalid username or password');
      }
      this.sessionUserId = u.id;
      this.storage?.setItem(SESSION_KEY, String(u.id));
      return ok(this.publicUser(u));
    }

    // --- authenticated
    const user = this.requireUser();

    if (is('POST', /^\/api\/auth\/logout$/)) {
      this.sessionUserId = null;
      this.storage?.removeItem(SESSION_KEY);
      return noContent();
    }
    if (is('GET', /^\/api\/auth\/me$/)) return ok(this.publicUser(user));

    // devices
    if (is('GET', /^\/api\/devices$/)) return ok(clone(this.db.devices));
    if (is('POST', /^\/api\/devices$/)) {
      this.requireOperator();
      const b = asObject(req.body);
      if (!('imei' in b)) fail(422, 'invalid_imei', 'IMEI is required');
      if (!('name' in b)) invalid('name', 'Name is required');
      this.validateDeviceFields(b, null);
      const d: Device = {
        id: ++this.seq.device,
        imei: String(b.imei),
        name: String(b.name).trim(),
        plate: String(b.plate ?? ''),
        sim_phone: String(b.sim_phone ?? ''),
        iccid: null,
        operator: String(b.operator ?? ''),
        notes: String(b.notes ?? ''),
        online: false,
        last_seen_at: null,
        last_position: null,
        status: null,
        profile: clone(defaultProfile),
        profile_applied_at: null,
        created_at: iso(),
      };
      this.db.devices.push(d);
      this.emit({ type: 'device_updated', data: d });
      return ok(clone(d), 201);
    }
    if (is('GET', /^\/api\/devices\/(\d+)$/)) return ok(clone(this.device(id())));
    if (is('PATCH', /^\/api\/devices\/(\d+)$/)) {
      const op = this.requireOperator();
      const d = this.device(id());
      const b = asObject(req.body);
      this.validateDeviceFields(b, d.id);
      for (const k of ['imei', 'name', 'plate', 'sim_phone', 'operator', 'notes'] as const) {
        if (typeof b[k] === 'string') d[k] = (b[k] as string).trim();
      }
      if (b.profile && JSON.stringify(b.profile) !== JSON.stringify(d.profile)) {
        d.profile = clone(b.profile as ConfigProfile);
        d.profile_applied_at = null;
        this.emit({ type: 'device_updated', data: d });
        this.createCommand(d, 'apply_profile', {}, op.username);
      } else {
        this.emit({ type: 'device_updated', data: d });
      }
      return ok(clone(d));
    }
    if (is('DELETE', /^\/api\/devices\/(\d+)$/)) {
      this.requireOperator();
      const d = this.device(id());
      if (this.hasHistory(d)) fail(409, 'device_has_history', 'Devices with positions cannot be deleted');
      this.db.devices = this.db.devices.filter((x) => x.id !== d.id);
      this.emit({ type: 'device_deleted', data: { device_id: d.id } });
      return noContent();
    }
    if (is('GET', /^\/api\/devices\/(\d+)\/setup-sms$/)) {
      this.requireOperator();
      const d = this.device(id());
      const s = this.db.settings;
      return ok({ phone: d.sim_phone, messages: [`APN,${s.apn}#`, `SERVER,1,${s.server_domain},${s.server_port},0#`] });
    }
    if (is('GET', /^\/api\/devices\/(\d+)\/positions$/)) {
      const d = this.device(id());
      const r = this.range(q);
      return ok(this.positionsFor(d, r.from, r.to));
    }
    if (is('GET', /^\/api\/devices\/(\d+)\/trips$/)) {
      const d = this.device(id());
      const r = this.range(q);
      return ok(deriveTripsStops(this.positionsFor(d, r.from, r.to)).trips);
    }
    if (is('GET', /^\/api\/devices\/(\d+)\/stops$/)) {
      const d = this.device(id());
      const r = this.range(q);
      return ok(deriveTripsStops(this.positionsFor(d, r.from, r.to)).stops);
    }

    // commands
    if (is('POST', /^\/api\/devices\/(\d+)\/commands$/)) {
      const op = this.requireOperator();
      const d = this.device(id());
      const b = asObject(req.body);
      const type = b.type as CommandType;
      if (!COMMAND_TYPES.includes(type)) invalid('type', 'Unknown command type');
      const p = (b.params ?? {}) as Record<string, unknown>;
      validateCommandParams(type, p);
      if (type === 'engine_cut') {
        const pos = d.last_position;
        const limit = this.db.settings.engine_cut_max_speed_kmh;
        if (pos && now() - Date.parse(pos.device_time) < STALE_POSITION_MS && pos.speed_kmh > limit) {
          fail(409, 'speed_too_high', `Speed ${pos.speed_kmh} km/h is above ${limit} km/h`, {
            speed_kmh: pos.speed_kmh,
            limit_kmh: limit,
          });
        }
      }
      return ok(clone(this.createCommand(d, type, p, op.username)), 202);
    }
    if (is('GET', /^\/api\/devices\/(\d+)\/commands$/)) {
      const d = this.device(id());
      return ok(
        clone(
          this.db.commands
            .filter((c) => c.device_id === d.id)
            .sort((a, b) => b.id - a.id)
            .slice(0, 100),
        ),
      );
    }
    if (is('GET', /^\/api\/commands\/(\d+)$/)) {
      const c = this.db.commands.find((x) => x.id === id());
      if (!c) fail(404, 'not_found', 'Command not found');
      return ok(clone(c));
    }

    // events
    if (is('GET', /^\/api\/events$/)) {
      const r = this.range(q);
      const deviceId = q.get('device_id') ? Number(q.get('device_id')) : null;
      const type = q.get('type');
      if (type && !(EVENT_TYPES as readonly string[]).includes(type)) fail(400, 'invalid_request', 'Unknown event type');
      const unack = q.get('unacknowledged') === 'true';
      const list = this.db.events
        .filter((e) => {
          const t = Date.parse(e.time);
          return (
            t >= r.from &&
            t < r.to &&
            (deviceId === null || e.device_id === deviceId) &&
            (!type || e.type === type) &&
            (!unack || !e.acknowledged_at)
          );
        })
        .sort((a, b) => Date.parse(b.time) - Date.parse(a.time) || b.id - a.id)
        .slice(0, 500);
      return ok(clone(list));
    }
    if (is('POST', /^\/api\/events\/(\d+)\/ack$/)) {
      const op = this.requireOperator();
      const e = this.db.events.find((x) => x.id === id());
      if (!e) fail(404, 'not_found', 'Event not found');
      if (!e.acknowledged_at) {
        e.acknowledged_at = iso();
        e.acknowledged_by = op.username;
        this.emit({ type: 'event', data: e });
      }
      return ok(clone(e));
    }

    // geofences
    if (is('GET', /^\/api\/geofences$/)) return ok(clone(this.db.geofences));
    if (is('POST', /^\/api\/geofences$/)) {
      this.requireOperator();
      const b = asObject(req.body) as Partial<Omit<Geofence, 'id'>>;
      const g = this.normalizeGeofence({ device_ids: [], color: '#3b82f6', ...b } as Omit<Geofence, 'id'>);
      this.validateGeofence(g);
      const created: Geofence = { ...g, id: ++this.seq.geofence };
      this.db.geofences.push(created);
      return ok(clone(created), 201);
    }
    if (is('PATCH', /^\/api\/geofences\/(\d+)$/)) {
      this.requireOperator();
      const idx = this.db.geofences.findIndex((x) => x.id === id());
      if (idx < 0) fail(404, 'not_found', 'Geofence not found');
      const merged = this.normalizeGeofence({ ...this.db.geofences[idx]!, ...(asObject(req.body) as Partial<Geofence>) });
      this.validateGeofence(merged);
      const updated: Geofence = { ...merged, id: id() };
      this.db.geofences[idx] = updated;
      return ok(clone(updated));
    }
    if (is('DELETE', /^\/api\/geofences\/(\d+)$/)) {
      this.requireOperator();
      if (!this.db.geofences.some((x) => x.id === id())) fail(404, 'not_found', 'Geofence not found');
      this.db.geofences = this.db.geofences.filter((x) => x.id !== id());
      return noContent();
    }

    // reports
    if (is('GET', /^\/api\/reports\/([a-z_]+)$/)) {
      const kind = params[0] as ReportKind;
      if (!REPORT_KINDS.includes(kind)) fail(404, 'not_found', 'Unknown report');
      const r = this.range(q);
      const deviceId = q.get('device_id') ? Number(q.get('device_id')) : null;
      const format = q.get('format') ?? 'json';
      const rows = this.report(kind, r.from, r.to, deviceId);
      if (format === 'json') return ok(rows);
      if (format === 'csv') {
        return {
          status: 200,
          text: toCsv(rows),
          headers: {
            'Content-Type': 'text/csv; charset=utf-8',
            'Content-Disposition': `attachment; filename="${kind}_${dateOf(r.from)}_${dateOf(r.to)}.csv"`,
          },
        };
      }
      if (format === 'xlsx') fail(501, 'xlsx_mock', 'XLSX is generated by the server; not available in mock mode');
      fail(400, 'invalid_request', 'format must be json, csv or xlsx');
    }

    // settings
    if (is('GET', /^\/api\/settings$/)) {
      const s: Settings = { ...this.db.settings };
      if (user.role !== 'operator') delete s.command_password;
      return ok(s);
    }
    if (is('PATCH', /^\/api\/settings$/)) {
      this.requireOperator();
      const b = asObject(req.body) as Partial<Settings>;
      const next = { ...this.db.settings, ...b };
      if (typeof next.engine_cut_max_speed_kmh !== 'number' || next.engine_cut_max_speed_kmh < 0 || next.engine_cut_max_speed_kmh > 120) {
        invalid('engine_cut_max_speed_kmh', 'engine_cut_max_speed_kmh must be 0-120');
      }
      if (typeof next.command_password !== 'string' || !COMMAND_PASSWORD_RE.test(next.command_password)) {
        invalid('command_password', 'command_password must be 1-16 letters or digits');
      }
      if (!Number.isInteger(next.server_port) || next.server_port < 1 || next.server_port > 65535) {
        invalid('server_port', 'server_port must be 1-65535');
      }
      if (typeof next.server_domain !== 'string' || !next.server_domain.trim()) invalid('server_domain', 'server_domain is required');
      if (typeof next.apn !== 'string') invalid('apn', 'apn must be a string');
      this.db.settings = next as Required<Settings>;
      return ok({ ...this.db.settings });
    }

    // users
    if (is('GET', /^\/api\/users$/)) {
      this.requireOperator();
      return ok(this.db.users.map((u) => this.publicUser(u)));
    }
    if (is('POST', /^\/api\/users$/)) {
      this.requireOperator();
      const b = asObject(req.body);
      const username = String(b.username ?? '').trim();
      if (!/^[A-Za-z0-9_.-]{3,32}$/.test(username)) invalid('username', 'Username: 3-32 letters, digits, . _ -');
      if (typeof b.password !== 'string' || b.password.length < 8) invalid('password', 'Password: at least 8 characters');
      if (b.role !== 'viewer' && b.role !== 'operator') invalid('role', 'Role must be viewer or operator');
      if (this.db.users.some((u) => u.username === username)) fail(409, 'username_taken', 'Username already exists');
      const u: StoredUser = { id: ++this.seq.user, username, role: b.role as Role, created_at: iso(), password: b.password };
      this.db.users.push(u);
      return ok(this.publicUser(u), 201);
    }
    if (is('PATCH', /^\/api\/users\/(\d+)$/)) {
      this.requireOperator();
      const u = this.db.users.find((x) => x.id === id());
      if (!u) fail(404, 'not_found', 'User not found');
      const b = asObject(req.body);
      if (b.password !== undefined) {
        if (typeof b.password !== 'string' || b.password.length < 8) invalid('password', 'Password: at least 8 characters');
      }
      if (b.role !== undefined) {
        if (b.role !== 'viewer' && b.role !== 'operator') invalid('role', 'Role must be viewer or operator');
        if (u.role === 'operator' && b.role !== 'operator' && this.operatorCount() <= 1) {
          fail(409, 'last_operator', 'At least one operator must remain');
        }
      }
      if (b.password !== undefined) u.password = b.password as string;
      if (b.role !== undefined) u.role = b.role as Role;
      return ok(this.publicUser(u));
    }
    if (is('DELETE', /^\/api\/users\/(\d+)$/)) {
      this.requireOperator();
      if (id() === user.id) fail(409, 'cannot_delete_self', 'You cannot delete yourself');
      const target = this.db.users.find((x) => x.id === id());
      if (!target) fail(404, 'not_found', 'User not found');
      if (target.role === 'operator' && this.operatorCount() <= 1) fail(409, 'last_operator', 'At least one operator must remain');
      this.db.users = this.db.users.filter((x) => x.id !== id());
      return noContent();
    }

    // push (browser push needs a real server)
    if (is('GET', /^\/api\/push\/vapid-public-key$/) || is('POST', /^\/api\/push\/subscribe$/) || is('DELETE', /^\/api\/push\/subscribe$/)) {
      fail(503, 'push_unavailable', 'Push is not available in mock mode');
    }

    fail(404, 'not_found', `No route for ${m} ${path}`);
  }
}
