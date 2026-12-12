import { screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { viewerUser } from '../test/fixtures';
import { recordFetch } from '../test/transport';
import { w } from './strings';
import { json, renderWizard, seed, stored } from './testing';

vi.mock('./DoneMap', () => ({ DoneMap: () => null }));

beforeEach(() => {
  sessionStorage.clear();
  setTransport(recordFetch(() => json(200, [])).fetch);
});
afterEach(() => resetClient());

const next = () => screen.getByRole('button', { name: w.next });

describe('WizardPage', () => {
  it('starts at step 1 with Next disabled and the reason shown until the name is written', async () => {
    renderWizard();
    expect(screen.getByText(w.stepOf(1, 6))).toBeInTheDocument();
    expect(next()).toBeDisabled();
    expect(screen.getByText(w.vehicle.needName)).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText(w.vehicle.name), 'Camión 12');
    expect(next()).toBeEnabled();
    expect(screen.queryByText(w.vehicle.needName)).not.toBeInTheDocument();
    await userEvent.click(next());
    expect(screen.getByText(w.stepOf(2, 6))).toBeInTheDocument();
    expect(stored()).toMatchObject({ step: 1, name: 'Camión 12' });
  });

  it('resumes from sessionStorage after a reload and goes back with Atrás', async () => {
    seed({ step: 1, name: 'Moto', imei: '86012' });
    renderWizard();
    expect(screen.getByText(w.stepOf(2, 6))).toBeInTheDocument();
    expect(screen.getByLabelText(w.gps.imei)).toHaveValue('86012');
    await userEvent.click(screen.getByRole('button', { name: w.back }));
    expect(screen.getByLabelText(w.vehicle.name)).toHaveValue('Moto');
  });

  it('keeps Next disabled on the install step until the GPS is confirmed', async () => {
    seed({ step: 2, name: 'Moto', deviceId: 5 });
    renderWizard();
    expect(screen.getByText('Rojo')).toBeInTheDocument();
    expect(screen.getByText(w.install.simFirst)).toBeInTheDocument();
    expect(next()).toBeDisabled();
    expect(screen.getByText(w.install.needConfirm)).toBeInTheDocument();
    await userEvent.click(screen.getByLabelText(w.install.confirm));
    expect(next()).toBeEnabled();
  });

  it('asks before cancelling and clears the stored progress', async () => {
    seed({ step: 1, name: 'Moto' });
    renderWizard();
    await userEvent.click(screen.getByRole('button', { name: w.cancel }));
    await userEvent.click(screen.getByRole('button', { name: w.cancelNo }));
    expect(stored()).toMatchObject({ name: 'Moto' });
    await userEvent.click(screen.getByRole('button', { name: w.cancel }));
    await userEvent.click(screen.getByRole('button', { name: w.cancelYes }));
    expect(screen.getByText('Inicio')).toBeInTheDocument();
    expect(stored()).toBeNull();
  });

  it('sends viewers back to the map', () => {
    renderWizard({ user: viewerUser });
    expect(screen.getByText('Inicio')).toBeInTheDocument();
    expect(screen.queryByText(w.title)).not.toBeInTheDocument();
  });
});
