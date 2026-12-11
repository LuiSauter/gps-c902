import { screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { es } from '../i18n/es';
import { formatLaPaz } from '../lib/time';
import { renderWithProviders } from '../test/render';
import { ReportsPage } from './ReportsPage';

// Exactly the fields of `GeofenceVisitRow` in crates/rules/src/reports.rs.
const VISITS = [
  {
    device_id: 7,
    geofence_id: 3,
    geofence_name: 'Depósito',
    enter_time: '2026-12-11T13:00:00Z',
    exit_time: '2026-12-11T13:45:00Z',
    duration_s: 2700,
  },
  { device_id: 7, geofence_id: 3, geofence_name: 'Depósito', enter_time: '2026-12-11T14:30:00Z', exit_time: null, duration_s: null },
];

describe('ReportsPage geofence visits', () => {
  beforeEach(() => {
    setTransport(async (url) => {
      const u = String(url);
      const body = u.startsWith('/api/reports/geofence_visits') ? VISITS : [];
      return new Response(JSON.stringify(body), { status: 200, headers: { 'Content-Type': 'application/json' } });
    });
  });
  afterEach(() => resetClient());

  it('renders enter and exit times, the geofence name and open visits', async () => {
    renderWithProviders(<ReportsPage />);
    await userEvent.selectOptions(screen.getByLabelText(es.reports.kind), 'geofence_visits');
    await userEvent.click(screen.getByRole('button', { name: es.reports.run }));
    const table = await screen.findByRole('table');
    const headers = within(table)
      .getAllByRole('columnheader')
      .map((h) => h.textContent);
    expect(headers).toEqual([
      es.reports.columns.device_id,
      es.reports.columns.geofence_id,
      es.reports.columns.geofence_name,
      es.reports.columns.enter_time,
      es.reports.columns.exit_time,
      es.reports.columns.duration_s,
    ]);
    for (const label of ['enter_time', 'exit_time', 'geofence_name']) {
      expect(es.reports.columns[label], label).toBeTruthy();
    }
    const rows = within(table).getAllByRole('row').slice(1);
    expect(rows).toHaveLength(2);
    const first = within(rows[0]!).getAllByRole('cell').map((c) => c.textContent);
    expect(first[2]).toBe('Depósito');
    expect(first[3]).toBe(formatLaPaz('2026-12-11T13:00:00Z'));
    expect(first[4]).toBe(formatLaPaz('2026-12-11T13:45:00Z'));
    const open = within(rows[1]!).getAllByRole('cell').map((c) => c.textContent);
    expect(open[4]).toBe(es.app.none);
    expect(open[5]).toBe(es.app.none);
  });
});
