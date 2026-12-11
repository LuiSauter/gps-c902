// Deterministic fake history for mock mode, plus trip/stop derivation (what T6/T10 do on the server).
import type { Position, Stop, Trip } from '../api/types';
import { haversineMeters } from '../lib/geo';
import { toIsoSeconds } from '../lib/time';
import { ROUTES, addressFor, pointOnRoute, rng } from './fleet';

const DAY_MS = 86_400_000;
const LA_PAZ_OFFSET_MS = -4 * 3600_000;

function dayStartUtc(ms: number): number {
  const local = ms + LA_PAZ_OFFSET_MS;
  return Math.floor(local / DAY_MS) * DAY_MS - LA_PAZ_OFFSET_MS;
}

export function generateTrack(deviceId: number, routeIdx: number, fromMs: number, toMs: number): Position[] {
  const route = ROUTES[routeIdx % ROUTES.length]!;
  const days = Math.max(1, Math.ceil((toMs - fromMs) / DAY_MS));
  const driveStep = Math.min(300, Math.round(30 * Math.max(1, days / 3)));
  const out: Position[] = [];
  for (let day = dayStartUtc(fromMs); day < toMs; day += DAY_MS) {
    const dayIndex = Math.floor(day / DAY_MS);
    const r = rng(deviceId * 100_003 + dayIndex);
    let t = day + 7 * 3600_000 + r() * 3600_000;
    const end = day + 19 * 3600_000;
    let dist = r() * 20_000;
    let mileage = 10_000 + deviceId * 1_000 + (dayIndex % 1000) * 85;
    const gapSegment = Math.floor(r() * 6);
    let segment = 0;
    const push = (speed: number, acc: boolean, reupload: boolean) => {
      const { p, course } = pointOnRoute(route, dist);
      const lbs = r() < 0.02;
      const lat = lbs ? p.lat + (r() - 0.5) * 0.006 : p.lat;
      const lon = lbs ? p.lon + (r() - 0.5) * 0.006 : p.lon;
      const deviceTime = toIsoSeconds(t);
      out.push({
        device_id: deviceId,
        device_time: deviceTime,
        server_time: reupload ? toIsoSeconds(t + 20 * 60_000) : toIsoSeconds(t + 1000),
        lat,
        lon,
        speed_kmh: Math.round(speed),
        course,
        satellites: lbs ? 0 : 6 + Math.floor(r() * 7),
        valid_fix: !lbs,
        source: lbs ? 'lbs' : 'gps',
        acc,
        mileage_km: Math.round(mileage * 10) / 10,
        reupload,
        address: addressFor({ lat, lon }),
      });
    };
    while (t < end) {
      // drive
      const driveEnd = t + (15 + r() * 30) * 60_000;
      let n = 0;
      let speed = 25 + r() * 20;
      while (t < driveEnd && t < end) {
        speed = Math.max(5, Math.min(75, speed + (r() - 0.5) * 18));
        const reupload = segment === gapSegment && n >= 4 && n < 12;
        push(speed, true, reupload);
        const meters = (speed / 3.6) * driveStep;
        dist += meters;
        mileage += meters / 1000;
        t += driveStep * 1000;
        n += 1;
      }
      segment += 1;
      // stop
      const idle = r() < 0.3;
      const stopEnd = t + (idle ? 5 + r() * 8 : 8 + r() * 35) * 60_000;
      while (t < stopEnd && t < end) {
        push(0, idle, false);
        t += 300_000;
      }
    }
    // parked overnight: closes the last trip of the day
    t = Math.max(t, end);
    push(0, false, false);
  }
  return out.filter((p) => {
    const ms = Date.parse(p.device_time);
    return ms >= fromMs && ms <= toMs;
  });
}

const MOVING_KMH = 3;
const MIN_STOP_S = 180;

/** Splits a track into trips and stops (stops: still for at least 3 minutes). */
export function deriveTripsStops(positions: Position[]): { trips: Trip[]; stops: Stop[] } {
  const trips: Trip[] = [];
  const stops: Stop[] = [];
  if (positions.length === 0) return { trips, stops };
  const deviceId = positions[0]!.device_id;
  type Run = { moving: boolean; points: Position[] };
  const runs: Run[] = [];
  for (const p of positions) {
    const moving = p.speed_kmh >= MOVING_KMH;
    const last = runs[runs.length - 1];
    if (last && last.moving === moving) last.points.push(p);
    else runs.push({ moving, points: [p] });
  }
  const secs = (a: Position, b: Position) => (Date.parse(b.device_time) - Date.parse(a.device_time)) / 1000;
  let trip: Position[] = [];
  const flushTrip = () => {
    if (trip.length < 2) {
      trip = [];
      return;
    }
    let distM = 0;
    for (let i = 1; i < trip.length; i += 1) distM += haversineMeters(trip[i - 1]!, trip[i]!);
    const first = trip[0]!;
    const last = trip[trip.length - 1]!;
    const duration = Math.max(1, secs(first, last));
    if (distM >= 200) {
      trips.push({
        device_id: deviceId,
        start_time: first.device_time,
        end_time: last.device_time,
        start: { lat: first.lat, lon: first.lon, address: first.address },
        end: { lat: last.lat, lon: last.lon, address: last.address },
        distance_km: Math.round(distM / 100) / 10,
        duration_s: Math.round(duration),
        max_speed_kmh: Math.max(...trip.map((p) => p.speed_kmh)),
        avg_speed_kmh: Math.round(distM / 1000 / (duration / 3600)),
      });
    }
    trip = [];
  };
  runs.forEach((run, i) => {
    const next = runs[i + 1];
    const first = run.points[0]!;
    const endPoint = next ? next.points[0]! : run.points[run.points.length - 1]!;
    const duration = secs(first, endPoint);
    if (!run.moving && duration >= MIN_STOP_S) {
      trip.push(first);
      flushTrip();
      const accOn = run.points.filter((p) => p.acc).length;
      stops.push({
        device_id: deviceId,
        start_time: first.device_time,
        end_time: endPoint.device_time,
        lat: first.lat,
        lon: first.lon,
        address: first.address,
        duration_s: Math.round(duration),
        engine_on: accOn * 2 > run.points.length,
      });
      // the next trip starts where the stop ends (the next moving point), not at the
      // stop's last sample, which can be the previous evening for overnight stops
      trip = [];
    } else {
      trip.push(...run.points);
    }
  });
  flushTrip();
  return { trips, stops };
}
