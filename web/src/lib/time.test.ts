import { describe, expect, it } from 'vitest';
import { formatDuration, formatLaPaz, fromLaPazInput, toLaPazInput, validateRange } from './time';

describe('La Paz time', () => {
  it('formats UTC instants as dd/MM/yyyy HH:mm:ss in America/La_Paz (UTC-4)', () => {
    expect(formatLaPaz('2026-12-11T15:04:05Z')).toBe('11/12/2026 11:04:05');
    expect(formatLaPaz('2026-01-01T02:00:00Z')).toBe('31/12/2025 22:00:00');
    expect(formatLaPaz('2026-07-05T04:00:00.500Z')).toBe('05/07/2026 00:00:00');
  });

  it('shows a dash for missing or invalid times', () => {
    expect(formatLaPaz(null)).toBe('—');
    expect(formatLaPaz(undefined)).toBe('—');
    expect(formatLaPaz('not a date')).toBe('—');
  });

  it('converts between UTC and datetime-local values in La Paz time', () => {
    expect(toLaPazInput('2026-12-11T15:04:05Z')).toBe('2026-12-11T11:04');
    expect(toLaPazInput('2026-01-01T02:00:00Z')).toBe('2025-12-31T22:00');
    expect(fromLaPazInput('2026-12-11T11:04')).toBe('2026-12-11T15:04:00Z');
    expect(fromLaPazInput('2025-12-31T22:00')).toBe('2026-01-01T02:00:00Z');
    expect(fromLaPazInput('')).toBeNull();
  });

  it('validates ranges: order and 31-day cap', () => {
    expect(validateRange('2026-12-01T00:00:00Z', '2027-01-01T00:00:00Z')).toBeNull();
    expect(validateRange('2026-12-01T00:00:00Z', '2027-01-01T00:00:01Z')).toBe('range_too_long');
    expect(validateRange('2026-12-02T00:00:00Z', '2026-12-01T00:00:00Z')).toBe('range_order');
    expect(validateRange('2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')).toBe('range_order');
    expect(validateRange(null, '2026-12-01T00:00:00Z')).toBe('range_invalid');
  });

  it('formats durations', () => {
    expect(formatDuration(59)).toBe('59 s');
    expect(formatDuration(600)).toBe('10 min');
    expect(formatDuration(3725)).toBe('1 h 02 min');
    expect(formatDuration(90000)).toBe('1 d 1 h');
  });
});
