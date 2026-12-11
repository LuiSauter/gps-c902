import { screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { es } from '../i18n/es';
import { renderWithProviders } from '../test/render';
import { PushToggle } from './PushToggle';
import { recordFetch } from '../test/transport';

const ENDPOINT = 'https://push.example/sub/abc';

function installPushApis(sub: { endpoint: string; unsubscribe: () => Promise<boolean> } | null) {
  const registration = { pushManager: { getSubscription: vi.fn(async () => sub) } };
  Object.defineProperty(navigator, 'serviceWorker', {
    configurable: true,
    value: { getRegistration: vi.fn(async () => registration), register: vi.fn(), ready: Promise.resolve(registration) },
  });
  Object.defineProperty(window, 'PushManager', { configurable: true, value: class {} });
  Object.defineProperty(window, 'Notification', { configurable: true, value: { requestPermission: vi.fn(async () => 'granted') } });
}

describe('PushToggle', () => {
  beforeEach(() => resetClient());
  afterEach(() => {
    resetClient();
    for (const [obj, key] of [
      [navigator, 'serviceWorker'],
      [window, 'PushManager'],
      [window, 'Notification'],
    ] as const) {
      delete (obj as unknown as Record<string, unknown>)[key];
    }
  });

  it('turning push off sends DELETE /api/push/subscribe {endpoint} and unsubscribes the browser', async () => {
    const unsubscribe = vi.fn(async () => true);
    installPushApis({ endpoint: ENDPOINT, unsubscribe });
    const fetchStub = recordFetch(async () => new Response(null, { status: 204 }));
    setTransport(fetchStub.fetch);
    renderWithProviders(<PushToggle />);
    const button = await screen.findByRole('button', { name: es.push.disable });
    await waitFor(() => expect(button).toBeEnabled());
    await userEvent.click(button);
    expect(await screen.findByText(es.push.disabled)).toBeInTheDocument();
    expect(fetchStub.calls).toHaveLength(1);
    const { url, init } = fetchStub.calls[0]!;
    expect(url).toBe('/api/push/subscribe');
    expect(init.method).toBe('DELETE');
    expect(JSON.parse(String(init.body))).toEqual({ endpoint: ENDPOINT });
    expect(unsubscribe).toHaveBeenCalledTimes(1);
  });

  it('keeps the subscription and shows a Spanish error when the server refuses', async () => {
    const unsubscribe = vi.fn(async () => true);
    installPushApis({ endpoint: ENDPOINT, unsubscribe });
    setTransport(async () => new Response(JSON.stringify({ error: { code: 'unauthorized', message: 'Login required' } }), { status: 401 }));
    renderWithProviders(<PushToggle />);
    const button = await screen.findByRole('button', { name: es.push.disable });
    await waitFor(() => expect(button).toBeEnabled());
    await userEvent.click(button);
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(es.push.disableError);
    expect(alert).not.toHaveTextContent('Login required');
    expect(unsubscribe).not.toHaveBeenCalled();
    expect(screen.getByText(es.push.enabled)).toBeInTheDocument();
  });

  it('explains that push is not configured when the server answers 404', async () => {
    installPushApis(null);
    setTransport(async () => new Response(JSON.stringify({ error: { code: 'not_found', message: 'push notifications (no VAPID keys configured) not found' } }), { status: 404 }));
    renderWithProviders(<PushToggle />);
    const button = await screen.findByRole('button', { name: es.push.enable });
    await waitFor(() => expect(button).toBeEnabled());
    await userEvent.click(button);
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(es.push.notConfigured);
    expect(alert).not.toHaveTextContent('no VAPID keys configured');
  });

  it('turning push off still unsubscribes the browser when the server has push disabled (404)', async () => {
    const unsubscribe = vi.fn(async () => true);
    installPushApis({ endpoint: ENDPOINT, unsubscribe });
    setTransport(async () => new Response(JSON.stringify({ error: { code: 'not_found', message: 'not found' } }), { status: 404 }));
    renderWithProviders(<PushToggle />);
    const button = await screen.findByRole('button', { name: es.push.disable });
    await waitFor(() => expect(button).toBeEnabled());
    await userEvent.click(button);
    expect(await screen.findByText(es.push.disabled)).toBeInTheDocument();
    expect(unsubscribe).toHaveBeenCalledTimes(1);
  });
});
