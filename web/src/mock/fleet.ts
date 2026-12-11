// Seed data for mock mode: a small fleet around La Paz / El Alto, Bolivia.
import type { LatLon } from '../lib/geo';
import { bearing, haversineMeters } from '../lib/geo';

/** Deterministic PRNG (mulberry32). */
export function rng(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export interface Place extends LatLon {
  name: string;
}

export const PLACES: Place[] = [
  { name: 'Plaza Murillo, Centro, La Paz', lat: -16.4958, lon: -68.1335 },
  { name: 'Av. Camacho, Centro, La Paz', lat: -16.499, lon: -68.132 },
  { name: 'Av. 16 de Julio (El Prado), La Paz', lat: -16.501, lon: -68.131 },
  { name: 'Plaza del Estudiante, La Paz', lat: -16.5065, lon: -68.129 },
  { name: 'Av. 6 de Agosto, Sopocachi, La Paz', lat: -16.51, lon: -68.126 },
  { name: 'Av. Arce, Sopocachi, La Paz', lat: -16.514, lon: -68.123 },
  { name: 'Av. Ecuador, Sopocachi, La Paz', lat: -16.511, lon: -68.13 },
  { name: 'Ceja de El Alto, El Alto', lat: -16.5, lon: -68.164 },
  { name: 'Autopista La Paz - El Alto', lat: -16.493, lon: -68.152 },
  { name: 'Av. Montes, La Paz', lat: -16.492, lon: -68.141 },
  { name: 'Plaza San Francisco, La Paz', lat: -16.4965, lon: -68.137 },
  { name: 'Av. Hernando Siles, Obrajes, La Paz', lat: -16.524, lon: -68.112 },
  { name: 'Av. Ballivián, Calacoto, La Paz', lat: -16.541, lon: -68.079 },
  { name: 'San Miguel, Zona Sur, La Paz', lat: -16.539, lon: -68.077 },
  { name: 'Achumani, Zona Sur, La Paz', lat: -16.53, lon: -68.07 },
  { name: 'Irpavi, Zona Sur, La Paz', lat: -16.526, lon: -68.088 },
  { name: 'Estadio Hernando Siles, Miraflores, La Paz', lat: -16.499, lon: -68.122 },
  { name: 'Av. Busch, Miraflores, La Paz', lat: -16.495, lon: -68.118 },
  { name: 'Villa Fátima, La Paz', lat: -16.484, lon: -68.118 },
  { name: 'Av. Las Américas, Villa Fátima, La Paz', lat: -16.489, lon: -68.125 },
  { name: 'Depósito Nextlog, Av. Juan Pablo II, El Alto', lat: -16.505, lon: -68.175 },
];

/** Mock reverse geocoding (F48): nearest known place. */
export function addressFor(p: LatLon): string {
  let best = PLACES[0]!;
  let bestD = Infinity;
  for (const place of PLACES) {
    const d = haversineMeters(p, place);
    if (d < bestD) {
      bestD = d;
      best = place;
    }
  }
  return best.name;
}

/** Closed loops (lat, lon) the fake vehicles drive along. */
export const ROUTES: LatLon[][] = [
  // Centro / Sopocachi loop
  [PLACES[0]!, PLACES[1]!, PLACES[2]!, PLACES[3]!, PLACES[4]!, PLACES[5]!, PLACES[6]!, PLACES[3]!, PLACES[2]!],
  // El Alto <-> Centro by the autopista
  [PLACES[20]!, PLACES[7]!, PLACES[8]!, PLACES[9]!, PLACES[10]!, PLACES[9]!, PLACES[8]!, PLACES[7]!],
  // Zona Sur
  [PLACES[11]!, PLACES[15]!, PLACES[12]!, PLACES[13]!, PLACES[14]!, PLACES[15]!],
  // Miraflores / Villa Fátima
  [PLACES[16]!, PLACES[17]!, PLACES[18]!, PLACES[19]!, PLACES[0]!, PLACES[16]!],
  // Prado <-> Obrajes
  [PLACES[3]!, PLACES[5]!, PLACES[11]!, PLACES[15]!, PLACES[11]!, PLACES[5]!],
];

export interface SeedVehicle {
  name: string;
  plate: string;
  operator: string;
  route: number;
}

export const SEED_VEHICLES: SeedVehicle[] = [
  { name: 'Camión 01', plate: '2045-KTB', operator: 'Entel', route: 1 },
  { name: 'Furgoneta 02', plate: '3187-LPZ', operator: 'Tigo', route: 0 },
  { name: 'Camioneta 03', plate: '4520-GHA', operator: 'Viva', route: 2 },
  { name: 'Minibús 04', plate: '1893-PTR', operator: 'Entel', route: 3 },
  { name: 'Camión 05', plate: '5562-BXN', operator: 'Entel', route: 4 },
];

/** Position along a closed route at a distance (m) from its start; returns point and heading. */
export function pointOnRoute(route: LatLon[], distanceM: number): { p: LatLon; course: number; total: number } {
  const segs: { a: LatLon; b: LatLon; len: number }[] = [];
  let total = 0;
  for (let i = 0; i < route.length; i += 1) {
    const a = route[i]!;
    const b = route[(i + 1) % route.length]!;
    const len = haversineMeters(a, b);
    segs.push({ a, b, len });
    total += len;
  }
  let d = ((distanceM % total) + total) % total;
  for (const s of segs) {
    if (d <= s.len) {
      const f = s.len === 0 ? 0 : d / s.len;
      const p = { lat: s.a.lat + (s.b.lat - s.a.lat) * f, lon: s.a.lon + (s.b.lon - s.a.lon) * f };
      return { p, course: Math.round(bearing(s.a, s.b)), total };
    }
    d -= s.len;
  }
  const last = segs[segs.length - 1]!;
  return { p: last.b, course: 0, total };
}
