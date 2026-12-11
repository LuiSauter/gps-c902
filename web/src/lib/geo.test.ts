import { describe, expect, it } from 'vitest';
import { es } from '../i18n/es';
import type { LonLat } from '../api/types';
import { circleToPolygon, closeRing, haversineMeters, openRing, validateCircle, validatePolygon } from './geo';

const a: LonLat = [-68.15, -16.5];
const b: LonLat = [-68.14, -16.5];
const c: LonLat = [-68.14, -16.51];

describe('geofence helpers', () => {
  it('closes an open ring and leaves a closed ring unchanged', () => {
    expect(closeRing([a, b, c])).toEqual([a, b, c, a]);
    expect(closeRing([a, b, c, a])).toEqual([a, b, c, a]);
    expect(closeRing([])).toEqual([]);
  });

  it('opens a closed ring for editing', () => {
    expect(openRing([a, b, c, a])).toEqual([a, b, c]);
    expect(openRing([a, b, c])).toEqual([a, b, c]);
  });

  it('requires at least 3 distinct vertices', () => {
    expect(validatePolygon([a, b, c])).toBeNull();
    expect(validatePolygon([a, b, c, a])).toBeNull();
    expect(validatePolygon([a, b])).toBe(es.geofences.errors.polygonPoints);
    expect(validatePolygon([a, b, a, a])).toBe(es.geofences.errors.polygonPoints);
  });

  it('validates circles: center set and radius 10..100000 m', () => {
    const center = { lat: -16.5, lon: -68.15 };
    expect(validateCircle(center, 500)).toBeNull();
    expect(validateCircle(center, 10)).toBeNull();
    expect(validateCircle(center, 100000)).toBeNull();
    expect(validateCircle(null, 500)).toBe(es.geofences.errors.circleCenter);
    expect(validateCircle(center, 9)).toBe(es.geofences.errors.circleRadius);
    expect(validateCircle(center, 100001)).toBe(es.geofences.errors.circleRadius);
    expect(validateCircle(center, Number.NaN)).toBe(es.geofences.errors.circleRadius);
    expect(validateCircle({ lat: -95, lon: 0 }, 500)).toBe(es.geofences.errors.circleCenter);
  });

  it('approximates circles with a closed ring at the right distance', () => {
    const center = { lat: -16.5, lon: -68.15 };
    const ring = circleToPolygon(center, 1000, 32);
    expect(ring).toHaveLength(33);
    expect(ring[0]).toEqual(ring[32]);
    for (const p of ring) {
      expect(Math.abs(haversineMeters(center, { lon: p[0], lat: p[1] }) - 1000)).toBeLessThan(2);
    }
  });
});
