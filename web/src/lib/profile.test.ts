import { describe, expect, it } from 'vitest';
import { es } from '../i18n/es';
import { defaultProfile, validateProfile } from './profile';

const p = () => structuredClone(defaultProfile);

describe('profile validation', () => {
  it('accepts the default profile', () => {
    expect(validateProfile(p())).toEqual({});
  });

  it('enforces 5-60 s with ACC on (inclusive bounds, integers)', () => {
    for (const ok of [5, 60]) expect(validateProfile({ ...p(), timer_acc_on_secs: ok })).toEqual({});
    for (const bad of [4, 61, 10.5, Number.NaN]) {
      expect(validateProfile({ ...p(), timer_acc_on_secs: bad })).toEqual({ timer_acc_on_secs: es.profile.errors.timerOn });
    }
  });

  it('enforces 5-1800 s with ACC off', () => {
    for (const ok of [5, 1800]) expect(validateProfile({ ...p(), timer_acc_off_secs: ok })).toEqual({});
    for (const bad of [4, 1801]) {
      expect(validateProfile({ ...p(), timer_acc_off_secs: bad })).toEqual({ timer_acc_off_secs: es.profile.errors.timerOff });
    }
  });

  it('allows at most 3 valid center numbers', () => {
    expect(validateProfile({ ...p(), center_numbers: [] })).toEqual({});
    expect(validateProfile({ ...p(), center_numbers: ['+59170000001', '+59170000002', '70000003'] })).toEqual({});
    expect(validateProfile({ ...p(), center_numbers: ['+59170000001', '+59170000002', '+59170000003', '+59170000004'] })).toEqual({
      center_numbers: es.profile.errors.centerMax,
    });
    expect(validateProfile({ ...p(), center_numbers: ['abc'] })).toEqual({ center_numbers: es.profile.errors.centerFormat });
  });

  it('validates timezone and overspeed', () => {
    expect(validateProfile({ ...p(), timezone: 'E,5,30' })).toEqual({});
    expect(validateProfile({ ...p(), timezone: 'UTC-4' })).toEqual({ timezone: es.profile.errors.timezone });
    expect(validateProfile({ ...p(), overspeed_kmh: null })).toEqual({});
    expect(validateProfile({ ...p(), overspeed_kmh: 0 })).toEqual({ overspeed_kmh: es.profile.errors.overspeed });
    expect(validateProfile({ ...p(), overspeed_kmh: 251 })).toEqual({ overspeed_kmh: es.profile.errors.overspeed });
  });
});
