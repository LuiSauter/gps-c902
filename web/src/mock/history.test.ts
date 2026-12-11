import { describe, expect, it } from 'vitest';
import { deriveTripsStops, generateTrack } from './history';

describe('mock history', () => {
  const from = Date.parse('2026-12-08T04:00:00Z'); // 00:00 La Paz
  const to = Date.parse('2026-12-11T04:00:00Z');
  const track = generateTrack(1, 0, from, to);

  it('generates an ordered track inside the range with re-uploaded and LBS points', () => {
    expect(track.length).toBeGreaterThan(100);
    const times = track.map((p) => Date.parse(p.device_time));
    expect(times.every((t, i) => i === 0 || t >= times[i - 1]!)).toBe(true);
    expect(times[0]!).toBeGreaterThanOrEqual(from);
    expect(times[times.length - 1]!).toBeLessThanOrEqual(to);
    expect(track.some((p) => p.reupload)).toBe(true);
    expect(track.some((p) => p.source === 'lbs' && !p.valid_fix)).toBe(true);
  });

  it('never lets a trip span the overnight parking (regression: engine hours ~24 h/day)', () => {
    const { trips, stops } = deriveTripsStops(track);
    expect(trips.length).toBeGreaterThan(5);
    expect(stops.length).toBeGreaterThan(5);
    for (const t of trips) expect(t.duration_s).toBeLessThan(3 * 3600);
    const engineHours = trips.reduce((a, t) => a + t.duration_s, 0) / 3600;
    expect(engineHours).toBeLessThan(3 * 12);
  });
});
