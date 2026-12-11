// The single API client for docs/api.md. In mock mode the transport is replaced by
// the in-browser fake server (src/mock), so this module is exercised either way.
import type {
  Command,
  CommandRequest,
  Device,
  DeviceInput,
  DevicePatch,
  EventFilter,
  FleetEvent,
  Geofence,
  GeofenceInput,
  Health,
  Position,
  PushSubscriptionBody,
  ReportFormat,
  ReportKind,
  ReportRow,
  Role,
  Settings,
  SetupSms,
  Stop,
  TimeRange,
  Trip,
  User,
} from './types';

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  /** optional structured details, e.g. {speed_kmh, limit_kmh} or {field} */
  readonly details: Record<string, unknown>;

  /** `message` is the server's English text, kept for logs only; the UI translates `code`. */
  constructor(status: number, code: string, message: string, details: Record<string, unknown> = {}) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
    this.details = details;
  }
}

export type FetchLike = (input: string, init: RequestInit) => Promise<Response>;
export type QueryValue = string | number | boolean | undefined | null;
export type Query = Record<string, QueryValue>;

const defaultTransport: FetchLike = (input, init) => fetch(input, init);

/** Login URL that brings the user back afterwards; null when already on the login page. */
export function loginRedirectUrl(pathname: string, search: string): string | null {
  if (pathname === '/login') return null;
  const here = pathname + search;
  return here === '/' ? '/login' : `/login?next=${encodeURIComponent(here)}`;
}

function defaultUnauthorized(): void {
  const url = loginRedirectUrl(window.location.pathname, window.location.search);
  if (url) window.location.assign(url);
}

let transport: FetchLike = defaultTransport;
let onUnauthorized: () => void = defaultUnauthorized;

export function setTransport(f: FetchLike): void {
  transport = f;
}

export function setUnauthorizedHandler(f: () => void): void {
  onUnauthorized = f;
}

/** Restores the default transport and 401 handler (tests). */
export function resetClient(): void {
  transport = defaultTransport;
  onUnauthorized = defaultUnauthorized;
}

export function apiUrl(path: string, query?: Query): string {
  if (!query) return path;
  const params = new URLSearchParams();
  for (const [k, v] of Object.entries(query)) {
    if (v === undefined || v === null || v === '') continue;
    params.append(k, String(v));
  }
  const qs = params.toString();
  return qs ? `${path}?${qs}` : path;
}

async function toApiError(res: Response): Promise<ApiError> {
  let code = `http_${res.status}`;
  let message = res.statusText || '';
  let details: Record<string, unknown> = {};
  try {
    const body: unknown = await res.json();
    const err = (body as { error?: { code?: unknown; message?: unknown; details?: unknown } } | null)?.error;
    if (err && typeof err.code === 'string') {
      code = err.code;
      message = typeof err.message === 'string' ? err.message : '';
      if (err.details && typeof err.details === 'object' && !Array.isArray(err.details)) {
        details = err.details as Record<string, unknown>;
      }
    }
  } catch {
    // not JSON: keep the http_<status> fallback
  }
  return new ApiError(res.status, code, message, details);
}

async function send(method: string, path: string, opts: { query?: Query; body?: unknown } = {}): Promise<Response> {
  const headers = new Headers({ Accept: 'application/json' });
  const init: RequestInit = { method, credentials: 'include', headers };
  if (opts.body !== undefined) {
    headers.set('Content-Type', 'application/json');
    init.body = JSON.stringify(opts.body);
  }
  let res: Response;
  try {
    res = await transport(apiUrl(path, opts.query), init);
  } catch (e) {
    throw new ApiError(0, 'network_error', e instanceof Error ? e.message : String(e));
  }
  if (!res.ok) {
    const err = await toApiError(res);
    if (res.status === 401 && path !== '/api/auth/login') onUnauthorized();
    throw err;
  }
  return res;
}

export async function request<T>(method: string, path: string, opts: { query?: Query; body?: unknown } = {}): Promise<T> {
  const res = await send(method, path, opts);
  if (res.status === 204) return undefined as T;
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

function rangeQuery(r: TimeRange): Query {
  return { from: r.from, to: r.to };
}

const dateOf = (iso: string | undefined) => (iso ?? new Date().toISOString()).slice(0, 10);

function filenameFrom(res: Response, fallback: string): string {
  const cd = res.headers.get('Content-Disposition') ?? '';
  const m = /filename\*?=(?:UTF-8'')?"?([^";]+)"?/i.exec(cd);
  return m?.[1] ? decodeURIComponent(m[1]) : fallback;
}

export interface ReportQuery extends TimeRange {
  device_id?: number;
}

export const api = {
  // auth
  login: (username: string, password: string) => request<User>('POST', '/api/auth/login', { body: { username, password } }),
  logout: () => request<void>('POST', '/api/auth/logout'),
  me: () => request<User>('GET', '/api/auth/me'),

  // devices
  devices: () => request<Device[]>('GET', '/api/devices'),
  device: (id: number) => request<Device>('GET', `/api/devices/${id}`),
  createDevice: (body: DeviceInput) => request<Device>('POST', '/api/devices', { body }),
  updateDevice: (id: number, body: DevicePatch) => request<Device>('PATCH', `/api/devices/${id}`, { body }),
  deleteDevice: (id: number) => request<void>('DELETE', `/api/devices/${id}`),
  setupSms: (id: number) => request<SetupSms>('GET', `/api/devices/${id}/setup-sms`),
  positions: (id: number, r: TimeRange) => request<Position[]>('GET', `/api/devices/${id}/positions`, { query: rangeQuery(r) }),
  trips: (id: number, r: TimeRange) => request<Trip[]>('GET', `/api/devices/${id}/trips`, { query: rangeQuery(r) }),
  stops: (id: number, r: TimeRange) => request<Stop[]>('GET', `/api/devices/${id}/stops`, { query: rangeQuery(r) }),

  // commands
  sendCommand: (deviceId: number, cmd: CommandRequest) =>
    request<Command>('POST', `/api/devices/${deviceId}/commands`, { body: cmd }),
  commands: (deviceId: number) => request<Command[]>('GET', `/api/devices/${deviceId}/commands`),
  command: (id: number) => request<Command>('GET', `/api/commands/${id}`),

  // events
  events: (f: EventFilter) =>
    request<FleetEvent[]>('GET', '/api/events', {
      query: { from: f.from, to: f.to, device_id: f.device_id, type: f.type, unacknowledged: f.unacknowledged ? true : undefined },
    }),
  ackEvent: (id: number) => request<FleetEvent>('POST', `/api/events/${id}/ack`),

  // geofences
  geofences: () => request<Geofence[]>('GET', '/api/geofences'),
  createGeofence: (body: GeofenceInput) => request<Geofence>('POST', '/api/geofences', { body }),
  updateGeofence: (id: number, body: Partial<GeofenceInput>) => request<Geofence>('PATCH', `/api/geofences/${id}`, { body }),
  deleteGeofence: (id: number) => request<void>('DELETE', `/api/geofences/${id}`),

  // reports
  reportUrl: (kind: ReportKind, q: ReportQuery, format: ReportFormat) =>
    apiUrl(`/api/reports/${kind}`, { from: q.from, to: q.to, device_id: q.device_id, format }),
  report: (kind: ReportKind, q: ReportQuery) =>
    request<ReportRow[]>('GET', `/api/reports/${kind}`, { query: { from: q.from, to: q.to, device_id: q.device_id, format: 'json' } }),
  /** Downloads a CSV/XLSX report through the transport (cookies, error parsing, mock mode). */
  downloadReport: async (kind: ReportKind, q: ReportQuery, format: Exclude<ReportFormat, 'json'>) => {
    const res = await send('GET', `/api/reports/${kind}`, {
      query: { from: q.from, to: q.to, device_id: q.device_id, format },
    });
    const blob = await res.blob();
    return { blob, filename: filenameFrom(res, `${kind}_${dateOf(q.from)}_${dateOf(q.to)}.${format}`) };
  },

  // settings
  settings: () => request<Settings>('GET', '/api/settings'),
  updateSettings: (body: Partial<Settings>) => request<Settings>('PATCH', '/api/settings', { body }),

  // users
  users: () => request<User[]>('GET', '/api/users'),
  createUser: (body: { username: string; password: string; role: Role }) => request<User>('POST', '/api/users', { body }),
  updateUser: (id: number, body: { password?: string; role?: Role }) => request<User>('PATCH', `/api/users/${id}`, { body }),
  deleteUser: (id: number) => request<void>('DELETE', `/api/users/${id}`),

  // push
  vapidPublicKey: () => request<{ key: string }>('GET', '/api/push/vapid-public-key'),
  pushSubscribe: (body: PushSubscriptionBody) => request<void>('POST', '/api/push/subscribe', { body }),
  pushUnsubscribe: (body: { endpoint: string }) => request<void>('DELETE', '/api/push/subscribe', { body }),

  health: () => request<Health>('GET', '/api/health'),
};

export function isApiError(e: unknown): e is ApiError {
  return e instanceof ApiError;
}
