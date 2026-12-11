import { QueryClient } from '@tanstack/react-query';
import { describe, expect, it } from 'vitest';
import type { Command, Device, FleetEvent, LiveMessage } from '../api/types';
import { keys } from '../api/keys';
import { makeCommand, makeDevice, makeEvent, makePosition, makeStatus } from '../test/fixtures';
import { applyLiveMessage, applyToCommands, applyToDevice, applyToDevices, applyToEvents } from './reducer';

const devices = () => [makeDevice({ id: 1 }), makeDevice({ id: 2 })];

describe('live reducer: devices', () => {
  it('applies a newer position to the matching device only', () => {
    const list = devices();
    const pos = makePosition({ device_id: 2, device_time: '2026-12-11T15:01:00Z', lat: -16.6, speed_kmh: 33 });
    const next = applyToDevices(list, { type: 'position', data: pos })!;
    expect(next[1]!.last_position).toEqual(pos);
    expect(next[0]).toBe(list[0]);
    expect(list[1]!.last_position!.lat).toBe(-16.5);
  });

  it('ignores re-uploaded or older positions for the live last_position', () => {
    const list = devices();
    const old = makePosition({ device_id: 1, device_time: '2026-12-11T14:00:00Z', reupload: true });
    expect(applyToDevices(list, { type: 'position', data: old })).toBe(list);
    const older = makePosition({ device_id: 1, device_time: '2026-12-11T14:59:59Z' });
    expect(applyToDevices(list, { type: 'position', data: older })).toBe(list);
  });

  it('applies status and device (online/last_seen) messages', () => {
    const list = devices();
    const status = makeStatus({ device_id: 1, fuel_cut: true, battery_level: 2 });
    const a = applyToDevices(list, { type: 'status', data: status })!;
    expect(a[0]!.status).toEqual(status);
    const b = applyToDevices(a, { type: 'device', data: { device_id: 2, online: false, last_seen_at: '2026-12-11T15:05:00Z' } })!;
    expect(b[1]).toMatchObject({ online: false, last_seen_at: '2026-12-11T15:05:00Z' });
  });

  it('returns the same list for unknown devices and unrelated messages', () => {
    const list = devices();
    expect(applyToDevices(list, { type: 'status', data: makeStatus({ device_id: 99 }) })).toBe(list);
    expect(applyToDevices(list, { type: 'event', data: makeEvent() })).toBe(list);
    expect(applyToDevices(undefined, { type: 'status', data: makeStatus() })).toBeUndefined();
  });

  it('updates a single cached device', () => {
    const d = makeDevice({ id: 1 });
    expect(applyToDevice(d, { type: 'status', data: makeStatus({ device_id: 1, acc: false }) })!.status!.acc).toBe(false);
    expect(applyToDevice(d, { type: 'status', data: makeStatus({ device_id: 2 }) })).toBe(d);
  });
});

describe('live reducer: events', () => {
  const filter = { from: '2026-12-11T00:00:00Z', to: '2026-12-11T16:00:00Z' };

  it('prepends new matching events and replaces existing ones (ack)', () => {
    const list = [makeEvent({ id: 1 })];
    const added = applyToEvents(list, makeEvent({ id: 2, time: '2026-12-11T15:30:00Z' }), filter)!;
    expect(added.map((e) => e.id)).toEqual([2, 1]);
    const acked = applyToEvents(added, makeEvent({ id: 1, acknowledged_at: '2026-12-11T15:40:00Z', acknowledged_by: 'admin' }), filter)!;
    expect(acked.map((e) => e.id)).toEqual([2, 1]);
    expect(acked[1]!.acknowledged_by).toBe('admin');
  });

  it('respects device, type, unacknowledged and range filters', () => {
    const list: FleetEvent[] = [makeEvent({ id: 1 })];
    expect(applyToEvents(list, makeEvent({ id: 5, device_id: 2 }), { ...filter, device_id: 1 })).toBe(list);
    expect(applyToEvents(list, makeEvent({ id: 5, type: 'acc_on' }), { ...filter, type: 'sos' })).toBe(list);
    expect(applyToEvents(list, makeEvent({ id: 5, time: '2026-12-10T10:00:00Z' }), filter)).toBe(list);
    expect(applyToEvents(list, makeEvent({ id: 5, time: '2026-12-11T17:00:00Z' }), filter)).toBe(list);
    // the range is half-open [from, to)
    expect(applyToEvents(list, makeEvent({ id: 5, time: '2026-12-11T16:00:00Z' }), filter)).toBe(list);
    // lists without "to" are open-ended (the server defaults to now): newer events are accepted
    expect(applyToEvents(list, makeEvent({ id: 5, time: '2026-12-11T17:00:00Z' }), { from: filter.from })!.length).toBe(2);
    // acknowledging removes the event from an "unacknowledged only" list
    const unack = applyToEvents(list, makeEvent({ id: 1, acknowledged_at: '2026-12-11T15:40:00Z', acknowledged_by: 'a' }), {
      ...filter,
      unacknowledged: true,
    })!;
    expect(unack).toEqual([]);
  });
});

describe('live reducer: commands', () => {
  it('upserts commands newest first', () => {
    const list: Command[] = [makeCommand({ id: 1 })];
    const next = applyToCommands(list, makeCommand({ id: 2, type: 'engine_cut' }))!;
    expect(next.map((c) => c.id)).toEqual([2, 1]);
    const updated = applyToCommands(next, makeCommand({ id: 1, status: 'acknowledged', reply: 'OK' }))!;
    expect(updated.map((c) => [c.id, c.status])).toEqual([
      [2, 'pending'],
      [1, 'acknowledged'],
    ]);
  });
});

describe('applyLiveMessage on the query cache', () => {
  it('updates devices, device detail, events, and commands caches', () => {
    const qc = new QueryClient();
    qc.setQueryData<Device[]>(keys.devices, devices());
    qc.setQueryData<Device>(keys.device(1), makeDevice({ id: 1 }));
    const filter = { from: '2026-12-11T00:00:00Z' };
    qc.setQueryData<FleetEvent[]>(keys.events(filter), []);
    qc.setQueryData<Command[]>(keys.commands(1), []);

    const msgs: LiveMessage[] = [
      { type: 'position', data: makePosition({ device_id: 1, device_time: '2026-12-11T15:02:00Z', speed_kmh: 50 }) },
      { type: 'event', data: makeEvent({ id: 7, time: '2026-12-11T15:02:00Z' }) },
      { type: 'command', data: makeCommand({ id: 3, device_id: 1, status: 'sent' }) },
    ];
    msgs.forEach((m) => applyLiveMessage(qc, m));

    expect(qc.getQueryData<Device[]>(keys.devices)![0]!.last_position!.speed_kmh).toBe(50);
    expect(qc.getQueryData<Device>(keys.device(1))!.last_position!.speed_kmh).toBe(50);
    expect(qc.getQueryData<FleetEvent[]>(keys.events(filter))!.map((e) => e.id)).toEqual([7]);
    expect(qc.getQueryData<Command[]>(keys.commands(1))!.map((c) => c.status)).toEqual(['sent']);
    expect(qc.getQueryData<Command>(keys.command(3))).toBeUndefined();
  });
});

describe('applyLiveMessage: device_updated, device_deleted, resync', () => {
  it('upserts device_updated into the list and the device detail', () => {
    const qc = new QueryClient();
    qc.setQueryData<Device[]>(keys.devices, devices());
    qc.setQueryData<Device>(keys.device(2), makeDevice({ id: 2 }));
    const updated = makeDevice({ id: 2, name: 'Renombrado', profile_applied_at: '2026-12-11T15:10:00Z' });
    applyLiveMessage(qc, { type: 'device_updated', data: updated });
    expect(qc.getQueryData<Device[]>(keys.devices)!.map((d) => [d.id, d.name])).toEqual([
      [1, 'Camión 01'],
      [2, 'Renombrado'],
    ]);
    expect(qc.getQueryData<Device>(keys.device(2))).toEqual(updated);

    const created = makeDevice({ id: 9, name: 'Nuevo' });
    applyLiveMessage(qc, { type: 'device_updated', data: created });
    expect(qc.getQueryData<Device[]>(keys.devices)!.map((d) => d.id)).toEqual([1, 2, 9]);
  });

  it('removes a device on device_deleted', () => {
    const qc = new QueryClient();
    qc.setQueryData<Device[]>(keys.devices, devices());
    qc.setQueryData<Device>(keys.device(1), makeDevice({ id: 1 }));
    qc.setQueryData<Device>(keys.device(2), makeDevice({ id: 2 }));
    applyLiveMessage(qc, { type: 'device_deleted', data: { device_id: 1 } });
    expect(qc.getQueryData<Device[]>(keys.devices)!.map((d) => d.id)).toEqual([2]);
    expect(qc.getQueryData(keys.device(1))).toBeUndefined();
    expect(qc.getQueryData<Device>(keys.device(2))!.id).toBe(2);
    // unknown ids leave the list untouched
    const before = qc.getQueryData<Device[]>(keys.devices);
    applyLiveMessage(qc, { type: 'device_deleted', data: { device_id: 42 } });
    expect(qc.getQueryData<Device[]>(keys.devices)).toBe(before);
  });

  it('invalidates every cached query on resync', () => {
    const qc = new QueryClient();
    qc.setQueryData<Device[]>(keys.devices, devices());
    qc.setQueryData<FleetEvent[]>(keys.events({ from: '2026-12-11T00:00:00Z' }), []);
    qc.setQueryData<Command[]>(keys.commands(1), []);
    applyLiveMessage(qc, { type: 'resync' });
    const states = qc.getQueryCache().getAll().map((q) => q.state.isInvalidated);
    expect(states).toEqual([true, true, true]);
  });
});
