// Live stream client for GET /api/ws: reconnect with exponential backoff, signal reconnects
// so the app can invalidate/refetch lists (docs/api.md). `resync` messages are delivered as
// messages; the reducer refetches everything for them.
import type { LiveMessage } from '../api/types';

export interface SocketLike {
  onopen: (() => void) | null;
  onclose: (() => void) | null;
  onerror: (() => void) | null;
  onmessage: ((ev: { data: unknown }) => void) | null;
  close(): void;
}

export type LiveState = 'connecting' | 'open' | 'closed';

export interface LiveConnectionOptions {
  createSocket: () => SocketLike;
  onMessage: (msg: LiveMessage) => void;
  onReconnect?: () => void;
  onState?: (s: LiveState) => void;
  random?: () => number;
}

const BASE_MS = 1000;
const MAX_MS = 30_000;
const DATA_TYPES = new Set(['position', 'status', 'event', 'command', 'device', 'device_updated', 'device_deleted']);

/** 1 s, 2 s, 4 s … capped at 30 s, plus up to 50 % jitter (still capped). */
export function backoffDelay(attempt: number, random: () => number = Math.random): number {
  const base = Math.min(MAX_MS, BASE_MS * 2 ** attempt);
  return Math.min(MAX_MS, Math.floor(base + base * 0.5 * random()));
}

export function parseLiveMessage(data: unknown): LiveMessage | null {
  if (typeof data !== 'string') return null;
  try {
    const msg = JSON.parse(data) as { type?: unknown; data?: unknown };
    if (msg.type === 'resync') return { type: 'resync' };
    if (typeof msg.type === 'string' && DATA_TYPES.has(msg.type) && msg.data && typeof msg.data === 'object') {
      return msg as LiveMessage;
    }
  } catch {
    // ignore malformed frames
  }
  return null;
}

export class LiveConnection {
  private socket: SocketLike | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private attempt = 0;
  private everOpened = false;
  private stopped = true;
  private readonly opts: LiveConnectionOptions;

  constructor(opts: LiveConnectionOptions) {
    this.opts = opts;
  }

  start(): void {
    if (!this.stopped) return;
    this.stopped = false;
    this.connect();
  }

  stop(): void {
    this.stopped = true;
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    const s = this.socket;
    this.socket = null;
    if (s) {
      s.onclose = null;
      s.close();
    }
  }

  private connect(): void {
    this.opts.onState?.('connecting');
    let socket: SocketLike;
    try {
      socket = this.opts.createSocket();
    } catch {
      this.scheduleReconnect();
      return;
    }
    this.socket = socket;
    socket.onopen = () => {
      const reconnected = this.everOpened;
      this.everOpened = true;
      this.attempt = 0;
      this.opts.onState?.('open');
      if (reconnected) this.opts.onReconnect?.();
    };
    socket.onmessage = (ev) => {
      const msg = parseLiveMessage(ev.data);
      if (msg) this.opts.onMessage(msg);
    };
    socket.onerror = () => {
      // onclose follows and handles reconnection
    };
    socket.onclose = () => {
      if (this.socket !== socket) return;
      this.socket = null;
      this.opts.onState?.('closed');
      this.scheduleReconnect();
    };
  }

  private scheduleReconnect(): void {
    if (this.stopped) return;
    const delay = backoffDelay(this.attempt, this.opts.random);
    this.attempt += 1;
    this.timer = setTimeout(() => {
      this.timer = null;
      if (!this.stopped) this.connect();
    }, delay);
  }
}

/** Browser WebSocket to /api/ws on the same origin (the session cookie travels with it). */
export function browserSocket(): SocketLike {
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  return new WebSocket(`${proto}//${window.location.host}/api/ws`) as unknown as SocketLike;
}
