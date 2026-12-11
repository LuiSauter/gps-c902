import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { es } from '../i18n/es';
import { makeCommand, makeDevice, makePosition } from '../test/fixtures';
import { renderWithProviders } from '../test/render';
import { EngineCutModal } from './EngineCutModal';
import { recordFetch } from '../test/transport';

afterEach(() => resetClient());

const device = makeDevice({
  id: 4,
  plate: '2045-KTB',
  last_position: makePosition({ device_id: 4, speed_kmh: 37, device_time: new Date().toISOString() }),
});

function json(status: number, body: unknown) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
}

describe('EngineCutModal', () => {
  it('shows the current speed and cannot submit until the confirmation text matches', async () => {
    const fetchStub = recordFetch(async () => json(202, makeCommand({ id: 10, type: 'engine_cut' })));
    setTransport(fetchStub.fetch);
    renderWithProviders(<EngineCutModal device={device} onClose={() => {}} />);
    expect(screen.getByText(es.commands.cutSpeed('37 km/h'))).toBeInTheDocument();
    const submit = screen.getByRole('button', { name: es.commands.cutSubmit });
    expect(submit).toBeDisabled();
    const input = screen.getByLabelText(es.commands.cutInputLabel);
    await userEvent.type(input, '2045-KT');
    expect(submit).toBeDisabled();
    await userEvent.click(submit);
    expect(fetchStub.calls).toHaveLength(0);
    await userEvent.clear(input);
    await userEvent.type(input, 'cortar');
    expect(submit).toBeEnabled();
    await userEvent.clear(input);
    await userEvent.type(input, '2045-ktb');
    expect(submit).toBeEnabled();
  });

  it('sends engine_cut with {"confirm": true} and closes on success', async () => {
    const fetchStub = recordFetch(async () => json(202, makeCommand({ id: 10, type: 'engine_cut' })));
    setTransport(fetchStub.fetch);
    const onClose = vi.fn();
    renderWithProviders(<EngineCutModal device={device} onClose={onClose} />);
    await userEvent.type(screen.getByLabelText(es.commands.cutInputLabel), 'CORTAR');
    await userEvent.click(screen.getByRole('button', { name: es.commands.cutSubmit }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    const { url, init } = fetchStub.calls[0]!;
    expect(url).toBe('/api/devices/4/commands');
    expect(init.method).toBe('POST');
    expect(JSON.parse(String(init.body))).toEqual({ type: 'engine_cut', params: { confirm: true } });
  });

  it('shows speed and limit from the 409 speed_too_high details and stays open', async () => {
    setTransport(async () =>
      json(409, { error: { code: 'speed_too_high', message: 'Speed above limit', details: { speed_kmh: 37, limit_kmh: 20 } } }),
    );
    const onClose = vi.fn();
    renderWithProviders(<EngineCutModal device={device} maxSpeedKmh={25} onClose={onClose} />);
    await userEvent.type(screen.getByLabelText(es.commands.cutInputLabel), 'CORTAR');
    await userEvent.click(screen.getByRole('button', { name: es.commands.cutSubmit }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(es.errors.speed_too_high(37, 20));
    expect(alert).toHaveTextContent('37 km/h');
    expect(alert).toHaveTextContent('20 km/h');
    expect(alert).not.toHaveTextContent('Speed above limit');
    expect(onClose).not.toHaveBeenCalled();
  });

  it('falls back to the settings limit when speed_too_high has no details', async () => {
    setTransport(async () => json(409, { error: { code: 'speed_too_high', message: 'Speed above limit' } }));
    renderWithProviders(<EngineCutModal device={device} maxSpeedKmh={20} onClose={() => {}} />);
    await userEvent.type(screen.getByLabelText(es.commands.cutInputLabel), 'CORTAR');
    await userEvent.click(screen.getByRole('button', { name: es.commands.cutSubmit }));
    expect(await screen.findByRole('alert')).toHaveTextContent(es.errors.speed_too_high(undefined, 20));
  });

  it('shows the confirmation message on 422 confirmation_required and stays open', async () => {
    setTransport(async () => json(422, { error: { code: 'confirmation_required', message: 'confirm required' } }));
    const onClose = vi.fn();
    renderWithProviders(<EngineCutModal device={device} onClose={onClose} />);
    await userEvent.type(screen.getByLabelText(es.commands.cutInputLabel), 'CORTAR');
    await userEvent.click(screen.getByRole('button', { name: es.commands.cutSubmit }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(es.errors.confirmation_required);
    expect(alert).not.toHaveTextContent('confirm required');
    expect(onClose).not.toHaveBeenCalled();
  });
});
