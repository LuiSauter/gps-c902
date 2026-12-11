import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Command, Device, LiveMessage, User } from '../api/types';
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
    expect(res.body).toMatchObject({ error: { code: 'speed_too_high' } });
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
    expect(noConfirm).toMatchObject({ status: 400, body: { error: { code: 'confirmation_required' } } });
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
    expect(res).toMatchObject({ status: 400, body: { error: { code: 'range_too_long' } } });
  });

  it('omits command_password from settings for viewers', async () => {
    await login(server, 'viewer', 'viewer');
    const res = await server.handle({ method: 'GET', url: '/api/settings' });
    expect(res.body).not.toHaveProperty('command_password');
  });
});
