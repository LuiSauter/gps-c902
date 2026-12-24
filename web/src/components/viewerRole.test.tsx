import { screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { es } from '../i18n/es';
import { makeDevice, makeEvent, operatorUser, viewerUser } from '../test/fixtures';
import { renderWithProviders } from '../test/render';
import { CommandPanel } from './CommandPanel';
import { EventsTable } from './EventsTable';
import { NavLinks } from './Layout';
import { ProfileEditor } from './ProfileEditor';

afterEach(() => resetClient());

describe('viewer role', () => {
  setTransport(async () => new Response('[]', { status: 200, headers: { 'Content-Type': 'application/json' } }));
  const device = makeDevice();

  it('hides command buttons for viewers and shows them for operators', () => {
    const { unmount } = renderWithProviders(<CommandPanel device={device} />, { user: viewerUser });
    expect(screen.queryByRole('button', { name: es.commands.engineCut })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: es.commands.engineRestore })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: es.commands.rawSend })).not.toBeInTheDocument();
    expect(screen.getByText(es.app.readOnly)).toBeInTheDocument();
    unmount();
    renderWithProviders(<CommandPanel device={device} />, { user: operatorUser });
    expect(screen.getByRole('button', { name: es.commands.engineCut })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: es.commands.rawSend })).toBeInTheDocument();
  });

  it('makes the profile editor read only for viewers', () => {
    renderWithProviders(<ProfileEditor device={device} />, { user: viewerUser });
    expect(screen.queryByRole('button', { name: es.app.save })).not.toBeInTheDocument();
    expect(screen.getByLabelText(es.profile.timerOn)).toBeDisabled();
    expect(screen.getByLabelText(es.profile.iccidReport)).toBeDisabled();
  });

  it('hides the acknowledge button for viewers', () => {
    const events = [makeEvent({ id: 1 })];
    const { unmount } = renderWithProviders(<EventsTable events={events} devices={[device]} />, { user: viewerUser });
    expect(screen.queryByRole('button', { name: es.events.acknowledge })).not.toBeInTheDocument();
    unmount();
    renderWithProviders(<EventsTable events={events} devices={[device]} />, { user: operatorUser });
    expect(screen.getByRole('button', { name: es.events.acknowledge })).toBeInTheDocument();
  });

  it('hides admin navigation for viewers', () => {
    const { unmount } = renderWithProviders(<NavLinks />, { user: viewerUser });
    expect(screen.queryByRole('link', { name: es.nav.devices })).not.toBeInTheDocument();
    expect(screen.queryByRole('link', { name: es.nav.users })).not.toBeInTheDocument();
    expect(screen.getByRole('link', { name: es.nav.map })).toBeInTheDocument();
    unmount();
    renderWithProviders(<NavLinks />, { user: operatorUser });
    expect(screen.getByRole('link', { name: es.nav.devices })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: es.nav.users })).toBeInTheDocument();
  });
});
