import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { makeDevice } from '../test/fixtures';
import { bodyOf, recordFetch } from '../test/transport';
import { w } from './strings';
import { json, renderWizard, seed, stored } from './testing';

vi.mock('./DoneMap', () => ({ DoneMap: () => null }));

const device = makeDevice({ id: 5, online: false, last_position: null });
const sms = { phone: '+59170000000', messages: ['APN,internet.tigo.bo,,#', 'SERVER,0,190.1.2.3,5023,0#'] };
const settings = { engine_cut_max_speed_kmh: 20, apn: '', server_domain: '190.1.2.3', server_port: 5023 };

beforeEach(() => sessionStorage.clear());
afterEach(() => resetClient());

const next = () => screen.getByRole('button', { name: w.next });

describe('StepSms', () => {
  it('shows each SMS with its exact text, a copy button and an sms: link; Next needs both sent', async () => {
    setTransport(recordFetch((url) => json(200, url.endsWith('/setup-sms') ? sms : device)).fetch);
    seed({ step: 3, name: 'Moto', deviceId: 5 });
    renderWizard();
    expect(await screen.findByText(sms.messages[0]!)).toBeInTheDocument();
    expect(screen.getByText(sms.messages[1]!)).toBeInTheDocument();
    expect(screen.getAllByRole('button', { name: w.sms.copy })).toHaveLength(2);
    const links = screen.getAllByRole('link', { name: w.sms.open });
    expect(links[0]).toHaveAttribute('href', `sms:+59170000000?&body=${encodeURIComponent(sms.messages[0]!)}`);
    expect(links[1]).toHaveAttribute('href', `sms:+59170000000?&body=${encodeURIComponent(sms.messages[1]!)}`);

    expect(next()).toBeDisabled();
    expect(screen.getByText(w.sms.needSent)).toBeInTheDocument();
    const sent = screen.getAllByLabelText(w.sms.sent);
    await userEvent.click(sent[0]!);
    expect(next()).toBeDisabled();
    await userEvent.click(sent[1]!);
    expect(next()).toBeEnabled();
    expect(stored()).toMatchObject({ smsSent: [true, true] });
  });

  it('asks for the missing APN, saves it in the settings and then shows the SMS', async () => {
    let apn = '';
    const t = recordFetch((url, init) => {
      if (url === '/api/settings') {
        apn = (bodyOf({ url, init }) as { apn: string }).apn;
        return json(200, { ...settings, apn });
      }
      if (url.endsWith('/setup-sms')) {
        return apn
          ? json(200, sms)
          : json(422, { error: { code: 'validation_failed', message: 'apn missing', details: { field: 'apn' } } });
      }
      return json(200, device);
    });
    setTransport(t.fetch);
    seed({ step: 3, name: 'Moto', deviceId: 5 });
    renderWizard();
    expect(await screen.findByText(w.sms.apnHint)).toBeInTheDocument();
    expect(screen.getByText(w.sms.apnMissing)).toBeInTheDocument();
    expect(next()).toBeDisabled();
    await userEvent.type(screen.getByLabelText(w.sms.apn), 'internet.tigo.bo');
    await userEvent.click(screen.getByRole('button', { name: w.sms.saveApn }));
    expect(await screen.findByText(sms.messages[0]!)).toBeInTheDocument();
    const patch = t.calls.find((c) => c.init.method === 'PATCH');
    expect(patch?.url).toBe('/api/settings');
    expect(bodyOf(patch)).toEqual({ apn: 'internet.tigo.bo' });
  });
});
