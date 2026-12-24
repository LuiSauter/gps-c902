import { describe, expect, it } from 'vitest';
import { destination, haversineMeters } from '../lib/geo';
import { makePosition } from '../test/fixtures';
import { GLIDE, drawnAt, glideDuration, isGliding, track, type GlideEnv } from './glide';

// Santa Cruz de la Sierra.
const A = { lat: -17.7833, lon: -63.1821 };
const T0 = '2026-12-24T15:00:00Z';
const at = (secs: number) => new Date(Date.parse(T0) + secs * 1000).toISOString();
const env = (over: Partial<GlideEnv> = {}): GlideEnv => ({ now: 1_000, reducedMotion: false, hidden: false, ...over });
const pos = (p: { lat: number; lon: number }, secs: number, over: Parameters<typeof makePosition>[0] = {}) =>
  makePosition({ device_id: 7, lat: p.lat, lon: p.lon, device_time: at(secs), ...over });

/** A track drawn at A (first report at T0), then a report `toward` metres north at `secs`. */
function moved(metres: number, secs: number, e: GlideEnv = env(), over: Parameters<typeof makePosition>[0] = {}) {
  const first = track(undefined, pos(A, 0), e);
  const B = destination(A, metres, 0);
  return { B, t: track(first, pos(B, secs, over), e) };
}

describe('glide: linear position (L4 rule 1)', () => {
  it('starts on the drawn point, is halfway at half the duration and ends on the new point', () => {
    const { B, t } = moved(72, 5);
    expect(t.glide).not.toBeNull();
    expect(t.glide!.duration).toBe(4_500);
    expect(drawnAt(t, 1_000)).toEqual(A);
    const mid = drawnAt(t, 1_000 + 2_250);
    expect(mid.lat).toBeCloseTo((A.lat + B.lat) / 2, 12);
    expect(mid.lon).toBeCloseTo((A.lon + B.lon) / 2, 12);
    expect(drawnAt(t, 1_000 + 4_500)).toEqual({ lat: B.lat, lon: B.lon });
    expect(isGliding(t, 1_000 + 2_250)).toBe(true);
    expect(isGliding(t, 1_000 + 4_500)).toBe(false);
  });

  it('a quarter of the duration covers a quarter of the way', () => {
    const { B, t } = moved(100, 10);
    const q = drawnAt(t, 1_000 + t.glide!.duration / 4);
    expect(haversineMeters(A, q)).toBeCloseTo(haversineMeters(A, B) / 4, 3);
  });
});

describe('glide: duration = 0.9 × device-time gap, clamped to 0.3-10 s (L4 rule 1)', () => {
  it('scales the gap by 0.9 inside the range', () => {
    expect(glideDuration(5_000)).toBe(4_500);
    expect(glideDuration(1_000)).toBe(900);
    expect(glideDuration(11_000)).toBeCloseTo(9_900, 9);
  });

  it('clamps short gaps to 0.3 s and long gaps to 10 s', () => {
    expect(glideDuration(100)).toBe(GLIDE.minMs);
    expect(glideDuration(333)).toBe(300);
    expect(glideDuration(12_000)).toBe(GLIDE.maxMs);
    expect(glideDuration(60_000)).toBe(10_000);
  });

  it('the track uses the gap between the previous and the new device time', () => {
    expect(moved(10, 0.2).t.glide!.duration).toBe(300);
    expect(moved(10, 1).t.glide!.duration).toBe(900);
    expect(moved(10, 30).t.glide!.duration).toBe(10_000);
  });
});

describe('glide: never extrapolates (L4 rule 1)', () => {
  it('never goes past the new point and stays exactly on it after the end', () => {
    const { B, t } = moved(1_500, 7);
    const total = haversineMeters(A, B);
    let last = 0;
    for (let ms = 0; ms <= t.glide!.duration; ms += 97) {
      const d = haversineMeters(A, drawnAt(t, 1_000 + ms));
      expect(d).toBeGreaterThanOrEqual(last);
      expect(d).toBeLessThanOrEqual(total + 1e-6);
      last = d;
    }
    for (const late of [t.glide!.duration, t.glide!.duration + 1, 60_000, 1e9]) {
      expect(drawnAt(t, 1_000 + late)).toEqual({ lat: B.lat, lon: B.lon });
    }
  });

  it('before the start it stays on the starting point', () => {
    const { t } = moved(50, 5);
    expect(drawnAt(t, 0)).toEqual(A);
  });
});

describe('glide: jumps directly (L4 rule 2)', () => {
  const expectJump = (t: ReturnType<typeof track>, to: { lat: number; lon: number }) => {
    expect(t.glide).toBeNull();
    expect(drawnAt(t, 1_000)).toEqual({ lat: to.lat, lon: to.lon });
    expect(isGliding(t, 1_000)).toBe(false);
  };

  it('for a new marker', () => {
    const t = track(undefined, pos(A, 0), env());
    expectJump(t, A);
  });

  it('for a jump longer than 2 km, and animates 2 km or less', () => {
    const far = moved(2_001, 5);
    expectJump(far.t, far.B);
    expect(moved(1_999, 5).t.glide).not.toBeNull();
  });

  it('for a device-time gap above 60 s, and animates at exactly 60 s', () => {
    const late = moved(100, 61);
    expectJump(late.t, late.B);
    expect(moved(100, 60).t.glide).not.toBeNull();
  });

  it('for a gap that is zero or negative', () => {
    const same = moved(30, 0);
    expectJump(same.t, same.B);
    const back = moved(30, -5);
    expectJump(back.t, back.B);
  });

  it('for a re-uploaded position', () => {
    const r = moved(30, 5, env(), { reupload: true });
    expectJump(r.t, r.B);
  });

  it('when the browser prefers reduced motion', () => {
    const r = moved(30, 5, env({ reducedMotion: true }));
    expectJump(r.t, r.B);
  });

  it('when the tab is hidden', () => {
    const r = moved(30, 5, env({ hidden: true }));
    expectJump(r.t, r.B);
  });
});

describe('glide: newer position mid-animation (L4 rule 2)', () => {
  it('restarts from the currently drawn point toward the newest position', () => {
    const { t } = moved(72, 5);
    const now = 1_000 + 2_250;
    const drawn = drawnAt(t, now);
    const C = destination(A, 150, 90);
    const next = track(t, pos(C, 10), env({ now }));
    expect(next.glide).not.toBeNull();
    expect(next.glide!.from).toEqual(drawn);
    expect(next.glide!.to).toEqual({ lat: C.lat, lon: C.lon });
    expect(next.glide!.start).toBe(now);
    expect(next.glide!.duration).toBe(4_500);
    expect(drawnAt(next, now)).toEqual(drawn);
    expect(drawnAt(next, now + 4_500)).toEqual({ lat: C.lat, lon: C.lon });
  });

  it('a jump case mid-animation lands directly on the newest position', () => {
    const { t } = moved(72, 5);
    const C = destination(A, 150, 90);
    const next = track(t, pos(C, 10), env({ now: 3_000, hidden: true }));
    expect(next.glide).toBeNull();
    expect(drawnAt(next, 3_000)).toEqual({ lat: C.lat, lon: C.lon });
  });

  it('the same report again (for example a status update) keeps the running animation', () => {
    const { B, t } = moved(72, 5);
    const again = track(t, pos(B, 5), env({ now: 2_000 }));
    expect(again).toBe(t);
  });
});
