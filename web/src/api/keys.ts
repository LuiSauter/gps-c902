// TanStack Query keys, shared by pages and the live stream reducer.
import type { EventFilter, ReportKind, TimeRange } from './types';

/** Event list filter; `live` lists accept events newer than `to` (range ends "now"). */
export type EventListFilter = EventFilter & { live?: boolean };

export const keys = {
  me: ['me'] as const,
  devices: ['devices'] as const,
  device: (id: number) => ['device', id] as const,
  setupSms: (id: number) => ['setup-sms', id] as const,
  positions: (id: number, r: TimeRange) => ['positions', id, r.from, r.to] as const,
  trips: (id: number, r: TimeRange) => ['trips', id, r.from, r.to] as const,
  stops: (id: number, r: TimeRange) => ['stops', id, r.from, r.to] as const,
  commands: (deviceId: number) => ['commands', deviceId] as const,
  command: (id: number) => ['command', id] as const,
  eventsAll: ['events'] as const,
  events: (f: EventListFilter) => ['events', f] as const,
  geofences: ['geofences'] as const,
  report: (kind: ReportKind, q: object) => ['report', kind, q] as const,
  settings: ['settings'] as const,
  users: ['users'] as const,
};
