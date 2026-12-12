import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { es } from '../i18n/es';
import { makeDevice } from '../test/fixtures';
import { bodyOf, recordFetch } from '../test/transport';
import { w } from './strings';
import { json, renderWizard, seed, stored } from './testing';

vi.mock('./DoneMap', () => ({ DoneMap: () => null }));

const other = makeDevice({ id: 9, name: 'Camión 09', imei: '860000000000009' });
let created = makeDevice({ id: 5, name: 'Moto', imei: '860000000000123' });

function transport() {
  let exists = false;
  const t = recordFetch((url, init) => {
    if (init.method === 'POST') {
      exists = true;
      return json(201, created);
    }
    if (init.method === 'PATCH') return json(200, created);
    if (url === '/api/devices') return json(200, exists ? [other, created] : [other]);
    return json(200, created);
  });
  setTransport(t.fetch);
  return t;
}

beforeEach(() => {
  sessionStorage.clear();
  created = makeDevice({ id: 5, name: 'Moto', imei: '860000000000123' });
});
afterEach(() => resetClient());

const next = () => screen.getByRole('button', { name: w.next });
const writes = (t: ReturnType<typeof transport>) => t.calls.filter((c) => c.init.method && c.init.method !== 'GET');

async function fillValid() {
  await userEvent.click(screen.getByRole('button', { name: 'Entel' }));
  await userEvent.type(screen.getByLabelText(w.gps.phone), '70000000');
}

describe('StepGps', () => {
  it('keeps only digits, counts them and blocks Next until 15', async () => {
    transport();
    seed({ step: 1, name: 'Moto' });
    renderWizard();
    await fillValid();
    const imei = screen.getByLabelText(w.gps.imei);
    await userEvent.type(imei, '86a0-12');
    expect(imei).toHaveValue('86012');
    expect(screen.getByText(w.gps.imeiCount(5))).toBeInTheDocument();
    expect(next()).toBeDisabled();
    expect(screen.getByText(w.gps.needImei)).toBeInTheDocument();
    await userEvent.type(imei, '00000000123');
    expect(screen.getByText(w.gps.imeiCount(15))).toBeInTheDocument();
    expect(next()).toBeEnabled();
  });

  it('warns about an IMEI that another vehicle already uses, with a link to it', async () => {
    transport();
    seed({ step: 1, name: 'Moto', simPhone: '+59170000000', operator: 'Entel' });
    renderWizard();
    await userEvent.type(screen.getByLabelText(w.gps.imei), other.imei);
    expect(await screen.findAllByText(w.gps.duplicate('Camión 09'))).not.toHaveLength(0);
    expect(screen.getByRole('link', { name: w.gps.seeVehicle })).toHaveAttribute('href', '/vehicles/9');
    expect(next()).toBeDisabled();
  });

  it('adds the +591 prefix to a local number', async () => {
    transport();
    seed({ step: 1, name: 'Moto' });
    renderWizard();
    await userEvent.type(screen.getByLabelText(w.gps.phone), '70000000');
    await userEvent.click(screen.getByRole('button', { name: w.gps.addPrefix }));
    expect(screen.getByLabelText(w.gps.phone)).toHaveValue('+59170000000');
  });

  it('creates the device once with POST, then PATCHes it after a reload', async () => {
    const t = transport();
    seed({ step: 1, name: 'Moto', plate: '123-ABC', imei: created.imei, simPhone: '+59170000000', operator: 'Tigo' });
    const first = renderWizard();
    await userEvent.click(next());
    await screen.findByText(w.install.simFirst);
    expect(writes(t)).toHaveLength(1);
    expect(writes(t)[0]).toMatchObject({ url: '/api/devices', init: { method: 'POST' } });
    expect(bodyOf(writes(t)[0])).toEqual({
      imei: created.imei,
      name: 'Moto',
      plate: '123-ABC',
      sim_phone: '+59170000000',
      operator: 'Tigo',
      notes: '',
    });
    expect(stored()).toMatchObject({ step: 2, deviceId: 5 });
    first.unmount();

    seed({ ...stored(), step: 1 });
    renderWizard();
    await userEvent.click(next());
    await screen.findByText(w.install.simFirst);
    expect(writes(t)).toHaveLength(2);
    expect(writes(t)[1]).toMatchObject({ url: '/api/devices/5', init: { method: 'PATCH' } });
  });

  it('shows API errors in Spanish and stays on the step', async () => {
    const t = recordFetch((url, init) =>
      init.method === 'POST'
        ? json(409, { error: { code: 'imei_taken', message: 'IMEI already registered' } })
        : json(200, url === '/api/devices' ? [] : created),
    );
    setTransport(t.fetch);
    seed({ step: 1, name: 'Moto', imei: created.imei, simPhone: '+59170000000', operator: 'Viva' });
    renderWizard();
    await userEvent.click(next());
    expect(await screen.findByRole('alert')).toHaveTextContent(es.errors.imei_taken);
    expect(screen.getByText(w.stepOf(2, 6))).toBeInTheDocument();
    expect(stored()).toMatchObject({ deviceId: null });
  });
});
