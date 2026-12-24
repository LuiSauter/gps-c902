import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { es } from '../i18n/es';
import { makeCommand, makeDevice } from '../test/fixtures';
import { renderWithProviders } from '../test/render';
import { bodyOf, recordFetch } from '../test/transport';
import { CommandPanel } from './CommandPanel';

afterEach(() => {
  resetClient();
  vi.unstubAllGlobals();
});

function json(status: number, body: unknown) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
}

const device = makeDevice({ id: 5, plate: '2045-KTB' });

describe('CommandPanel', () => {
  it('asks before restoring and sends engine_restore with {"confirm": true}', async () => {
    const fetchStub = recordFetch(async () => json(202, makeCommand({ id: 11, type: 'engine_restore' })));
    setTransport(fetchStub.fetch);
    const confirm = vi.fn(() => false);
    vi.stubGlobal('confirm', confirm);
    renderWithProviders(<CommandPanel device={device} />);
    await userEvent.click(screen.getByRole('button', { name: es.commands.engineRestore }));
    expect(confirm).toHaveBeenCalledWith(es.commands.restoreConfirm);
    expect(fetchStub.calls).toHaveLength(0);

    confirm.mockReturnValue(true);
    await userEvent.click(screen.getByRole('button', { name: es.commands.engineRestore }));
    await waitFor(() => expect(fetchStub.calls).toHaveLength(1));
    expect(fetchStub.calls[0]!.url).toBe('/api/devices/5/commands');
    expect(bodyOf(fetchStub.calls[0])).toEqual({ type: 'engine_restore', params: { confirm: true } });
  });

  it('opens the typed confirmation for the engine cut without sending anything', async () => {
    const fetchStub = recordFetch(async () => json(202, makeCommand({ id: 12, type: 'engine_cut' })));
    setTransport(fetchStub.fetch);
    renderWithProviders(<CommandPanel device={device} />);
    await userEvent.click(screen.getByRole('button', { name: es.commands.engineCut }));
    expect(screen.getByLabelText(es.commands.cutInputLabel)).toBeInTheDocument();
    expect(fetchStub.calls).toHaveLength(0);
  });

  it('shows device_offline when a restore is refused for an offline device', async () => {
    setTransport(async () => json(409, { error: { code: 'device_offline', message: 'device is offline' } }));
    vi.stubGlobal('confirm', () => true);
    renderWithProviders(<CommandPanel device={makeDevice({ id: 5, online: false })} />);
    expect(screen.getByText(es.commands.offlineNote)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: es.commands.engineRestore }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(es.errors.device_offline);
    expect(alert).not.toHaveTextContent('device is offline');
  });

  it('shows the server refusal of a vehicle-control text under the raw field and keeps the text', async () => {
    const fetchStub = recordFetch(async () =>
      json(422, { error: { code: 'validation_failed', message: 'use engine_cut', details: { field: 'text' } } }),
    );
    setTransport(fetchStub.fetch);
    renderWithProviders(<CommandPanel device={device} />);
    const input = screen.getByLabelText(es.commands.raw);
    await userEvent.type(input, 'RELAY,1#');
    await userEvent.click(screen.getByRole('button', { name: es.commands.rawSend }));
    await waitFor(() => expect(fetchStub.calls).toHaveLength(1));
    expect(bodyOf(fetchStub.calls[0])).toEqual({ type: 'raw', params: { text: 'RELAY,1#' } });
    const form = input.closest('form')!;
    const alert = await within(form).findByRole('alert');
    expect(alert).toHaveTextContent(es.commands.rawVehicleControl);
    expect(alert).not.toHaveTextContent('use engine_cut');
    expect(input).toHaveValue('RELAY,1#');
    expect(screen.getAllByRole('alert')).toHaveLength(1);
  });

  it('still sends other raw texts and clears the field', async () => {
    const fetchStub = recordFetch(async () => json(202, makeCommand({ id: 13, type: 'raw', text: 'PARAM#' })));
    setTransport(fetchStub.fetch);
    renderWithProviders(<CommandPanel device={device} />);
    const input = screen.getByLabelText(es.commands.raw);
    await userEvent.type(input, '  PARAM#  ');
    await userEvent.click(screen.getByRole('button', { name: es.commands.rawSend }));
    await waitFor(() => expect(fetchStub.calls).toHaveLength(1));
    expect(bodyOf(fetchStub.calls[0])).toEqual({ type: 'raw', params: { text: 'PARAM#' } });
    await waitFor(() => expect(input).toHaveValue(''));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });
});
