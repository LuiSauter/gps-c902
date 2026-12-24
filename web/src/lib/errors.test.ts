import { describe, expect, it } from 'vitest';
import { ApiError } from '../api/client';
import { es } from '../i18n/es';
import { errorMessage } from './errors';

const err = (status: number, code: string, details: Record<string, unknown> = {}) =>
  new ApiError(status, code, 'English server text that must never be shown', details);

describe('errorMessage', () => {
  it('translates every contract error code to Spanish and never shows the server message', () => {
    const cases: [number, string, string][] = [
      [400, 'invalid_request', es.errors.invalid_request],
      [401, 'unauthorized', es.errors.unauthorized],
      [401, 'invalid_credentials', es.login.invalid],
      [403, 'forbidden', es.errors.forbidden],
      [404, 'not_found', es.errors.not_found],
      [409, 'imei_taken', es.errors.imei_taken],
      [409, 'email_taken', es.errors.email_taken],
      [409, 'device_has_history', es.errors.device_has_history],
      [409, 'cannot_delete_self', es.errors.cannot_delete_self],
      [409, 'last_operator', es.errors.last_operator],
      [409, 'device_offline', es.errors.device_offline],
      [422, 'invalid_imei', es.devices.errors.imei],
      [422, 'confirmation_required', es.errors.confirmation_required],
      [422, 'range_too_long', es.time.rangeTooLong],
      [429, 'rate_limited', es.login.rateLimited],
    ];
    for (const [status, code, text] of cases) {
      const msg = errorMessage(err(status, code));
      expect(msg, code).toBe(text);
      expect(msg).not.toContain('English');
    }
  });

  it('names the field of validation_failed in Spanish', () => {
    expect(errorMessage(err(422, 'validation_failed', { field: 'radius_m' }))).toBe(es.errors.validation_failed(es.geofences.radius));
    expect(errorMessage(err(422, 'validation_failed', { field: 'command_password' }))).toBe(
      es.errors.validation_failed(es.settings.commandPassword),
    );
    expect(errorMessage(err(422, 'validation_failed', { field: 'email' }))).toBe(es.errors.validation_failed(es.users.email));
    expect(errorMessage(err(422, 'validation_failed'))).toBe(es.errors.validation_failed());
    expect(errorMessage(err(422, 'validation_failed', { field: 'text' }))).toBe(es.commands.rawVehicleControl);
  });

  it('names the navigation thresholds of validation_failed in Spanish', () => {
    const fields = {
      harsh_accel_kmh_per_s: es.settings.harshAccel,
      harsh_brake_kmh_per_s: es.settings.harshBrake,
      stop_speed_kmh: es.settings.stopSpeed,
      min_stop_minutes: es.settings.minStop,
      idle_minutes: es.settings.idleMinutes,
      continuous_driving_minutes: es.settings.continuousDriving,
      maintenance_interval_km: es.settings.maintenanceKm,
    };
    for (const [field, label] of Object.entries(fields)) {
      expect(label, field).toBeTruthy();
      expect(errorMessage(err(422, 'validation_failed', { field }))).toBe(es.errors.validation_failed(label));
    }
  });

  it('shows speed and limit of speed_too_high, falling back to the settings limit', () => {
    const both = errorMessage(err(409, 'speed_too_high', { speed_kmh: 37, limit_kmh: 20 }), { maxSpeedKmh: 99 });
    expect(both).toBe(es.errors.speed_too_high(37, 20));
    expect(both).toContain('37 km/h');
    expect(both).toContain('20 km/h');
    expect(errorMessage(err(409, 'speed_too_high'), { maxSpeedKmh: 25 })).toBe(es.errors.speed_too_high(undefined, 25));
    expect(errorMessage(err(409, 'speed_too_high'))).toBe(es.errors.speed_too_high(undefined, undefined));
  });

  it('shows a generic Spanish error for unknown codes, network failures and non-API errors', () => {
    expect(errorMessage(err(418, 'teapot'))).toBe(es.errors.generic);
    expect(errorMessage(err(500, 'http_500'))).toBe(es.errors.generic);
    expect(errorMessage(new ApiError(0, 'network_error', 'Failed to fetch'))).toBe(es.errors.network);
    expect(errorMessage(new Error('boom'))).toBe(es.errors.generic);
  });
});
