// Applies /api/ws messages (docs/api.md "Live updates") to cached query data.
import type { QueryClient } from '@tanstack/react-query';
import { keys } from '../api/keys';
import type { Command, Device, EventFilter, FleetEvent, LiveMessage } from '../api/types';

const EVENTS_CAP = 500;
const COMMANDS_CAP = 100;

function deviceIdOf(msg: LiveMessage): number | null {
  switch (msg.type) {
    case 'position':
    case 'status':
    case 'device':
    case 'device_deleted':
      return msg.data.device_id;
    case 'device_updated':
      return msg.data.id;
    default:
      return null;
  }
}

/** Applies a device-level message to one device; returns the same object when nothing changes. */
export function applyToDevice(device: Device | undefined, msg: LiveMessage): Device | undefined {
  if (!device || deviceIdOf(msg) !== device.id) return device;
  switch (msg.type) {
    case 'position': {
      const p = msg.data;
      const cur = device.last_position;
      if (p.reupload) return device;
      if (cur && Date.parse(p.device_time) < Date.parse(cur.device_time)) return device;
      return { ...device, last_position: p };
    }
    case 'status':
      return { ...device, status: msg.data };
    case 'device':
      return { ...device, online: msg.data.online, last_seen_at: msg.data.last_seen_at };
    case 'device_updated':
      return msg.data;
    default:
      return device;
  }
}

export function applyToDevices(list: Device[] | undefined, msg: LiveMessage): Device[] | undefined {
  if (!list) return list;
  const id = deviceIdOf(msg);
  if (id === null) return list;
  const idx = list.findIndex((d) => d.id === id);
  if (msg.type === 'device_deleted') return idx < 0 ? list : list.filter((d) => d.id !== id);
  if (msg.type === 'device_updated' && idx < 0) return [...list, msg.data];
  if (idx < 0) return list;
  const next = applyToDevice(list[idx], msg);
  if (next === list[idx]) return list;
  const copy = list.slice();
  copy[idx] = next!;
  return copy;
}

/** Whether an event belongs to a list query; ranges are half-open [from, to) and open-ended without `to`. */
export function eventMatches(e: FleetEvent, f: EventFilter): boolean {
  if (f.device_id !== undefined && e.device_id !== f.device_id) return false;
  if (f.type !== undefined && e.type !== f.type) return false;
  if (f.unacknowledged && e.acknowledged_at) return false;
  const t = Date.parse(e.time);
  if (t < Date.parse(f.from)) return false;
  if (f.to !== undefined && t >= Date.parse(f.to)) return false;
  return true;
}

/** Upserts an event into a filtered list (newest first); removes it when it stops matching. */
export function applyToEvents(list: FleetEvent[] | undefined, e: FleetEvent, f: EventFilter): FleetEvent[] | undefined {
  if (!list) return list;
  const idx = list.findIndex((x) => x.id === e.id);
  const matches = eventMatches(e, f);
  if (idx >= 0) {
    if (!matches) return list.filter((x) => x.id !== e.id);
    const copy = list.slice();
    copy[idx] = e;
    return copy;
  }
  if (!matches) return list;
  const copy = [e, ...list].sort((a, b) => Date.parse(b.time) - Date.parse(a.time) || b.id - a.id);
  return copy.slice(0, EVENTS_CAP);
}

export function applyToCommands(list: Command[] | undefined, c: Command): Command[] | undefined {
  if (!list) return list;
  const rest = list.filter((x) => x.id !== c.id);
  return [c, ...rest].sort((a, b) => b.id - a.id).slice(0, COMMANDS_CAP);
}

/** Applies one live message to every affected query in the cache. */
export function applyLiveMessage(qc: QueryClient, msg: LiveMessage): void {
  switch (msg.type) {
    case 'position':
    case 'status':
    case 'device':
      qc.setQueryData<Device[]>(keys.devices, (old) => applyToDevices(old, msg));
      qc.setQueryData<Device>(keys.device(msg.data.device_id), (old) => applyToDevice(old, msg));
      return;
    case 'device_updated':
      qc.setQueryData<Device[]>(keys.devices, (old) => applyToDevices(old, msg));
      qc.setQueryData<Device>(keys.device(msg.data.id), msg.data);
      return;
    case 'device_deleted':
      qc.setQueryData<Device[]>(keys.devices, (old) => applyToDevices(old, msg));
      qc.removeQueries({ queryKey: keys.device(msg.data.device_id), exact: true });
      return;
    case 'resync':
      void qc.invalidateQueries();
      return;
    case 'event': {
      for (const q of qc.getQueryCache().findAll({ queryKey: keys.eventsAll })) {
        const filter = q.queryKey[1] as EventFilter | undefined;
        if (!filter) continue;
        qc.setQueryData<FleetEvent[]>(q.queryKey, (old) => applyToEvents(old, msg.data, filter));
      }
      return;
    }
    case 'command': {
      qc.setQueryData<Command[]>(keys.commands(msg.data.device_id), (old) => applyToCommands(old, msg.data));
      if (qc.getQueryData(keys.command(msg.data.id))) qc.setQueryData(keys.command(msg.data.id), msg.data);
      return;
    }
  }
}
