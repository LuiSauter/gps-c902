import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { es } from '../i18n/es';
import { makeDevice } from '../test/fixtures';
import { renderWithProviders } from '../test/render';
import { ProfileEditor } from './ProfileEditor';

afterEach(() => resetClient());

describe('ProfileEditor', () => {
  it('shows range errors and does not save invalid intervals', async () => {
    const fetchMock = vi.fn(async () => new Response('{}', { status: 200 }));
    setTransport(fetchMock);
    renderWithProviders(<ProfileEditor device={makeDevice()} />);
    const on = screen.getByLabelText(es.profile.timerOn);
    await userEvent.clear(on);
    await userEvent.type(on, '61');
    expect(screen.getByText(es.profile.errors.timerOn)).toBeInTheDocument();
    const off = screen.getByLabelText(es.profile.timerOff);
    await userEvent.clear(off);
    await userEvent.type(off, '4');
    expect(screen.getByText(es.profile.errors.timerOff)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: es.app.save }));
    expect(fetchMock).not.toHaveBeenCalled();
    expect(screen.getByText(es.profile.invalid)).toBeInTheDocument();
  });

  it('PATCHes the whole profile when valid', async () => {
    const device = makeDevice({ id: 3 });
    const fetchMock = vi.fn(
      async () => new Response(JSON.stringify({ ...device, profile_applied_at: null }), { status: 200, headers: { 'Content-Type': 'application/json' } }),
    );
    setTransport(fetchMock);
    renderWithProviders(<ProfileEditor device={device} />);
    const on = screen.getByLabelText(es.profile.timerOn);
    await userEvent.clear(on);
    await userEvent.type(on, '60');
    const speed = screen.getByLabelText(es.profile.overspeed);
    await userEvent.clear(speed);
    await userEvent.click(screen.getByRole('button', { name: es.app.save }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe('/api/devices/3');
    expect(init.method).toBe('PATCH');
    const body = JSON.parse(String(init.body)) as { profile: Record<string, unknown> };
    expect(body.profile).toMatchObject({ timer_acc_on_secs: 60, timer_acc_off_secs: 300, overspeed_kmh: null });
  });
});
