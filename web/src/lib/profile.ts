// Config profile defaults and validation (docs/api.md ConfigProfile; T5, F08, F14-F19, F26, F43, F44; anti-jamming F25 is always off).
import type { ConfigProfile } from '../api/types';
import { es } from '../i18n/es';

export const defaultProfile: ConfigProfile = {
  timer_acc_on_secs: 10,
  timer_acc_off_secs: 300,
  alarms: {
    vibration: { enabled: true, mode: 'gprs' },
    power_cut: { enabled: true, mode: 'gprs' },
    acc_on: { enabled: true, mode: 'gprs' },
    acc_off: { enabled: true, mode: 'gprs' },
    sos: { enabled: true, mode: 'gprs' },
  },
  center_numbers: [],
  v3_protocol: true,
  ext_voltage_report: true,
  iccid_report: true,
  timezone: 'W,4,0',
  overspeed_kmh: 80,
};

export const PROFILE_LIMITS = {
  timerOn: { min: 5, max: 60 },
  timerOff: { min: 5, max: 1800 },
  centerMax: 3,
  overspeed: { min: 1, max: 250 },
} as const;

export const PHONE_RE = /^\+?\d{6,15}$/;
export const TIMEZONE_RE = /^[EW],\d{1,2},\d{1,2}$/;

export type ProfileField = 'timer_acc_on_secs' | 'timer_acc_off_secs' | 'center_numbers' | 'timezone' | 'overspeed_kmh';
export type ProfileErrors = Partial<Record<ProfileField, string>>;

const intIn = (v: number, min: number, max: number) => Number.isInteger(v) && v >= min && v <= max;

export function validateProfile(p: ConfigProfile): ProfileErrors {
  const errors: ProfileErrors = {};
  if (!intIn(p.timer_acc_on_secs, PROFILE_LIMITS.timerOn.min, PROFILE_LIMITS.timerOn.max)) {
    errors.timer_acc_on_secs = es.profile.errors.timerOn;
  }
  if (!intIn(p.timer_acc_off_secs, PROFILE_LIMITS.timerOff.min, PROFILE_LIMITS.timerOff.max)) {
    errors.timer_acc_off_secs = es.profile.errors.timerOff;
  }
  if (p.center_numbers.length > PROFILE_LIMITS.centerMax) {
    errors.center_numbers = es.profile.errors.centerMax;
  } else if (p.center_numbers.some((n) => !PHONE_RE.test(n))) {
    errors.center_numbers = es.profile.errors.centerFormat;
  }
  if (!TIMEZONE_RE.test(p.timezone)) errors.timezone = es.profile.errors.timezone;
  if (p.overspeed_kmh !== null && !intIn(p.overspeed_kmh, PROFILE_LIMITS.overspeed.min, PROFILE_LIMITS.overspeed.max)) {
    errors.overspeed_kmh = es.profile.errors.overspeed;
  }
  return errors;
}
