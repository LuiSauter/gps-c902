import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import { es } from '../i18n/es';

type Listener = (event: unknown) => void;

function loadServiceWorker() {
  const listeners = new Map<string, Listener>();
  const showNotification = vi.fn(async () => undefined);
  const self = {
    addEventListener: (type: string, fn: Listener) => listeners.set(type, fn),
    registration: { showNotification },
    skipWaiting: vi.fn(),
    clients: { claim: vi.fn(), matchAll: vi.fn(async () => []), openWindow: vi.fn() },
  };
  const code = readFileSync(resolve(process.cwd(), 'public/sw.js'), 'utf8');
  new Function('self', code)(self);
  const push = (payload: unknown) => {
    const waits: Promise<unknown>[] = [];
    listeners.get('push')!({ data: { json: () => payload }, waitUntil: (p: Promise<unknown>) => waits.push(p) });
    return Promise.all(waits);
  };
  return { push, showNotification };
}

describe('service worker push', () => {
  it('shows the event type and the device name from {"event", "device_name"}', async () => {
    const { push, showNotification } = loadServiceWorker();
    await push({
      event: { id: 7, device_id: 3, time: '2026-12-11T15:00:00Z', type: 'sos', severity: 'critical' },
      device_name: 'Camión 03',
    });
    const [title, options] = showNotification.mock.calls[0] as unknown as [string, NotificationOptions & { data: { url: string } }];
    expect(title).toContain(es.events.types.sos);
    expect(options.body).toContain('Camión 03');
    expect(options.body).toContain('11/12/2026');
    expect(options.tag).toBe('event-7');
    expect(options.requireInteraction).toBe(true);
    expect(options.data.url).toBe('/vehicles/3');
  });

  it('falls back to the device id without a name', async () => {
    const { push, showNotification } = loadServiceWorker();
    await push({ event: { id: 8, device_id: 4, time: '2026-12-11T15:00:00Z', type: 'vibration', severity: 'warning' } });
    const [title, options] = showNotification.mock.calls[0] as unknown as [string, NotificationOptions];
    expect(title).toBe(es.events.types.vibration);
    expect(options.body).toContain('#4');
  });
});
