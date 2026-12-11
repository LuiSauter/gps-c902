// Geofence and distance helpers (F20). Coordinates follow docs/api.md: rings are [lon, lat].
import type { LonLat } from '../api/types';
import { es } from '../i18n/es';

export interface LatLon {
  lat: number;
  lon: number;
}

const EARTH_RADIUS_M = 6_371_008.8;
const rad = (d: number) => (d * Math.PI) / 180;
const deg = (r: number) => (r * 180) / Math.PI;
const same = (a: LonLat, b: LonLat) => a[0] === b[0] && a[1] === b[1];

export const CIRCLE_RADIUS = { min: 10, max: 100_000 } as const;

/** Returns the ring with the first vertex repeated at the end (GeoJSON linear ring). */
export function closeRing(points: LonLat[]): LonLat[] {
  if (points.length === 0) return [];
  const first = points[0]!;
  const last = points[points.length - 1]!;
  return same(first, last) && points.length > 1 ? [...points] : [...points, first];
}

/** Drops the closing vertex, for editing. */
export function openRing(points: LonLat[]): LonLat[] {
  if (points.length > 1 && same(points[0]!, points[points.length - 1]!)) return points.slice(0, -1);
  return [...points];
}

export function validatePolygon(points: LonLat[]): string | null {
  const distinct = new Set(points.map((p) => `${p[0]},${p[1]}`));
  return distinct.size >= 3 ? null : es.geofences.errors.polygonPoints;
}

export function validateCircle(center: LatLon | null, radiusM: number): string | null {
  if (!center || !(Math.abs(center.lat) <= 90) || !(Math.abs(center.lon) <= 180)) return es.geofences.errors.circleCenter;
  if (!Number.isFinite(radiusM) || radiusM < CIRCLE_RADIUS.min || radiusM > CIRCLE_RADIUS.max) {
    return es.geofences.errors.circleRadius;
  }
  return null;
}

export function haversineMeters(a: LatLon, b: LatLon): number {
  const dLat = rad(b.lat - a.lat);
  const dLon = rad(b.lon - a.lon);
  const h = Math.sin(dLat / 2) ** 2 + Math.cos(rad(a.lat)) * Math.cos(rad(b.lat)) * Math.sin(dLon / 2) ** 2;
  return 2 * EARTH_RADIUS_M * Math.asin(Math.min(1, Math.sqrt(h)));
}

/** Point at a distance and bearing from an origin (spherical earth). */
export function destination(origin: LatLon, distanceM: number, bearingDeg: number): LatLon {
  const d = distanceM / EARTH_RADIUS_M;
  const b = rad(bearingDeg);
  const lat1 = rad(origin.lat);
  const lon1 = rad(origin.lon);
  const lat2 = Math.asin(Math.sin(lat1) * Math.cos(d) + Math.cos(lat1) * Math.sin(d) * Math.cos(b));
  const lon2 = lon1 + Math.atan2(Math.sin(b) * Math.sin(d) * Math.cos(lat1), Math.cos(d) - Math.sin(lat1) * Math.sin(lat2));
  return { lat: deg(lat2), lon: deg(lon2) };
}

/** Closed ring approximating a circle, for drawing circle geofences. */
export function circleToPolygon(center: LatLon, radiusM: number, steps = 64): LonLat[] {
  const ring: LonLat[] = [];
  for (let i = 0; i < steps; i += 1) {
    const p = destination(center, radiusM, (360 * i) / steps);
    ring.push([p.lon, p.lat]);
  }
  return closeRing(ring);
}

export function bearing(a: LatLon, b: LatLon): number {
  const y = Math.sin(rad(b.lon - a.lon)) * Math.cos(rad(b.lat));
  const x = Math.cos(rad(a.lat)) * Math.sin(rad(b.lat)) - Math.sin(rad(a.lat)) * Math.cos(rad(b.lat)) * Math.cos(rad(b.lon - a.lon));
  return (deg(Math.atan2(y, x)) + 360) % 360;
}

/** Ray casting point-in-polygon on [lon, lat] rings. */
export function pointInPolygon(p: LatLon, ring: LonLat[]): boolean {
  let inside = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i, i += 1) {
    const [xi, yi] = ring[i]!;
    const [xj, yj] = ring[j]!;
    if (yi > p.lat !== yj > p.lat && p.lon < ((xj - xi) * (p.lat - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}
