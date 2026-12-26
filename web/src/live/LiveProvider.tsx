// Connects to the live stream while logged in, applies messages to the query cache,
// refetches everything after a reconnect or a `resync` and collects critical alerts for the banner.
// Device edits and applied profiles arrive as `device_updated`, deletions as `device_deleted`.
// Every message is also handed, after the cache update, to `useLiveMessages` subscribers.
import { useQueryClient } from '@tanstack/react-query';
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { keys } from '../api/keys';
import { CRITICAL_EVENT_TYPES, type FleetEvent, type LiveMessage } from '../api/types';
import { playAlertSound } from '../lib/sound';
import { LiveConnection, type LiveState } from './connection';
import { createLiveMessages, type LiveListener, type LiveMessages } from './messages';
import { applyLiveMessage } from './reducer';
import { createLiveSocket } from './source';

interface LiveValue {
  state: LiveState;
  alerts: FleetEvent[];
  dismiss: (id: number) => void;
  dismissAll: () => void;
}

const LiveContext = createContext<LiveValue>({ state: 'closed', alerts: [], dismiss: () => {}, dismissAll: () => {} });

export function useLive(): LiveValue {
  return useContext(LiveContext);
}

/** Outside a LiveProvider nothing is ever published. Exported so tests can inject messages. */
export const LiveMessagesContext = createContext<LiveMessages>(createLiveMessages());

/** Calls `listener` for every live message while mounted (always the latest `listener`). */
export function useLiveMessages(listener: LiveListener): void {
  const bus = useContext(LiveMessagesContext);
  const latest = useRef(listener);
  useEffect(() => {
    latest.current = listener;
  });
  useEffect(() => bus.subscribe((msg) => latest.current(msg)), [bus]);
}

export function LiveProvider({ children }: { children: ReactNode }) {
  const qc = useQueryClient();
  const [state, setState] = useState<LiveState>('connecting');
  const [alerts, setAlerts] = useState<FleetEvent[]>([]);
  const seen = useRef(new Set<number>());
  const [bus] = useState(createLiveMessages);

  const handle = useCallback(
    (msg: LiveMessage) => {
      applyLiveMessage(qc, msg);
      if (msg.type === 'event') {
        const e = msg.data;
        if (CRITICAL_EVENT_TYPES.includes(e.type) && !e.acknowledged_at && !seen.current.has(e.id)) {
          seen.current.add(e.id);
          setAlerts((a) => [e, ...a].slice(0, 20));
          playAlertSound();
        }
        if (e.acknowledged_at) setAlerts((a) => a.filter((x) => x.id !== e.id));
      }
      if (msg.type === 'device_deleted') setAlerts((a) => a.filter((x) => x.device_id !== msg.data.device_id));
      if (msg.type === 'device' && !qc.getQueryData<{ id: number }[]>(keys.devices)?.some((d) => d.id === msg.data.device_id)) {
        void qc.invalidateQueries({ queryKey: keys.devices });
      }
      bus.publish(msg);
    },
    [qc, bus],
  );

  useEffect(() => {
    const conn = new LiveConnection({
      createSocket: createLiveSocket,
      onMessage: handle,
      onState: setState,
      onReconnect: () => void qc.invalidateQueries(),
    });
    conn.start();
    return () => conn.stop();
  }, [handle, qc]);

  const dismiss = useCallback((id: number) => setAlerts((a) => a.filter((x) => x.id !== id)), []);
  const dismissAll = useCallback(() => setAlerts([]), []);
  const value = useMemo(() => ({ state, alerts, dismiss, dismissAll }), [state, alerts, dismiss, dismissAll]);
  return (
    <LiveContext.Provider value={value}>
      <LiveMessagesContext.Provider value={bus}>{children}</LiveMessagesContext.Provider>
    </LiveContext.Provider>
  );
}
