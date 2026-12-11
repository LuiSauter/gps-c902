import { describe, expect, it } from 'vitest';
import { es } from '../i18n/es';
import { validateSettings } from './SettingsPage';

const form = (over: Partial<Parameters<typeof validateSettings>[0]> = {}) => ({
  engine_cut_max_speed_kmh: '20',
  command_password: '000000',
  apn: 'internet.entel.bo',
  server_domain: 'gps.nextlogsrl.com',
  server_port: '5023',
  ...over,
});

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
});
