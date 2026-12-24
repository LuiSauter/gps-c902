import { describe, expect, it } from 'vitest';
import { EVENT_TYPES, severityOf } from '../api/types';
import { es } from '../i18n/es';
import { makeEvent } from '../test/fixtures';
import { eventDetails } from './EventsTable';

describe('navigation event types', () => {
  it('have Spanish labels and the severities of docs/api.md', () => {
    const added = ['trip_start', 'trip_end', 'idle', 'continuous_driving', 'maintenance_due'] as const;
    for (const t of added) expect(EVENT_TYPES).toContain(t);
    expect(added.map((t) => es.events.types[t])).toEqual([
      'Inicio de viaje',
      'Fin de viaje',
      'Ralentí prolongado',
      'Conducción continua',
      'Mantenimiento por km',
    ]);
    expect(added.map(severityOf)).toEqual(['info', 'info', 'warning', 'warning', 'warning']);
  });
});

describe('eventDetails', () => {
  it('describes computed and device harsh driving', () => {
    const computed = makeEvent({
      type: 'harsh_braking',
      severity: 'warning',
      details: { source: 'computed', from_kmh: 60, to_kmh: 40, rate_kmh_per_s: 10 },
    });
    expect(eventDetails(computed)).toBe('60 → 40 km/h (10 km/h por segundo)');
    const device = makeEvent({ type: 'harsh_acceleration', severity: 'warning', details: { alarm_code: 240, source: 'device' } });
    expect(eventDetails(device)).toBe('Detectado por el equipo');
  });

  it('describes trips, idling, continuous driving and maintenance', () => {
    expect(eventDetails(makeEvent({ type: 'trip_end', details: { distance_km: 12.345, duration_secs: 1500 } }))).toBe(
      'Viaje de 12,3 km en 25 min',
    );
    expect(eventDetails(makeEvent({ type: 'idle', details: { duration_secs: 300 } }))).toBe('Duración: 5 min');
    expect(eventDetails(makeEvent({ type: 'continuous_driving', details: { duration_secs: 14400 } }))).toBe('Duración: 4 h 00 min');
    expect(eventDetails(makeEvent({ type: 'maintenance_due', details: { odometer_km: 5001, milestone_km: 5000 } }))).toBe(
      'Odómetro 5001 km (mantenimiento de los 5000 km)',
    );
    expect(eventDetails(makeEvent({ type: 'trip_start', details: {} }))).toBe('');
  });
});
