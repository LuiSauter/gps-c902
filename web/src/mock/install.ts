// Wires the in-browser fake server into the API client and the live stream (mock mode only).
import { setTransport } from '../api/client';
import type { SocketLike } from '../live/connection';
import { setSocketFactory } from '../live/source';
import { MockServer, type MockResponse } from './server';

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function toResponse(res: MockResponse): Response {
  if (res.status === 204) return new Response(null, { status: 204 });
  if (res.text !== undefined) return new Response(res.text, { status: res.status, headers: res.headers });
  return new Response(JSON.stringify(res.body ?? null), {
    status: res.status,
    headers: { 'Content-Type': 'application/json', ...res.headers },
  });
}

class MockSocket implements SocketLike {
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  private unsubscribe: (() => void) | null = null;
  private closed = false;

  constructor(server: MockServer) {
    setTimeout(() => {
      if (this.closed) return;
      if (!server.isAuthenticated()) {
        // like a failed upgrade without a session cookie
        this.onclose?.();
        return;
      }
      this.unsubscribe = server.subscribe((m) => this.onmessage?.({ data: JSON.stringify(m) }));
      this.onopen?.();
    }, 150);
  }

  close(): void {
    this.closed = true;
    this.unsubscribe?.();
    this.unsubscribe = null;
    this.onclose?.();
  }
}

export function installMock(): MockServer {
  const server = new MockServer({ seed: Date.now() % 100_000, storage: window.localStorage });
  server.startSimulation();
  setTransport(async (input, init) => {
    await sleep(60 + Math.random() * 120);
    const body = typeof init.body === 'string' && init.body ? (JSON.parse(init.body) as unknown) : undefined;
    return toResponse(await server.handle({ method: init.method ?? 'GET', url: input, body }));
  });
  setSocketFactory(() => new MockSocket(server));
  return server;
}
