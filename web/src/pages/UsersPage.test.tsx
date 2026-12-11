import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { es } from '../i18n/es';
import { operatorUser } from '../test/fixtures';
import { renderWithProviders } from '../test/render';
import { bodyOf, recordFetch } from '../test/transport';
import { UsersPage } from './UsersPage';

afterEach(() => resetClient());

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

describe('UsersPage', () => {
  it('lists users by email and creates one with {"email", "password", "role"}', async () => {
    const fetchStub = recordFetch(async (_url, init) =>
      init.method === 'POST'
        ? json(201, { id: 5, email: 'beto@example.com', role: 'viewer', created_at: '2026-12-02T00:00:00Z' })
        : json(200, [operatorUser]),
    );
    setTransport(fetchStub.fetch);
    renderWithProviders(<UsersPage />);
    const table = await screen.findByRole('table');
    expect(within(table).getByText(operatorUser.email, { exact: false })).toBeInTheDocument();
    expect(within(table).getByRole('columnheader', { name: es.users.email })).toBeInTheDocument();

    const email = screen.getByLabelText(es.users.email);
    expect(email).toHaveAttribute('type', 'email');
    await userEvent.type(email, ' Beto@Example.com ');
    await userEvent.type(screen.getByLabelText(es.users.password), '12345678');
    await userEvent.click(screen.getByRole('button', { name: es.app.create }));
    await waitFor(() => expect(fetchStub.calls.some((c) => c.init.method === 'POST')).toBe(true));
    const post = fetchStub.calls.find((c) => c.init.method === 'POST');
    expect(post?.url).toBe('/api/users');
    expect(bodyOf(post)).toEqual({ email: 'Beto@Example.com', password: '12345678', role: 'viewer' });
  });

  it('explains in Spanish that the email is taken (409 email_taken)', async () => {
    setTransport(async (_url, init) =>
      init.method === 'POST'
        ? json(409, { error: { code: 'email_taken', message: 'a user with this e-mail already exists' } })
        : json(200, [operatorUser]),
    );
    renderWithProviders(<UsersPage />);
    await screen.findByRole('table');
    await userEvent.type(screen.getByLabelText(es.users.email), 'admin@example.com');
    await userEvent.type(screen.getByLabelText(es.users.password), '12345678');
    await userEvent.click(screen.getByRole('button', { name: es.app.create }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(es.errors.email_taken);
    expect(alert).not.toHaveTextContent('already exists');
  });
});
