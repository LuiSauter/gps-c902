import { ApiError } from '../api/client';
import { es } from '../i18n/es';

const KNOWN: Record<string, string> = {
  confirmation_required: es.errors.confirmation_required,
  imei_taken: es.errors.imei_taken,
  invalid_imei: es.devices.errors.imei,
  username_taken: es.errors.username_taken,
  xlsx_mock: es.errors.xlsx_mock,
  push_unavailable: es.push.mock,
  rate_limited: es.login.rateLimited,
  range_too_long: es.time.rangeTooLong,
};

/** User-facing (Spanish) message for an error; falls back to the server message. */
export function errorMessage(e: unknown, ctx: { maxSpeedKmh?: number } = {}): string {
  if (e instanceof ApiError) {
    if (e.status === 0) return es.errors.network;
    if (e.code === 'speed_too_high') return es.errors.speed_too_high(ctx.maxSpeedKmh);
    const known = KNOWN[e.code];
    if (known) return known;
    if (e.status === 403) return es.errors.forbidden;
    if (e.status === 404) return es.errors.notFound;
    return e.message || es.errors.generic;
  }
  return es.errors.generic;
}
