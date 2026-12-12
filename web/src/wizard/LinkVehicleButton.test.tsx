import { screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { DevicesPage } from '../pages/DevicesPage';
import { viewerUser } from '../test/fixtures';
import { renderWithProviders } from '../test/render';
import { recordFetch } from '../test/transport';
import { LinkVehicleButton } from './LinkVehicleButton';
import { w } from './strings';
import { json } from './testing';

afterEach(() => resetClient());

describe('LinkVehicleButton', () => {
  it('links operators to the wizard from the Vehicles page', async () => {
    setTransport(recordFetch(() => json(200, [])).fetch);
    renderWithProviders(<DevicesPage />);
    expect(await screen.findByRole('link', { name: w.linkButton })).toHaveAttribute('href', '/vehicles/link');
  });

  it('is hidden for viewers', () => {
    renderWithProviders(<LinkVehicleButton />, { user: viewerUser });
    expect(screen.queryByRole('link', { name: w.linkButton })).not.toBeInTheDocument();
  });
});
