// Smooth marker movement on the live map (realistic-tracking L4). Pure: time is injected.
import type { Position } from '../api/types';
import { haversineMeters, type LatLon } from '../lib/geo';

export const GLIDE = { factor: 0.9, minMs: 300, maxMs: 10_000, maxJumpM: 2_000, maxGapMs: 60_000 } as const;

export interface Glide {
  from: LatLon;
  to: LatLon;
  start: number;
  duration: number;
}

export interface Track {
  reported: Position;
  glide: Glide | null;
}

export interface GlideEnv {
  now: number;
  reducedMotion: boolean;
  hidden: boolean;
}

/** Animation length for a device-time gap: 0.9 × gap, clamped so it ends before the next report. */
export function glideDuration(gapMs: number): number {
  return Math.min(GLIDE.maxMs, Math.max(GLIDE.minMs, gapMs * GLIDE.factor));
}

const point = (p: LatLon): LatLon => ({ lat: p.lat, lon: p.lon });
const sameReport = (a: Position, b: Position) => a.device_time === b.device_time && a.lat === b.lat && a.lon === b.lon;

/**
 * Next state of a vehicle marker after a report. A new marker, a re-upload, a gap that is not
 * positive or above 60 s, a jump over 2 km, reduced motion and a hidden tab jump directly;
 * otherwise the marker glides from where it is drawn at `env.now` to the new point.
 */
export function track(prev: Track | undefined, next: Position, env: GlideEnv): Track {
  if (!prev) return { reported: next, glide: null };
  if (sameReport(prev.reported, next)) return prev;
  const from = drawnAt(prev, env.now);
  const to = point(next);
  const gap = Date.parse(next.device_time) - Date.parse(prev.reported.device_time);
  const jump =
    next.reupload ||
    env.reducedMotion ||
    env.hidden ||
    !(gap > 0) ||
    gap > GLIDE.maxGapMs ||
    haversineMeters(from, to) > GLIDE.maxJumpM;
  if (jump) return { reported: next, glide: null };
  return { reported: next, glide: { from, to, start: env.now, duration: glideDuration(gap) } };
}

/** Where the marker is drawn at `now`: linear between the glide ends, never past the new point. */
export function drawnAt(t: Track, now: number): LatLon {
  const g = t.glide;
  if (!g) return point(t.reported);
  const f = (now - g.start) / g.duration;
  if (f >= 1) return point(g.to);
  if (f <= 0) return point(g.from);
  return { lat: g.from.lat + (g.to.lat - g.from.lat) * f, lon: g.from.lon + (g.to.lon - g.from.lon) * f };
}

export function isGliding(t: Track, now: number): boolean {
  return t.glide !== null && now < t.glide.start + t.glide.duration;
}
