import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { es } from '../i18n/es';
import { makeDevice } from '../test/fixtures';
import { renderWithProviders } from '../test/render';
import { DevicesPage } from './DevicesPage';
import { recordFetch } from '../test/transport';

afterEach(() => resetClient());

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

describe('DevicesPage delete', () => {
  it('explains in Spanish that a device with history cannot be deleted (409 device_has_history)', async () => {
    const device = makeDevice({ id: 3, name: 'Camión 03' });
    const fetchStub = recordFetch(async (_url: string, init: RequestInit) =>
      init.method === 'DELETE'
        ? json(409, { error: { code: 'device_has_history', message: 'Device has positions' } })
        : json(200, [device]),
    );
    setTransport(fetchStub.fetch);
    vi.stubGlobal('confirm', () => true);
    renderWithProviders(<DevicesPage />);
    await userEvent.click(await screen.findByRole('button', { name: es.app.delete }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(es.errors.device_has_history);
    expect(alert).not.toHaveTextContent('Device has positions');
    expect(fetchStub.calls).toContainEqual({ url: '/api/devices/3', init: expect.objectContaining({ method: 'DELETE' }) });
    expect(screen.getByText('Camión 03')).toBeInTheDocument();
  });
});
