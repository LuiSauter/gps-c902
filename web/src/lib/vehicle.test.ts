import { describe, expect, it } from 'vitest';
import { reportReason } from './vehicle';

describe('reportReason', () => {
  it('names every GT06 upload mode in Spanish', () => {
    expect([0, 1, 2, 3, 4, 5].map((m) => reportReason(m))).toEqual([
      'Por tiempo',
      'Por distancia',
      'Por cambio de rumbo',
      'Por encendido o apagado',
      'Último punto detenido',
      'Al recuperar la señal',
    ]);
  });

  it('returns null for a missing or unknown mode', () => {
    expect(reportReason(null)).toBeNull();
    expect(reportReason(undefined)).toBeNull();
    expect(reportReason(9)).toBeNull();
  });
});
