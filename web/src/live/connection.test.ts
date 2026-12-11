import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { LiveConnection, backoffDelay, parseLiveMessage, type SocketLike } from './connection';

class FakeSocket implements SocketLike {
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  closed = false;
  close() {
    this.closed = true;
    this.onclose?.();
  }
}

describe('backoffDelay', () => {
  it('doubles from 1 s and caps at 30 s', () => {
    expect([0, 1, 2, 3, 4, 5, 10].map((n) => backoffDelay(n, () => 0))).toEqual([1000, 2000, 4000, 8000, 16000, 30000, 30000]);
    expect(backoffDelay(0, () => 0.999)).toBeLessThan(1500);
  });
});

describe('parseLiveMessage', () => {
  it('accepts device_updated, device_deleted and resync (which has no data)', () => {
    expect(parseLiveMessage('{"type":"device_updated","data":{"id":1}}')).toEqual({ type: 'device_updated', data: { id: 1 } });
    expect(parseLiveMessage('{"type":"device_deleted","data":{"device_id":3}}')).toEqual({ type: 'device_deleted', data: { device_id: 3 } });
    expect(parseLiveMessage('{"type":"resync"}')).toEqual({ type: 'resync' });
    expect(parseLiveMessage('{"type":"position"}')).toBeNull();
  });
});

describe('LiveConnection', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('parses messages, reconnects with backoff and signals reconnects', () => {
    const sockets: FakeSocket[] = [];
    const onMessage = vi.fn();
    const onReconnect = vi.fn();
    const states: string[] = [];
    const conn = new LiveConnection({
      createSocket: () => {
        const s = new FakeSocket();
        sockets.push(s);
        return s;
      },
      onMessage,
      onReconnect,
      onState: (s) => states.push(s),
      random: () => 0,
    });
    conn.start();
    sockets[0]!.onopen?.();
    sockets[0]!.onmessage?.({ data: '{"type":"device","data":{"device_id":1,"online":true,"last_seen_at":"x"}}' });
    sockets[0]!.onmessage?.({ data: 'garbage' });
    sockets[0]!.onmessage?.({ data: '{"type":"unknown","data":{}}' });
    expect(onMessage).toHaveBeenCalledTimes(1);
    expect(onReconnect).not.toHaveBeenCalled();

    sockets[0]!.onclose?.();
    expect(sockets).toHaveLength(1);
    vi.advanceTimersByTime(999);
    expect(sockets).toHaveLength(1);
    vi.advanceTimersByTime(1);
    expect(sockets).toHaveLength(2);
    sockets[1]!.onclose?.();
    vi.advanceTimersByTime(2000);
    expect(sockets).toHaveLength(3);
    sockets[2]!.onopen?.();
    expect(onReconnect).toHaveBeenCalledTimes(1);
    expect(states).toEqual(['connecting', 'open', 'closed', 'connecting', 'closed', 'connecting', 'open']);

    conn.stop();
    expect(sockets[2]!.closed).toBe(true);
    vi.advanceTimersByTime(60_000);
    expect(sockets).toHaveLength(3);
  });
});
