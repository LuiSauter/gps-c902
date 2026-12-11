import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Command, Device, FleetEvent, Geofence, LiveMessage, User } from '../api/types';
import { MockServer } from './server';

const NOW = Date.parse('2026-12-11T15:00:00Z');

async function login(server: MockServer, username: string, password: string) {
  return server.handle({ method: 'POST', url: '/api/auth/login', body: { username, password } });
}

function setLastPosition(server: MockServer, id: number, speed: number, ageMs: number) {
  const d = server.db.devices.find((x) => x.id === id)!;
  d.online = true;
  d.last_position = { ...d.last_position!, speed_kmh: speed, device_time: new Date(Date.now() - ageMs).toISOString() };
}

describe('MockServer', () => {
  let server: MockServer;
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(NOW);
    server = new MockServer({ seed: 1 });
  });
  afterEach(() => {
    server.stop();
    vi.useRealTimers();
  });

  it('authenticates admin/admin as operator and viewer/viewer as viewer', async () => {
    expect((await server.handle({ method: 'GET', url: '/api/devices' })).status).toBe(401);
    const bad = await login(server, 'admin', 'x');
    expect(bad).toMatchObject({ status: 401, body: { error: { code: 'invalid_credentials' } } });
    const ok = await login(server, 'admin', 'admin');
    expect(ok.status).toBe(200);
    expect((ok.body as User).role).toBe('operator');
    await login(server, 'viewer', 'viewer');
    expect(((await server.handle({ method: 'GET', url: '/api/auth/me' })).body as User).role).toBe('viewer');
  });

  it('serves a fleet of ~5 vehicles around La Paz', async () => {
    await login(server, 'admin', 'admin');
    const res = await server.handle({ method: 'GET', url: '/api/devices' });
    const list = res.body as Device[];
    expect(list.length).toBeGreaterThanOrEqual(5);
    for (const d of list) {
      expect(d.imei).toMatch(/^\d{15}$/);
      expect(d.last_position!.lat).toBeGreaterThan(-16.7);
      expect(d.last_position!.lat).toBeLessThan(-16.3);
      expect(d.last_position!.lon).toBeGreaterThan(-68.3);
      expect(d.last_position!.lon).toBeLessThan(-67.9);
    }
  });

  it('refuses an engine cut above the speed limit with 409 speed_too_high and creates no command', async () => {
    await login(server, 'admin', 'admin');
    setLastPosition(server, 1, 60, 30_000);
    const before = server.db.commands.length;
    const res = await server.handle({
      method: 'POST',
      url: '/api/devices/1/commands',
      body: { type: 'engine_cut', params: { confirm: true } },
    });
    expect(res.status).toBe(409);
    expect(res.body).toMatchObject({ error: { code: 'speed_too_high', details: { speed_kmh: 60, limit_kmh: 20 } } });
    expect(server.db.commands.length).toBe(before);
  });

  it('allows the cut when the last position is older than 2 minutes', async () => {
    await login(server, 'admin', 'admin');
    setLastPosition(server, 1, 60, 3 * 60_000);
    const res = await server.handle({
      method: 'POST',
      url: '/api/devices/1/commands',
      body: { type: 'engine_cut', params: { confirm: true } },
    });
    expect(res.status).toBe(202);
  });

  it('requires {"confirm": true} and the operator role', async () => {
    await login(server, 'admin', 'admin');
    setLastPosition(server, 1, 0, 1000);
    const noConfirm = await server.handle({ method: 'POST', url: '/api/devices/1/commands', body: { type: 'engine_cut', params: {} } });
    expect(noConfirm).toMatchObject({ status: 422, body: { error: { code: 'confirmation_required' } } });
    await login(server, 'viewer', 'viewer');
    const forbidden = await server.handle({
      method: 'POST',
      url: '/api/devices/1/commands',
      body: { type: 'engine_cut', params: { confirm: true } },
    });
    expect(forbidden.status).toBe(403);
  });

  it('moves commands pending -> sent -> acknowledged and reports the cut state live', async () => {
    await login(server, 'admin', 'admin');
    setLastPosition(server, 1, 5, 1000);
    const messages: LiveMessage[] = [];
    server.subscribe((m) => messages.push(m));
    const res = await server.handle({
      method: 'POST',
      url: '/api/devices/1/commands',
      body: { type: 'engine_cut', params: { confirm: true } },
    });
    const cmd = res.body as Command;
    expect(cmd).toMatchObject({ status: 'pending', type: 'engine_cut', text: 'DYD,000000#', requested_by: 'admin' });
    vi.advanceTimersByTime(1500);
    expect(server.db.commands.find((c) => c.id === cmd.id)!.status).toBe('sent');
    vi.advanceTimersByTime(3000);
    const done = (await server.handle({ method: 'GET', url: `/api/commands/${cmd.id}` })).body as Command;
    expect(done.status).toBe('acknowledged');
    expect(done.reply).toBeTruthy();
    const statuses = messages.filter((m) => m.type === 'command').map((m) => (m.data as Command).status);
    expect(statuses).toEqual(['pending', 'sent', 'acknowledged']);
    expect(messages.some((m) => m.type === 'status' && m.data.device_id === 1 && m.data.fuel_cut)).toBe(true);
    expect(messages.some((m) => m.type === 'event' && m.data.type === 'fuel_cut')).toBe(true);
  });

  it('keeps commands for offline devices pending', async () => {
    await login(server, 'admin', 'admin');
    const d = server.db.devices.find((x) => x.id === 2)!;
    d.online = false;
    const res = await server.handle({ method: 'POST', url: '/api/devices/2/commands', body: { type: 'status_query', params: {} } });
    vi.advanceTimersByTime(10_000);
    expect(server.db.commands.find((c) => c.id === (res.body as Command).id)!.status).toBe('pending');
  });

  it('validates IMEI on device creation and rejects duplicates', async () => {
    await login(server, 'admin', 'admin');
    const body = { imei: '123', name: 'X', plate: 'P', sim_phone: '+591', operator: 'Entel', notes: '' };
    expect((await server.handle({ method: 'POST', url: '/api/devices', body })).status).toBe(422);
    const ok = await server.handle({ method: 'POST', url: '/api/devices', body: { ...body, imei: '869999999999999' } });
    expect(ok.status).toBe(201);
    const dup = await server.handle({ method: 'POST', url: '/api/devices', body: { ...body, imei: '869999999999999' } });
    expect(dup).toMatchObject({ status: 409, body: { error: { code: 'imei_taken' } } });
  });

  it('caps time ranges at 31 days', async () => {
    await login(server, 'admin', 'admin');
    const res = await server.handle({
      method: 'GET',
      url: '/api/devices/1/positions?from=2026-10-01T00:00:00Z&to=2026-12-01T00:00:00Z',
    });
    expect(res).toMatchObject({ status: 422, body: { error: { code: 'range_too_long' } } });
  });

  it('omits command_password from settings for viewers', async () => {
    await login(server, 'viewer', 'viewer');
    const res = await server.handle({ method: 'GET', url: '/api/settings' });
    expect(res.body).not.toHaveProperty('command_password');
  });

  it('answers the contract error codes and statuses', async () => {
    expect(await server.handle({ method: 'GET', url: '/api/devices' })).toMatchObject({
      status: 401,
      body: { error: { code: 'unauthorized' } },
    });
    await login(server, 'admin', 'admin');
    expect(await server.handle({ method: 'POST', url: '/api/devices', body: 'not an object' })).toMatchObject({
      status: 400,
      body: { error: { code: 'invalid_request' } },
    });
    expect(await server.handle({ method: 'GET', url: '/api/events' })).toMatchObject({
      status: 400,
      body: { error: { code: 'invalid_request' } },
    });
    expect(await server.handle({ method: 'GET', url: '/api/devices/999' })).toMatchObject({
      status: 404,
      body: { error: { code: 'not_found' } },
    });
    expect(await server.handle({ method: 'GET', url: '/api/nothing' })).toMatchObject({ status: 404, body: { error: { code: 'not_found' } } });
    const noName = await server.handle({
      method: 'POST',
      url: '/api/devices',
      body: { imei: '869999999999990', name: ' ', plate: '', sim_phone: '', operator: '', notes: '' },
    });
    expect(noName).toMatchObject({ status: 422, body: { error: { code: 'validation_failed', details: { field: 'name' } } } });
    expect(await server.handle({ method: 'POST', url: '/api/devices', body: { imei: '12', name: 'X' } })).toMatchObject({
      status: 422,
      body: { error: { code: 'invalid_imei' } },
    });
    const badTimer = await server.handle({
      method: 'POST',
      url: '/api/devices/1/commands',
      body: { type: 'set_timer', params: { acc_on_secs: 1, acc_off_secs: 300 } },
    });
    expect(badTimer).toMatchObject({ status: 422, body: { error: { code: 'validation_failed', details: { field: 'params.acc_on_secs' } } } });
    await login(server, 'viewer', 'viewer');
    expect(await server.handle({ method: 'DELETE', url: '/api/geofences/1' })).toMatchObject({
      status: 403,
      body: { error: { code: 'forbidden' } },
    });
  });

  it('treats "to" as optional (default now) and ranges as half-open', async () => {
    await login(server, 'admin', 'admin');
    const all = (await server.handle({ method: 'GET', url: '/api/events?from=2026-12-01T00:00:00Z' })).body as FleetEvent[];
    expect(all.length).toBeGreaterThan(0);
    const newest = all[0]!;
    const halfOpen = (await server.handle({ method: 'GET', url: `/api/events?from=2026-12-01T00:00:00Z&to=${newest.time}` }))
      .body as FleetEvent[];
    expect(halfOpen.some((e) => e.id === newest.id)).toBe(false);
    const positions = await server.handle({ method: 'GET', url: '/api/devices/1/positions?from=2026-12-11T14:00:00Z' });
    expect(positions.status).toBe(200);
    expect(await server.handle({ method: 'GET', url: '/api/devices/1/positions?from=2026-11-01T00:00:00Z' })).toMatchObject({
      status: 422,
      body: { error: { code: 'range_too_long' } },
    });
  });

  it('answers geofence_visits rows with the rules fields (enter_time, exit_time, geofence_name)', async () => {
    await login(server, 'admin', 'admin');
    const fence = await server.handle({
      method: 'POST',
      url: '/api/geofences',
      body: { name: 'Todo La Paz', kind: 'circle', coordinates: [], center: { lat: -16.5, lon: -68.13 }, radius_m: 100_000, color: '#ff0000', device_ids: [] },
    });
    expect(fence.status).toBe(201);
    const res = await server.handle({ method: 'GET', url: '/api/reports/geofence_visits?from=2026-12-11T13:00:00Z&to=2026-12-11T15:00:00Z' });
    expect(res.status).toBe(200);
    const rows = res.body as Record<string, unknown>[];
    const own = rows.filter((r) => r.geofence_id === (fence.body as Geofence).id);
    expect(own.length).toBeGreaterThan(0);
    for (const r of own) {
      expect(Object.keys(r).sort()).toEqual(['device_id', 'duration_s', 'enter_time', 'exit_time', 'geofence_id', 'geofence_name']);
      expect(r.geofence_name).toBe('Todo La Paz');
      // Inside for the whole range: entry before the range and no exit yet (rules semantics).
      expect(r.enter_time).toBeNull();
      expect(r.exit_time).toBeNull();
      expect(r.duration_s).toBeNull();
    }
  });

  it('names report downloads <kind>_<from date>_<to date>.csv', async () => {
    await login(server, 'admin', 'admin');
    const res = await server.handle({
      method: 'GET',
      url: '/api/reports/trips?from=2026-12-01T00:00:00Z&to=2026-12-08T00:00:00Z&format=csv',
    });
    expect(res.status).toBe(200);
    expect(res.headers!['Content-Disposition']).toBe('attachment; filename="trips_2026-12-01_2026-12-08.csv"');
  });

  it('refuses to delete a device with history (409 device_has_history) and deletes a new one live', async () => {
    await login(server, 'admin', 'admin');
    const messages: LiveMessage[] = [];
    server.subscribe((m) => messages.push(m));
    const before = server.db.devices.length;
    expect(await server.handle({ method: 'DELETE', url: '/api/devices/1' })).toMatchObject({
      status: 409,
      body: { error: { code: 'device_has_history' } },
    });
    expect(server.db.devices.length).toBe(before);
    const created = await server.handle({
      method: 'POST',
      url: '/api/devices',
      body: { imei: '869999999999998', name: 'Nuevo', plate: '', sim_phone: '', operator: '', notes: '' },
    });
    const id = (created.body as Device).id;
    expect(messages).toContainEqual({ type: 'device_updated', data: created.body });
    expect((await server.handle({ method: 'DELETE', url: `/api/devices/${id}` })).status).toBe(204);
    expect(messages).toContainEqual({ type: 'device_deleted', data: { device_id: id } });
    expect(server.db.devices.length).toBe(before);
  });

  it('emits device_updated on edits and when the profile is applied', async () => {
    await login(server, 'admin', 'admin');
    setLastPosition(server, 2, 10, 1000);
    const messages: LiveMessage[] = [];
    server.subscribe((m) => messages.push(m));
    const d = server.db.devices.find((x) => x.id === 2)!;
    const res = await server.handle({
      method: 'PATCH',
      url: '/api/devices/2',
      body: { name: 'Editado', profile: { ...d.profile, timer_acc_on_secs: 30 } },
    });
    expect(res.status).toBe(200);
    const updates = () => messages.filter((m) => m.type === 'device_updated').map((m) => m.data as Device);
    expect(updates()).toHaveLength(1);
    expect(updates()[0]).toMatchObject({ id: 2, name: 'Editado', profile_applied_at: null });
    vi.advanceTimersByTime(5000);
    expect(updates()).toHaveLength(2);
    expect(updates()[1]!.profile_applied_at).not.toBeNull();
  });

  it('emits resync when the client fell behind (simulation gap)', async () => {
    const messages: LiveMessage[] = [];
    server.subscribe((m) => messages.push(m));
    server.tick();
    expect(messages.some((m) => m.type === 'resync')).toBe(false);
    vi.setSystemTime(NOW + 5 * 60_000);
    server.tick();
    expect(messages).toContainEqual({ type: 'resync' });
  });

  it('guards the last operator and self-deletion', async () => {
    await login(server, 'admin', 'admin');
    expect(await server.handle({ method: 'PATCH', url: '/api/users/1', body: { role: 'viewer' } })).toMatchObject({
      status: 409,
      body: { error: { code: 'last_operator' } },
    });
    expect(await server.handle({ method: 'DELETE', url: '/api/users/1' })).toMatchObject({
      status: 409,
      body: { error: { code: 'cannot_delete_self' } },
    });
    expect(await server.handle({ method: 'POST', url: '/api/users', body: { username: 'nuevo', password: 'short', role: 'viewer' } })).toMatchObject(
      { status: 422, body: { error: { code: 'validation_failed', details: { field: 'password' } } } },
    );
  });

  it('applies the contract validation limits', async () => {
    await login(server, 'admin', 'admin');
    const settings = (body: object) => server.handle({ method: 'PATCH', url: '/api/settings', body });
    expect(await settings({ command_password: 'Abc123' })).toMatchObject({ status: 200, body: { command_password: 'Abc123' } });
    expect(await settings({ command_password: 'A'.repeat(16) })).toMatchObject({ status: 200 });
    for (const bad of ['', 'A'.repeat(17), 'abc-12']) {
      expect(await settings({ command_password: bad })).toMatchObject({
        status: 422,
        body: { error: { code: 'validation_failed', details: { field: 'command_password' } } },
      });
    }
    expect(await settings({ engine_cut_max_speed_kmh: 121 })).toMatchObject({
      status: 422,
      body: { error: { code: 'validation_failed', details: { field: 'engine_cut_max_speed_kmh' } } },
    });
    expect(await settings({ server_port: 0 })).toMatchObject({
      status: 422,
      body: { error: { code: 'validation_failed', details: { field: 'server_port' } } },
    });
    const circle = (radius_m: number) =>
      server.handle({
        method: 'POST',
        url: '/api/geofences',
        body: { name: 'C', kind: 'circle', coordinates: [], center: { lat: -16.5, lon: -68.1 }, radius_m, color: '#ff0000', device_ids: [] },
      });
    expect(await circle(9)).toMatchObject({ status: 422, body: { error: { code: 'validation_failed', details: { field: 'radius_m' } } } });
    expect(await circle(100_001)).toMatchObject({ status: 422 });
    const ok = await circle(10);
    expect(ok.status).toBe(201);
    expect((ok.body as Geofence).coordinates).toEqual([]);
  });
});
