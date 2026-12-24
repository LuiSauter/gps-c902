import type { Command, Device, DeviceStatus, FleetEvent, Position, User } from '../api/types';
import { defaultProfile } from '../lib/profile';

export function makePosition(over: Partial<Position> = {}): Position {
  return {
    device_id: 1,
    device_time: '2026-12-11T15:00:00Z',
    server_time: '2026-12-11T15:00:01Z',
    lat: -16.5,
    lon: -68.15,
    speed_kmh: 0,
    course: 90,
    satellites: 9,
    valid_fix: true,
    source: 'gps',
    acc: true,
    mileage_km: 1000,
    reupload: false,
    upload_mode: 0,
    address: 'Av. 16 de Julio, La Paz',
    ...over,
  };
}

export function makeStatus(over: Partial<DeviceStatus> = {}): DeviceStatus {
  return {
    device_id: 1,
    time: '2026-12-11T15:00:00Z',
    acc: true,
    fuel_cut: false,
    charging: true,
    gps_tracking: true,
    armed: false,
    battery_level: 5,
    gsm_level: 4,
    external_voltage: 12.6,
    ...over,
  };
}

export function makeDevice(over: Partial<Device> = {}): Device {
  const id = over.id ?? 1;
  return {
    id,
    imei: `86000000000000${id}`.slice(-15).padStart(15, '8'),
    name: `Camión 0${id}`,
    plate: `123${id}-ABC`,
    sim_phone: '+59170000000',
    iccid: '8959101234567890123',
    operator: 'Entel',
    notes: '',
    online: true,
    last_seen_at: '2026-12-11T15:00:00Z',
    last_position: makePosition({ device_id: id }),
    status: makeStatus({ device_id: id }),
    profile: structuredClone(defaultProfile),
    profile_applied_at: '2026-12-10T12:00:00Z',
    created_at: '2026-12-01T12:00:00Z',
    ...over,
  };
}

export function makeEvent(over: Partial<FleetEvent> = {}): FleetEvent {
  return {
    id: 1,
    device_id: 1,
    time: '2026-12-11T15:00:00Z',
    type: 'sos',
    severity: 'critical',
    lat: -16.5,
    lon: -68.15,
    details: {},
    acknowledged_at: null,
    acknowledged_by: null,
    ...over,
  };
}

export function makeCommand(over: Partial<Command> = {}): Command {
  return {
    id: 1,
    device_id: 1,
    type: 'status_query',
    params: {},
    text: 'STATUS#',
    status: 'pending',
    requested_by: 'admin',
    requested_at: '2026-12-11T15:00:00Z',
    sent_at: null,
    replied_at: null,
    reply: null,
    error: null,
    ...over,
  };
}

export const operatorUser: User = { id: 1, email: 'admin@example.com', role: 'operator', created_at: '2026-12-01T00:00:00Z' };
export const viewerUser: User = { id: 2, email: 'viewer@example.com', role: 'viewer', created_at: '2026-12-01T00:00:00Z' };
