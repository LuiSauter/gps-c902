import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { es } from '../i18n/es';
import { renderWithProviders } from '../test/render';
import { bodyOf, recordFetch } from '../test/transport';
import { LoginPage } from './LoginPage';

afterEach(() => resetClient());

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });

describe('LoginPage', () => {
  it('logs in with the email (trimmed) and the password', async () => {
    const fetchStub = recordFetch(async () => json(200, { id: 1, email: 'ana@example.com', role: 'operator', created_at: '2026-12-01T00:00:00Z' }));
    setTransport(fetchStub.fetch);
    renderWithProviders(<LoginPage />, { route: '/login' });
    const email = screen.getByLabelText(es.login.email);
    expect(email).toHaveAttribute('type', 'email');
    await userEvent.type(email, '  ana@example.com ');
    await userEvent.type(screen.getByLabelText(es.login.password), 'clave segura');
    await userEvent.click(screen.getByRole('button', { name: es.login.submit }));
    await waitFor(() => expect(fetchStub.calls).toHaveLength(1));
    expect(fetchStub.calls[0]!.url).toBe('/api/auth/login');
    expect(bodyOf(fetchStub.calls[0])).toEqual({ email: 'ana@example.com', password: 'clave segura' });
  });

  it('shows the Spanish message for wrong credentials and no demo hint', async () => {
    setTransport(async () => json(401, { error: { code: 'invalid_credentials', message: 'wrong e-mail or password' } }));
    renderWithProviders(<LoginPage />, { route: '/login' });
    await userEvent.type(screen.getByLabelText(es.login.email), 'ana@example.com');
    await userEvent.type(screen.getByLabelText(es.login.password), 'mala');
    await userEvent.click(screen.getByRole('button', { name: es.login.submit }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(es.login.invalid);
    expect(alert).not.toHaveTextContent('wrong');
    expect(screen.queryByText(/demo/i)).not.toBeInTheDocument();
  });
});
