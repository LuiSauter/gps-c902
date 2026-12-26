import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { keys } from '../api/keys';
import type { Device, LiveMessage } from '../api/types';
import { makeDevice, makePosition } from '../test/fixtures';
import type { SocketLike } from './connection';
import { LiveProvider, useLive, useLiveMessages } from './LiveProvider';
import { createLiveMessages } from './messages';

const sockets = vi.hoisted(() => [] as SocketLike[]);
vi.mock('./source', () => ({
  createLiveSocket: () => {
    const s: SocketLike = { onopen: null, onclose: null, onerror: null, onmessage: null, close: () => {} };
    sockets.push(s);
    return s;
  },
}));

afterEach(() => {
  sockets.length = 0;
});

const send = (msg: LiveMessage) => act(() => sockets[sockets.length - 1]!.onmessage!({ data: JSON.stringify(msg) }));
const position = (secs: number) =>
  ({ type: 'position', data: makePosition({ device_id: 1, device_time: `2026-12-24T15:00:0${secs}Z` }) }) as const;

describe('live message subscription (live-playback L5.1)', () => {
  it('the bus delivers every published message to each subscriber until it unsubscribes', () => {
    const bus = createLiveMessages();
    const a: LiveMessage[] = [];
    const b: LiveMessage[] = [];
    const offA = bus.subscribe((m) => a.push(m));
    bus.subscribe((m) => b.push(m));
    bus.publish(position(1));
    offA();
    bus.publish(position(2));
    expect(a).toEqual([position(1)]);
    expect(b).toEqual([position(1), position(2)]);
  });

  it('LiveProvider hands every message, in order, to subscribers and still updates the cache and state', () => {
    const qc = new QueryClient();
    qc.setQueryData<Device[]>(keys.devices, [makeDevice({ id: 1 })]);
    const got: LiveMessage[] = [];
    function Probe() {
      useLiveMessages((m) => got.push(m));
      return <p>{useLive().state}</p>;
    }
    const { unmount } = render(
      <QueryClientProvider client={qc}>
        <LiveProvider>
          <Probe />
        </LiveProvider>
      </QueryClientProvider>,
    );
    act(() => sockets[0]!.onopen!());
    expect(screen.getByText('open')).toBeInTheDocument();

    // A burst of three positions before any render.
    act(() => {
      for (const s of [1, 2, 3]) sockets[0]!.onmessage!({ data: JSON.stringify(position(s)) });
    });
    send({ type: 'device', data: { device_id: 1, online: false, last_seen_at: '2026-12-24T15:00:03Z' } });

    expect(got.map((m) => m.type)).toEqual(['position', 'position', 'position', 'device']);
    expect(got.slice(0, 3)).toEqual([position(1), position(2), position(3)]);
    const d = qc.getQueryData<Device[]>(keys.devices)![0]!;
    expect(d.last_position!.device_time).toBe('2026-12-24T15:00:03Z');
    expect(d.online).toBe(false);

    unmount();
    expect(got).toHaveLength(4);
  });
});
