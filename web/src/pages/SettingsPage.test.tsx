import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import type { Settings } from '../api/types';
import { es } from '../i18n/es';
import { viewerUser } from '../test/fixtures';
import { renderWithProviders } from '../test/render';
import { bodyOf, recordFetch } from '../test/transport';
import { NAVIGATION_FIELDS, SettingsPage, validateSettings } from './SettingsPage';

afterEach(() => resetClient());

const form = (over: Partial<Parameters<typeof validateSettings>[0]> = {}) => ({
  engine_cut_max_speed_kmh: '20',
  command_password: '000000',
  apn: 'internet.entel.bo',
  server_domain: 'gps.nextlogsrl.com',
  server_port: '5023',
  harsh_accel_kmh_per_s: '8',
  harsh_brake_kmh_per_s: '10',
  stop_speed_kmh: '3',
  min_stop_minutes: '3',
  idle_minutes: '5',
  continuous_driving_minutes: '240',
  maintenance_interval_km: '5000',
  ...over,
});

const settings = (over: Partial<Settings> = {}): Settings => ({
  engine_cut_max_speed_kmh: 20,
  command_password: '000000',
  apn: 'internet.entel.bo',
  server_domain: 'gps.nextlogsrl.com',
  server_port: 5023,
  harsh_accel_kmh_per_s: 8,
  harsh_brake_kmh_per_s: 10,
  stop_speed_kmh: 3,
  min_stop_minutes: 3,
  idle_minutes: 5,
  continuous_driving_minutes: 240,
  maintenance_interval_km: 5000,
  ...over,
});

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

/** docs/api.md: field, lowest and highest accepted value. */
const RANGES = [
  ['harsh_accel_kmh_per_s', 1, 50],
  ['harsh_brake_kmh_per_s', 1, 50],
  ['stop_speed_kmh', 0, 20],
  ['min_stop_minutes', 1, 120],
  ['idle_minutes', 1, 240],
  ['continuous_driving_minutes', 15, 720],
  ['maintenance_interval_km', 0, 100000],
] as const;

describe('validateSettings', () => {
  it('accepts 1-16 letters or digits as command password', () => {
    for (const ok of ['0', '000000', 'Abc123', 'A'.repeat(16)]) {
      expect(validateSettings(form({ command_password: ok }), true), ok).toEqual({});
    }
    for (const bad of ['', 'A'.repeat(17), 'abc-12', 'ñandú']) {
      expect(validateSettings(form({ command_password: bad }), true).command_password, bad).toBe(es.settings.errors.password);
    }
    // viewers do not see the password
    expect(validateSettings(form({ command_password: '' }), false)).toEqual({});
  });

  it('keeps the speed 0-120 and port 1-65535 limits', () => {
    expect(validateSettings(form({ engine_cut_max_speed_kmh: '0' }), true)).toEqual({});
    expect(validateSettings(form({ engine_cut_max_speed_kmh: '120' }), true)).toEqual({});
    expect(validateSettings(form({ engine_cut_max_speed_kmh: '121' }), true).engine_cut_max_speed_kmh).toBe(es.settings.errors.speed);
    expect(validateSettings(form({ server_port: '0' }), true).server_port).toBe(es.settings.errors.port);
    expect(validateSettings(form({ server_port: '65536' }), true).server_port).toBe(es.settings.errors.port);
    expect(validateSettings(form({ server_port: '65535' }), true)).toEqual({});
  });

  it('checks every navigation threshold at both boundaries as a whole number', () => {
    expect(NAVIGATION_FIELDS.map((nf) => [nf.field, nf.min, nf.max])).toEqual(RANGES.map((r) => [...r]));
    for (const [field, min, max] of RANGES) {
      const message = es.settings.errors.range(min, max);
      expect(message).toBe(`Debe ser un número entero entre ${min} y ${max}.`);
      for (const ok of [min, max]) {
        expect(validateSettings(form({ [field]: String(ok) }), true), `${field}=${ok}`).toEqual({});
      }
      for (const bad of [String(min - 1), String(max + 1), '', '2.5', 'abc']) {
        expect(validateSettings(form({ [field]: bad }), true)[field], `${field}=${bad}`).toBe(message);
      }
    }
  });
});

describe('SettingsPage', () => {
  it('shows the navigation thresholds and saves them as numbers', async () => {
    const fetchStub = recordFetch(async (_url, init) =>
      init.method === 'PATCH' ? json(200, settings({ idle_minutes: 7, maintenance_interval_km: 0 })) : json(200, settings()),
    );
    setTransport(fetchStub.fetch);
    renderWithProviders(<SettingsPage />);
    expect(await screen.findByText(es.settings.navigation)).toBeInTheDocument();
    expect(screen.getByLabelText(es.settings.harshAccel)).toHaveValue(8);
    expect(screen.getByLabelText(es.settings.harshBrake)).toHaveValue(10);
    expect(screen.getByLabelText(es.settings.stopSpeed)).toHaveValue(3);
    expect(screen.getByLabelText(es.settings.minStop)).toHaveValue(3);
    expect(screen.getByLabelText(es.settings.continuousDriving)).toHaveValue(240);

    const idle = screen.getByLabelText(es.settings.idleMinutes);
    expect(idle).toHaveValue(5);
    await userEvent.clear(idle);
    await userEvent.type(idle, '7');
    const km = screen.getByLabelText(es.settings.maintenanceKm);
    await userEvent.clear(km);
    await userEvent.type(km, '0');
    await userEvent.click(screen.getByRole('button', { name: es.app.save }));
    await waitFor(() => expect(fetchStub.calls.some((c) => c.init.method === 'PATCH')).toBe(true));
    const patch = fetchStub.calls.find((c) => c.init.method === 'PATCH');
    expect(patch?.url).toBe('/api/settings');
    expect(bodyOf(patch)).toEqual({
      engine_cut_max_speed_kmh: 20,
      command_password: '000000',
      apn: 'internet.entel.bo',
      server_domain: 'gps.nextlogsrl.com',
      server_port: 5023,
      harsh_accel_kmh_per_s: 8,
      harsh_brake_kmh_per_s: 10,
      stop_speed_kmh: 3,
      min_stop_minutes: 3,
      idle_minutes: 7,
      continuous_driving_minutes: 240,
      maintenance_interval_km: 0,
    });
  });

  it('blocks saving an out-of-range threshold with a Spanish message', async () => {
    const fetchStub = recordFetch(async () => json(200, settings()));
    setTransport(fetchStub.fetch);
    renderWithProviders(<SettingsPage />);
    const cont = await screen.findByLabelText(es.settings.continuousDriving);
    await userEvent.clear(cont);
    await userEvent.type(cont, '14');
    expect(screen.getByText(es.settings.errors.range(15, 720))).toBeInTheDocument();
    expect(screen.getByRole('button', { name: es.app.save })).toBeDisabled();
    expect(fetchStub.calls.some((c) => c.init.method === 'PATCH')).toBe(false);
  });

  it('is read only for viewers', async () => {
    const seen: Partial<Settings> = settings();
    delete seen.command_password;
    setTransport(async () => json(200, seen));
    renderWithProviders(<SettingsPage />, { user: viewerUser });
    expect(await screen.findByLabelText(es.settings.harshAccel)).toBeDisabled();
    expect(screen.getByLabelText(es.settings.maintenanceKm)).toBeDisabled();
    expect(screen.queryByRole('button', { name: es.app.save })).not.toBeInTheDocument();
    expect(screen.getByText(es.app.readOnly)).toBeInTheDocument();
  });
});
