// Times arrive as ISO UTC and are shown in America/La_Paz (UTC−4, no DST) as dd/MM/yyyy HH:mm:ss.
import { es } from '../i18n/es';

export const TIME_ZONE = 'America/La_Paz';
/** Bolivia has used a fixed UTC−4 offset since 1932; used for datetime-local conversion. */
const LA_PAZ_OFFSET_MS = -4 * 3600_000;
export const MAX_RANGE_MS = 31 * 24 * 3600_000;

const fmt = new Intl.DateTimeFormat('en-GB', {
  timeZone: TIME_ZONE,
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hourCycle: 'h23',
});

function parse(iso: string | null | undefined): number | null {
  if (!iso) return null;
  const t = Date.parse(iso);
  return Number.isNaN(t) ? null : t;
}

export function formatLaPaz(iso: string | null | undefined): string {
  const t = parse(iso);
  if (t === null) return es.app.none;
  const parts: Record<string, string> = {};
  for (const p of fmt.formatToParts(new Date(t))) parts[p.type] = p.value;
  return `${parts.day}/${parts.month}/${parts.year} ${parts.hour}:${parts.minute}:${parts.second}`;
}

const pad = (n: number) => String(n).padStart(2, '0');

/** ISO UTC → value for <input type="datetime-local"> in La Paz time (minute precision). */
export function toLaPazInput(iso: string): string {
  const t = parse(iso);
  if (t === null) return '';
  const d = new Date(t + LA_PAZ_OFFSET_MS);
  return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}T${pad(d.getUTCHours())}:${pad(d.getUTCMinutes())}`;
}

/** datetime-local value in La Paz time → ISO UTC without milliseconds. */
export function fromLaPazInput(value: string): string | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2}))?$/.exec(value);
  if (!m) return null;
  const [, y, mo, d, h, mi, s] = m;
  const utc = Date.UTC(Number(y), Number(mo) - 1, Number(d), Number(h), Number(mi), Number(s ?? 0)) - LA_PAZ_OFFSET_MS;
  return toIsoSeconds(utc);
}

export function toIsoSeconds(ms: number): string {
  return new Date(Math.floor(ms / 1000) * 1000).toISOString().replace('.000Z', 'Z');
}

export type RangeError = 'range_invalid' | 'range_order' | 'range_too_long';

export function validateRange(from: string | null | undefined, to: string | null | undefined): RangeError | null {
  const a = parse(from);
  const b = parse(to);
  if (a === null || b === null) return 'range_invalid';
  if (a >= b) return 'range_order';
  if (b - a > MAX_RANGE_MS) return 'range_too_long';
  return null;
}

export function rangeErrorMessage(e: RangeError): string {
  return { range_invalid: es.time.rangeInvalid, range_order: es.time.rangeOrder, range_too_long: es.time.rangeTooLong }[e];
}

export function formatDuration(totalSeconds: number): string {
  const s = Math.max(0, Math.round(totalSeconds));
  if (s < 60) return es.time.seconds(s);
  const minutes = Math.floor(s / 60);
  if (minutes < 60) return es.time.minutes(minutes);
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return es.time.hoursMinutes(hours, pad(minutes % 60));
  return es.time.daysHours(Math.floor(hours / 24), hours % 24);
}

/** "hace 5 min" style relative time for last-seen badges. */
export function formatAgo(iso: string | null | undefined, now = Date.now()): string {
  const t = parse(iso);
  if (t === null) return es.app.none;
  return es.time.ago(formatDuration(Math.max(0, (now - t) / 1000)));
}

/** Start of the current La Paz day, as ISO UTC. */
export function startOfLaPazDay(now = Date.now(), daysBack = 0): string {
  const local = new Date(now + LA_PAZ_OFFSET_MS);
  const startLocal = Date.UTC(local.getUTCFullYear(), local.getUTCMonth(), local.getUTCDate() - daysBack);
  return toIsoSeconds(startLocal - LA_PAZ_OFFSET_MS);
}

export function hoursAgo(hours: number, now = Date.now()): string {
  return toIsoSeconds(now - hours * 3600_000);
}
