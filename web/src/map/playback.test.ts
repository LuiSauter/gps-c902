import { describe, expect, it } from 'vitest';
import type { Position } from '../api/types';
import { bearing, destination, haversineMeters, type LatLon } from '../lib/geo';
import { makePosition } from '../test/fixtures';
import {
  PLAYBACK,
  addPosition,
  createTrack,
  delayMs,
  drawn,
  drawnTime,
  jumpToNow,
  lagSeconds,
  latencyMs,
  needsFrames,
  positionAt,
  targetDelayMs,
  type Drawn,
  type Track,
} from './playback';

// Santa Cruz de la Sierra.
const A = { lat: -17.7833, lon: -63.1821 };
const T0 = Date.parse('2026-12-24T15:00:00Z');
const S = 1000;
const iso = (ms: number) => new Date(ms).toISOString();
const KMH_50 = 50 / 3.6;

function pos(p: LatLon, secs: number, over: Partial<Position> = {}): Position {
  return makePosition({
    device_id: 7,
    lat: p.lat,
    lon: p.lon,
    device_time: iso(T0 + secs * S),
    server_time: iso(T0 + secs * S + S),
    speed_kmh: 50,
    course: 0,
    ...over,
  });
}

/** A straight drive north at 50 km/h with a report every `gapSecs`, from `fromSecs` to `toSecs`. */
function drive(gapSecs: number, fromSecs: number, toSecs: number, start: LatLon = A): { p: Position; secs: number }[] {
  const out: { p: Position; secs: number }[] = [];
  for (let s = fromSecs; s <= toSecs; s += gapSecs) out.push({ secs: s, p: pos(destination(start, KMH_50 * (s - fromSecs), 0), s) });
  return out;
}

interface Arrival {
  p: Position;
  at: number;
}

/** Live arrivals of `points`, each `latency(i)` ms after its device time. */
const arrivals = (points: { p: Position; secs: number }[], latency: (i: number) => number): Arrival[] =>
  points.map(({ p, secs }, i) => ({ p, at: T0 + secs * S + latency(i) }));

/** Steps the clock in `step` ms frames, delivering arrivals first, like the page does. */
function run(track: Track, list: Arrival[], fromMs: number, toMs: number, frame?: (now: number, d: Drawn) => void, step = 100) {
  const queue = [...list].sort((a, b) => a.at - b.at);
  let i = 0;
  for (let now = fromMs; now <= toMs; now += step) {
    while (i < queue.length && queue[i]!.at <= now) {
      addPosition(track, queue[i]!.p, queue[i]!.at, true);
      i += 1;
    }
    const d = drawn(track, now);
    if (d && frame) frame(now, d);
  }
}

const latLon = (p: { lat: number; lon: number }): LatLon => ({ lat: p.lat, lon: p.lon });
const JITTER = [5_000, 4_000, 6_000, 5_000, 6_500];

describe('playback buffer (L5.1)', () => {
  it('keeps every real point in device-time order, including a burst between frames', () => {
    const t = createTrack();
    const P = [A, destination(A, 10, 0), destination(A, 20, 30), destination(A, 30, 60)];
    expect(addPosition(t, pos(P[0]!, 0), T0 + S, true)).toBe(true);
    // Three heading-change points arrive between two frames, one of them out of order.
    const now = T0 + 4 * S;
    expect(addPosition(t, pos(P[2]!, 2, { course: 30 }), now, true)).toBe(true);
    expect(addPosition(t, pos(P[1]!, 1), now, true)).toBe(true);
    expect(addPosition(t, pos(P[3]!, 3, { course: 60 }), now, true)).toBe(true);
    expect(t.points.map((p) => p.t)).toEqual([T0, T0 + S, T0 + 2 * S, T0 + 3 * S]);
    P.forEach((p, i) => expect(latLon(positionAt(t.points, T0 + i * S))).toEqual(latLon(p)));
  });

  it('ignores a repeated point and a point older than the drawn time', () => {
    const t = createTrack();
    run(t, arrivals(drive(5, 0, 60), () => 1_000), T0, T0 + 61 * S);
    const before = t.points.length;
    const at = drawnTime(t)!;
    expect(addPosition(t, pos(A, 60), T0 + 61 * S, false)).toBe(false);
    expect(addPosition(t, pos(A, (at - T0) / S - 1), T0 + 61 * S, false)).toBe(false);
    expect(t.points.length).toBe(before);
    expect(drawnTime(t)).toBe(at);
  });

  it('trims the buffer to the last 10 minutes', () => {
    const t = createTrack();
    run(t, arrivals(drive(5, 0, 900), () => 1_000), T0, T0 + 901 * S, undefined, 1_000);
    const newest = t.points[t.points.length - 1]!.t;
    expect(newest).toBe(T0 + 900 * S);
    expect(t.points[0]!.t).toBeGreaterThanOrEqual(newest - PLAYBACK.keepMs - 5 * S);
    expect(t.points.length).toBeLessThanOrEqual(PLAYBACK.keepMs / (5 * S) + 2);
  });

  it('never draws or measures a re-uploaded point', () => {
    const t = createTrack();
    run(t, arrivals(drive(5, 0, 30), () => 2_000), T0, T0 + 40 * S);
    const points = t.points.length;
    const latency = latencyMs(t);
    const at = drawn(t, T0 + 40 * S)!;
    const far = destination(A, 500, 90);
    expect(addPosition(t, pos(far, 35, { reupload: true }), T0 + 40 * S, true)).toBe(false);
    expect(addPosition(t, pos(far, 20, { reupload: true }), T0 + 40 * S, true)).toBe(false);
    expect(t.points.length).toBe(points);
    expect(latencyMs(t)).toBe(latency);
    expect(latLon(drawn(t, T0 + 40 * S)!)).toEqual(latLon(at));
  });
});

describe('latency and delay estimate (L5.2)', () => {
  it('latency is the median arrival delay: stable under jitter and a single late outlier', () => {
    const t = createTrack();
    const pts = drive(5, 0, 100);
    run(t, arrivals(pts, (i) => JITTER[i % JITTER.length]!), T0, T0 + 107 * S);
    expect(latencyMs(t)).toBe(5_000);
    addPosition(t, pos(A, 101), T0 + 116 * S, true);
    expect(latencyMs(t)).toBe(5_000);
  });

  it('latency is never negative and at most 60 s', () => {
    const early = createTrack();
    for (let s = 0; s <= 20; s += 5) addPosition(early, pos(A, s), T0 + s * S - 3_000, true);
    expect(latencyMs(early)).toBe(0);
    const late = createTrack();
    for (let s = 0; s <= 20; s += 5) addPosition(late, pos(A, s), T0 + s * S + 120_000, true);
    expect(latencyMs(late)).toBe(PLAYBACK.maxLatencyMs);
  });

  it('before any live message, latency comes from server_time - device_time of the snapshot', () => {
    const t = createTrack();
    addPosition(t, pos(A, 0, { server_time: iso(T0 + 4 * S) }), T0 + 30 * S, false);
    expect(latencyMs(t)).toBe(4_000);
    addPosition(t, pos(A, 5), T0 + 7 * S, true);
    expect(latencyMs(t)).toBe(2_000);
  });

  it('delay is the high percentile of recent real gaps plus the margin, not lowered by heading-change points', () => {
    const t = createTrack(5);
    // Interval reports every 10 s with a heading-change point 2 s after some of them.
    const secs = [0, 2, 10, 20, 22, 30, 40, 42, 50, 60, 70, 72, 80, 90, 100];
    secs.forEach((s) => addPosition(t, pos(destination(A, s * KMH_50, 0), s), T0 + s * S + 1_000, true));
    expect(targetDelayMs(t)).toBe(10_000 + PLAYBACK.marginMs);
  });

  it('delay is clamped to 3-30 s and ignores coverage gaps over 60 s', () => {
    const fast = createTrack();
    for (let s = 0; s <= 10; s += 1) addPosition(fast, pos(A, s), T0 + s * S, true);
    expect(targetDelayMs(fast)).toBe(3_000 + PLAYBACK.marginMs);
    const slow = createTrack();
    for (let s = 0; s <= 200; s += 50) addPosition(slow, pos(A, s), T0 + s * S, true);
    expect(targetDelayMs(slow)).toBe(30_000 + PLAYBACK.marginMs);
    const parked = createTrack(7);
    for (let s = 0; s <= 1_500; s += 300) addPosition(parked, pos(A, s, { speed_kmh: 0 }), T0 + s * S, true);
    expect(targetDelayMs(parked)).toBe(7_000 + PLAYBACK.marginMs);
  });

  it('before enough gaps, delay uses the profile interval, else 10 s', () => {
    const withProfile = createTrack(5);
    addPosition(withProfile, pos(A, 0), T0, true);
    addPosition(withProfile, pos(A, 9), T0 + 9 * S, true);
    expect(targetDelayMs(withProfile)).toBe(5_000 + PLAYBACK.marginMs);
    const without = createTrack();
    addPosition(without, pos(A, 0), T0, true);
    expect(targetDelayMs(without)).toBe(PLAYBACK.defaultIntervalMs + PLAYBACK.marginMs);
    expect(delayMs(without)).toBe(PLAYBACK.defaultIntervalMs + PLAYBACK.marginMs);
  });

  it('delay changes smoothly and the drawn time never moves backward when the estimates change', () => {
    const t = createTrack();
    const slow = drive(10, 0, 200);
    const fastStart = destination(A, KMH_50 * 200, 0);
    const fast = drive(3, 203, 320, fastStart);
    let lastDelay = Number.NaN;
    let lastTime = -Infinity;
    let maxStep = 0;
    run(t, arrivals([...slow, ...fast], (i) => JITTER[i % JITTER.length]!), T0, T0 + 330 * S, () => {
      if (!Number.isNaN(lastDelay)) maxStep = Math.max(maxStep, Math.abs(delayMs(t) - lastDelay));
      lastDelay = delayMs(t);
      expect(drawnTime(t)!).toBeGreaterThanOrEqual(lastTime);
      lastTime = drawnTime(t)!;
    });
    expect(maxStep).toBeLessThanOrEqual(PLAYBACK.adjustRate * 100 + 1e-9);
    expect(delayMs(t)).toBe(3_000 + PLAYBACK.marginMs);
  });
});

describe('interpolation by device time (L5.3)', () => {
  it('is linear between the two real points around the drawn time, heading from those points', () => {
    const B = destination(A, 100, 90);
    const pts = [
      { t: T0, ...A, course: 10, speed: 36 },
      { t: T0 + 10 * S, ...B, course: 95, speed: 36 },
    ];
    const q = positionAt(pts, T0 + 2.5 * S);
    expect(haversineMeters(A, q)).toBeCloseTo(25, 3);
    expect(q.heading).toBeCloseTo(bearing(A, B), 9);
    expect(latLon(positionAt(pts, T0))).toEqual(A);
    expect(latLon(positionAt(pts, T0 + 10 * S))).toEqual(latLon(B));
    expect(positionAt(pts, T0 + 10 * S).heading).toBe(95);
  });

  it('keeps the reported course on a segment too short for a bearing', () => {
    const pts = [
      { t: T0, ...A, course: 210, speed: 0 },
      { t: T0 + 5 * S, ...destination(A, 1, 0), course: 220, speed: 0 },
    ];
    expect(positionAt(pts, T0 + 2 * S).heading).toBe(210);
  });

  it('moves the marker at the reported speed: distance over time matches 50 km/h', () => {
    const t = createTrack(5);
    const samples = new Map<number, Drawn>();
    let waited = false;
    run(t, arrivals(drive(5, 0, 300), (i) => JITTER[i % JITTER.length]!), T0, T0 + 200 * S, (now, d) => {
      if (now >= T0 + 150 * S) waited ||= d.waiting;
      samples.set(now, d);
    });
    const from = samples.get(T0 + 150 * S)!;
    const to = samples.get(T0 + 180 * S)!;
    expect(haversineMeters(from, to) / 30).toBeCloseTo(KMH_50, 1);
    expect(Math.abs(haversineMeters(from, to) / 30 / KMH_50 - 1)).toBeLessThan(0.005);
    expect(waited).toBe(false);
    expect(lagSeconds(t)).toBe(12);
  });
});

describe('never extrapolates; holds and resumes (L5.4)', () => {
  function heldTrack() {
    const t = createTrack(5);
    const pts = drive(5, 0, 100);
    const frames: { now: number; d: Drawn }[] = [];
    run(t, arrivals(pts, () => 5_000), T0, T0 + 140 * S, (now, d) => frames.push({ now, d }));
    return { t, last: pts[pts.length - 1]!.p, frames };
  }

  it('holds exactly on the newest real point and shows the waiting state once the drawn time passes it', () => {
    const { t, last, frames } = heldTrack();
    for (const { now, d } of frames.filter((f) => f.now >= T0 + 113 * S)) {
      expect(latLon(d)).toEqual(latLon(last));
      expect(d.waiting).toBe(true);
      expect(d.newest.t).toBe(Date.parse(last.device_time));
      expect(now - latencyMs(t) - delayMs(t)).toBeGreaterThan(Date.parse(last.device_time));
    }
    expect(frames.find((f) => f.now === T0 + 110 * S)!.d.waiting).toBe(false);
    expect(needsFrames(t)).toBe(false);
  });

  it('a stopped vehicle holding on its point is not waiting for signal', () => {
    const t = createTrack(5);
    run(t, arrivals([{ p: pos(A, 0, { speed_kmh: 0 }), secs: 0 }], () => 1_000), T0, T0 + 60 * S);
    expect(drawn(t, T0 + 60 * S)!.waiting).toBe(false);
  });

  it('resumes from the held point toward the newer point without moving backward or jumping', () => {
    const { t, last } = heldTrack();
    const held = latLon(last);
    const C = destination(held, KMH_50 * 20, 0);
    const prog: number[] = [];
    let first: Drawn | null = null;
    run(t, [{ p: pos(C, 120), at: T0 + 141 * S }], T0 + 141 * S, T0 + 200 * S, (_now, d) => {
      first ??= d;
      if (haversineMeters(d, C) > 1e-6) expect(d.waiting).toBe(false);
      prog.push(haversineMeters(held, d));
    });
    expect(haversineMeters(held, first!)).toBeLessThan(2);
    for (let i = 1; i < prog.length; i += 1) expect(prog[i]!).toBeGreaterThanOrEqual(prog[i - 1]! - 1e-9);
    expect(Math.max(...prog)).toBeLessThanOrEqual(haversineMeters(held, C) + 1e-6);
    expect(latLon(drawn(t, T0 + 200 * S)!)).toEqual(latLon(C));
  });
});

describe('coverage gaps are not joined (L5.5)', () => {
  const pt = (p: LatLon, secs: number) => ({ t: T0 + secs * S, ...p, course: 0, speed: 50 });

  it('does not interpolate across more than 60 s or more than 2 km; joins at exactly 60 s and 2 km', () => {
    const late = [pt(A, 0), pt(destination(A, 100, 0), 61)];
    expect(latLon(positionAt(late, T0 + 30 * S))).toEqual(A);
    expect(latLon(positionAt(late, T0 + 61 * S))).toEqual(latLon(late[1]!));
    const far = [pt(A, 0), pt(destination(A, 2_001, 0), 10)];
    expect(latLon(positionAt(far, T0 + 9 * S))).toEqual(A);
    const edgeTime = [pt(A, 0), pt(destination(A, 100, 0), 60)];
    expect(haversineMeters(A, positionAt(edgeTime, T0 + 30 * S))).toBeCloseTo(50, 3);
    const edgeDist = [pt(A, 0), pt(destination(A, 1_999.9, 0), 10)];
    expect(haversineMeters(A, positionAt(edgeDist, T0 + 5 * S))).toBeCloseTo(999.95, 2);
  });

  it('holds on the earlier point and jumps to the later one when the drawn time reaches it', () => {
    const t = createTrack(5);
    const pts = drive(5, 0, 100);
    const before = pts[pts.length - 1]!.p;
    const after = pos(destination(latLon(before), 100, 0), 190);
    const seen: { now: number; d: Drawn }[] = [];
    run(t, [...arrivals(pts, () => 5_000), { p: after, at: T0 + 195 * S }], T0, T0 + 210 * S, (now, d) => seen.push({ now, d }));
    const at = (secs: number) => seen.find((f) => f.now === T0 + secs * S)!.d;
    expect(latLon(at(196))).toEqual(latLon(before));
    expect(latLon(at(201.9))).toEqual(latLon(before));
    expect(latLon(at(202))).toEqual(latLon(after));
  });
});

describe('new vehicle, reduced motion and hidden tab (L5.6)', () => {
  it('a new vehicle draws at its latest point at once', () => {
    const t = createTrack();
    const B = destination(A, 300, 45);
    addPosition(t, pos(B, 0), T0 + 2 * S, false);
    expect(latLon(drawn(t, T0 + 2 * S)!)).toEqual(latLon(B));
    expect(drawn(t, T0 + 2 * S)!.heading).toBe(0);
    expect(needsFrames(t)).toBe(false);
  });

  it('reduced motion shows the newest real point directly and never goes back afterwards', () => {
    const t = createTrack(5);
    addPosition(t, pos(A, 0), T0 + S, true);
    const B = destination(A, 70, 0);
    addPosition(t, pos(B, 5, { course: 15 }), T0 + 6 * S, true);
    const d = drawn(t, T0 + 6 * S, { reducedMotion: true })!;
    expect(latLon(d)).toEqual(latLon(B));
    expect(d.heading).toBe(15);
    expect(latLon(drawn(t, T0 + 6.1 * S)!)).toEqual(latLon(B));
  });

  it('after a hidden tab it goes straight to the current drawn position instead of replaying', () => {
    const t = createTrack();
    addPosition(t, pos(A, 0), T0 + S, true);
    drawn(t, T0 + S);
    const pts = drive(10, 10, 50, destination(A, 10 * KMH_50, 0));
    const now = T0 + 51 * S;
    pts.forEach(({ p }) => addPosition(t, p, now, true));
    expect(latLon(drawn(t, now)!)).toEqual(A);
    jumpToNow(t, now);
    const goal = now - latencyMs(t) - delayMs(t);
    expect(drawnTime(t)).toBe(goal);
    expect(latLon(drawn(t, now)!)).toEqual(latLon(positionAt(t.points, goal)));
    expect(needsFrames(t)).toBe(true);
  });
});

describe('legend delay (L5.7)', () => {
  it('is latency plus delay in whole seconds', () => {
    const t = createTrack(10);
    addPosition(t, pos(A, 0), T0 + 4_400, true);
    expect(lagSeconds(t)).toBe(Math.round((4_400 + 10_000 + PLAYBACK.marginMs) / 1000));
  });
});
