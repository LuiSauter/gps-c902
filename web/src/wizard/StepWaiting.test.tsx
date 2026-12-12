import { act, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { keys } from '../api/keys';
import { es } from '../i18n/es';
import { makeDevice, makePosition } from '../test/fixtures';
import { recordFetch } from '../test/transport';
import { w } from './strings';
import { json, renderWizard, seed, stored } from './testing';

vi.mock('./DoneMap', () => ({ DoneMap: () => <div>mapa</div> }));

const waiting = makeDevice({ id: 5, name: 'Moto', online: false, last_position: null, status: null, profile_applied_at: null });

beforeEach(() => {
  sessionStorage.clear();
  setTransport(recordFetch(() => json(200, waiting)).fetch);
  seed({ step: 4, name: 'Moto', deviceId: 5, installed: true, smsSent: [true, true] });
});
afterEach(() => {
  vi.useRealTimers();
  resetClient();
});

describe('StepWaiting', () => {
  it('moves to ¡Listo! by itself once the GPS is online with a position', async () => {
    const { qc } = renderWizard();
    expect(await screen.findByText(w.waiting.online)).toBeInTheDocument();
    await waitFor(() => expect(qc.isFetching()).toBe(0));
    expect(screen.getByText(w.waiting.smsSent).closest('li')).toHaveClass('done');
    expect(screen.getByText(w.waiting.online).closest('li')).not.toHaveClass('done');
    act(() => qc.setQueryData(keys.device(5), { ...waiting, online: true }));
    await waitFor(() => expect(screen.getByText(w.waiting.online).closest('li')).toHaveClass('done'));
    expect(screen.queryByText(w.done.title)).not.toBeInTheDocument();

    act(() => qc.setQueryData(keys.device(5), { ...waiting, online: true, last_position: makePosition({ device_id: 5 }) }));
    expect(await screen.findByText(w.done.title)).toBeInTheDocument();
    expect(screen.getByText('mapa')).toBeInTheDocument();
    expect(screen.getByText(es.vehicle.kmh(0))).toBeInTheDocument();
    expect(stored()).toMatchObject({ step: 5 });

    await userEvent.click(screen.getByRole('button', { name: w.done.another }));
    expect(screen.getByLabelText(w.vehicle.name)).toHaveValue('');
    expect(stored()?.deviceId ?? null).toBeNull();
  });

  it('shows the troubleshooting tips after 3 minutes and Reenviar SMS goes back to the SMS step', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    setTransport(recordFetch((url) => json(200, url.endsWith('/setup-sms') ? { phone: '+591', messages: ['A#', 'B#'] } : waiting)).fetch);
    renderWizard();
    await screen.findByText(w.waiting.online);
    expect(screen.queryByText(w.waiting.helpTitle)).not.toBeInTheDocument();
    act(() => vi.advanceTimersByTime(170_000));
    expect(screen.queryByText(w.waiting.helpTitle)).not.toBeInTheDocument();
    act(() => vi.advanceTimersByTime(15_000));
    expect(screen.getByText(w.waiting.helpTitle)).toBeInTheDocument();
    expect(screen.getByText(w.waiting.help[3]!)).toBeInTheDocument();
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole('button', { name: w.waiting.resend }));
    expect(screen.getByText(w.stepOf(4, 6))).toBeInTheDocument();
  });

  it('Terminar después leaves the vehicle registered and opens its page', async () => {
    renderWizard();
    await userEvent.click(await screen.findByRole('button', { name: w.waiting.later }));
    expect(screen.getByText('Detalle del vehículo')).toBeInTheDocument();
    expect(stored()).toBeNull();
  });
});
