// Real-point playback for the live map (live-playback L5). Each vehicle replays only the real
// points it reported, a few seconds behind: drawn time = now - latency - delay. The marker is
// interpolated by device time between the two real points around the drawn time, so it moves
// at the reported speed; it never extrapolates past the newest point and never joins points
// across a coverage gap. Pure: wall-clock time (`now`, epoch ms) is always injected.
import type { Position } from '../api/types';
import { bearing, haversineMeters, type LatLon } from '../lib/geo';

export const PLAYBACK = {
  /** Latency estimate bounds and sample window (live arrivals). */
  maxLatencyMs: 60_000,
  latencySamples: 15,
  /** Delay: high percentile of the recent real gaps, clamped, plus a margin. */
  gapSamples: 20,
  minGapSamples: 3,
  minDelayMs: 3_000,
  maxDelayMs: 30_000,
  defaultIntervalMs: 10_000,
  marginMs: 2_000,
  /** How fast (ms per ms of wall time) the delay and the playback clock may adjust. */
  adjustRate: 0.1,
  /** Consecutive points further apart than this are a coverage gap: never joined. */
  maxJoinMs: 60_000,
  maxJoinM: 2_000,
  /** Buffer window behind the newest point. */
  keepMs: 600_000,
  /** Shorter segments keep the reported course instead of a bearing. */
  headingMinM: 3,
} as const;

export interface PlayPoint {
  /** Device time, epoch ms. */
  t: number;
  lat: number;
  lon: number;
  course: number;
  speed: number;
}

export interface Track {
  /** Real points in device-time order, unique by device time. */
  points: PlayPoint[];
  /** Live arrival time minus device time (ms), most recent last. */
  latencies: number[];
  /** server_time minus device_time of snapshot points, used until a live message arrives. */
  serverLatencies: number[];
  profileIntervalMs: number | null;
  /** Current (smoothed) delay. */
  delay: number | null;
  /** Drawn device time; never decreases. */
  at: number | null;
  /** Wall time of the last clock step. */
  clock: number | null;
}

export interface Drawn extends LatLon {
  heading: number;
  /** Holding on the newest real point of a moving vehicle after the drawn time passed it. */
  waiting: boolean;
  newest: PlayPoint;
}

export interface PlaybackEnv {
  reducedMotion?: boolean;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const last = <T>(xs: T[]): T | undefined => xs[xs.length - 1];

function median(xs: number[]): number {
  const s = [...xs].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m]! : (s[m - 1]! + s[m]!) / 2;
}

/** Nearest-rank percentile. */
function percentile(xs: number[], q: number): number {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.max(0, Math.ceil(q * s.length) - 1)]!;
}

function pushCapped(xs: number[], v: number, cap: number) {
  xs.push(v);
  if (xs.length > cap) xs.splice(0, xs.length - cap);
}

export function createTrack(profileIntervalSecs: number | null = null): Track {
  const t: Track = { points: [], latencies: [], serverLatencies: [], profileIntervalMs: null, delay: null, at: null, clock: null };
  setProfileInterval(t, profileIntervalSecs);
  return t;
}

/** The vehicle's configured engine-on report interval (`timer_acc_on_secs`), the delay fallback. */
export function setProfileInterval(track: Track, secs: number | null | undefined): void {
  track.profileIntervalMs = secs && secs > 0 ? secs * 1000 : null;
}

/** Stable latency: median of the recent live arrival delays, 0-60 s. */
export function latencyMs(track: Track): number {
  const src = track.latencies.length ? track.latencies : track.serverLatencies;
  return src.length ? clamp(median(src), 0, PLAYBACK.maxLatencyMs) : 0;
}

function joinable(a: PlayPoint, b: PlayPoint): boolean {
  return b.t - a.t <= PLAYBACK.maxJoinMs && haversineMeters(a, b) <= PLAYBACK.maxJoinM;
}

/** Delay the playback aims for: p90 of the recent real gaps (clamped 3-30 s) plus the margin. */
export function targetDelayMs(track: Track): number {
  const gaps: number[] = [];
  const pts = track.points;
  for (let i = pts.length - 1; i > 0 && gaps.length < PLAYBACK.gapSamples; i -= 1) {
    const g = pts[i]!.t - pts[i - 1]!.t;
    if (g <= PLAYBACK.maxJoinMs) gaps.push(g);
  }
  const interval =
    gaps.length >= PLAYBACK.minGapSamples ? percentile(gaps, 0.9) : (track.profileIntervalMs ?? PLAYBACK.defaultIntervalMs);
  return clamp(interval, PLAYBACK.minDelayMs, PLAYBACK.maxDelayMs) + PLAYBACK.marginMs;
}

/** Current delay; follows the target smoothly. */
export function delayMs(track: Track): number {
  return track.delay ?? targetDelayMs(track);
}

export function drawnTime(track: Track): number | null {
  return track.at;
}

/** Index of the last point at or before `t` (-1 before the first). */
function indexAt(points: PlayPoint[], t: number): number {
  let lo = 0;
  let hi = points.length - 1;
  let found = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (points[mid]!.t <= t) {
      found = mid;
      lo = mid + 1;
    } else hi = mid - 1;
  }
  return found;
}

/**
 * Position at device time `t`: linear between the real points around it, heading along that
 * segment. Before the first or after the newest point it holds on that point; across a coverage
 * gap it holds on the earlier point.
 */
export function positionAt(points: PlayPoint[], t: number): LatLon & { heading: number } {
  const i = indexAt(points, t);
  const hold = (p: PlayPoint) => ({ lat: p.lat, lon: p.lon, heading: p.course });
  if (i < 0) return hold(points[0]!);
  const a = points[i]!;
  const b = points[i + 1];
  if (!b || !joinable(a, b)) return hold(a);
  const f = (t - a.t) / (b.t - a.t);
  const heading = haversineMeters(a, b) >= PLAYBACK.headingMinM ? bearing(a, b) : a.course;
  return { lat: a.lat + (b.lat - a.lat) * f, lon: a.lon + (b.lon - a.lon) * f, heading };
}

/**
 * Moves the playback clock to `now`. The drawn time advances with wall time, nudged toward
 * now - latency - delay by at most `adjustRate`, crosses coverage gaps as soon as the drawn
 * time reaches the later point, never passes the newest point and never moves backward.
 */
export function advance(track: Track, now: number): void {
  const pts = track.points;
  const newest = last(pts);
  if (!newest || track.at === null || track.clock === null) return;
  const dt = now - track.clock;
  if (!(dt > 0)) return;
  track.clock = now;
  const step = PLAYBACK.adjustRate * dt;
  const cur = delayMs(track);
  track.delay = cur + clamp(targetDelayMs(track) - cur, -step, step);
  const goal = now - latencyMs(track) - track.delay;
  let next = track.at + dt;
  next += clamp(goal - next, -step, step);
  for (;;) {
    const i = indexAt(pts, next);
    const b = pts[i + 1];
    if (i < 0 || !b || joinable(pts[i]!, b)) break;
    const snap = Math.min(goal, b.t);
    if (snap <= next) break;
    next = snap;
  }
  track.at = Math.max(track.at, Math.min(next, newest.t));
}

function trim(track: Track) {
  const pts = track.points;
  const cutoff = last(pts)!.t - PLAYBACK.keepMs;
  const keepFrom = Math.min(indexAt(pts, track.at ?? -Infinity), pts.findIndex((p) => p.t >= cutoff));
  if (keepFrom > 0) pts.splice(0, keepFrom);
}

/**
 * Adds a real point received at wall time `now` (`live`: from a live message, so it measures
 * latency). Re-uploads, repeated points and points older than the drawn time are history and
 * never drawn. Returns whether the buffer changed.
 */
export function addPosition(track: Track, p: Position, now: number, live: boolean): boolean {
  if (p.reupload) return false;
  const t = Date.parse(p.device_time);
  if (!Number.isFinite(t)) return false;
  if (live) pushCapped(track.latencies, now - t, PLAYBACK.latencySamples);
  advance(track, now);
  if (track.at !== null && t < track.at) return false;
  const pts = track.points;
  const i = indexAt(pts, t);
  if (i >= 0 && pts[i]!.t === t) return false;
  pts.splice(i + 1, 0, { t, lat: p.lat, lon: p.lon, course: p.course, speed: p.speed_kmh });
  if (!live) {
    const s = Date.parse(p.server_time) - t;
    if (Number.isFinite(s)) pushCapped(track.serverLatencies, s, PLAYBACK.latencySamples);
  }
  if (track.at === null) {
    // A new vehicle draws at its latest point at once.
    track.at = t;
    track.clock = now;
    track.delay = targetDelayMs(track);
  }
  trim(track);
  return true;
}

/**
 * Where the vehicle is drawn at `now`. With reduced motion the newest real point is shown
 * directly (and the playback continues from there).
 */
export function drawn(track: Track, now: number, env: PlaybackEnv = {}): Drawn | null {
  const newest = last(track.points);
  if (!newest) return null;
  if (env.reducedMotion) {
    track.at = newest.t;
    track.clock = Math.max(track.clock ?? now, now);
  } else advance(track, now);
  const at = track.at ?? newest.t;
  const pos = positionAt(track.points, at);
  const waiting = at >= newest.t && newest.speed > 0 && now - latencyMs(track) - delayMs(track) > newest.t;
  return { ...pos, waiting, newest };
}

/** Whether the drawn position can still change without a new point (the frame loop must run). */
export function needsFrames(track: Track): boolean {
  const newest = last(track.points);
  return !!newest && track.at !== null && track.at < newest.t;
}

/** After a hidden tab: go straight to the current drawn time instead of replaying the way there. */
export function jumpToNow(track: Track, now: number): void {
  const newest = last(track.points);
  if (!newest || track.at === null) return;
  advance(track, now);
  track.clock = now;
  const goal = now - latencyMs(track) - delayMs(track);
  track.at = Math.max(track.at, Math.min(goal, newest.t));
}

/** How far behind real time the map is drawn, in whole seconds (latency + delay). */
export function lagSeconds(track: Track): number {
  return Math.round((latencyMs(track) + delayMs(track)) / 1000);
}
