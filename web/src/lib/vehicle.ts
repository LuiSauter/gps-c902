import type { Device } from '../api/types';
import { es } from '../i18n/es';

export type VehicleState = 'offline' | 'cut' | 'moving' | 'idle' | 'parked';

export const MOVING_KMH = 3;
export const FRESH_POSITION_MS = 2 * 60_000;

export function vehicleState(d: Device): VehicleState {
  if (!d.online) return 'offline';
  if (d.status?.fuel_cut) return 'cut';
  const speed = d.last_position?.speed_kmh ?? 0;
  if (speed >= MOVING_KMH) return 'moving';
  const acc = d.status?.acc ?? d.last_position?.acc ?? false;
  return acc ? 'idle' : 'parked';
}

export function isPositionFresh(d: Device, now = Date.now()): boolean {
  const t = d.last_position ? Date.parse(d.last_position.device_time) : Number.NaN;
  return !Number.isNaN(t) && now - t < FRESH_POSITION_MS;
}

/** Engine-cut confirmation: the plate (case-insensitive) or the word CORTAR. */
export function isCutConfirmationValid(input: string, plate: string): boolean {
  const v = input.trim().toUpperCase();
  if (!v) return false;
  return v === 'CORTAR' || (plate.trim() !== '' && v === plate.trim().toUpperCase());
}

/** Spanish reason of a report (GT06 upload mode), or null when unknown. */
export function reportReason(mode: number | null | undefined): string | null {
  if (mode == null) return null;
  return es.vehicle.reportReasons[mode] ?? null;
}

export function deviceLabel(d: Pick<Device, 'name' | 'plate'> | undefined, fallbackId?: number): string {
  if (!d) return fallbackId !== undefined ? `#${fallbackId}` : '—';
  return d.plate ? `${d.name} (${d.plate})` : d.name;
}
