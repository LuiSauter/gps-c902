import { act, fireEvent, screen, within } from '@testing-library/react';
import { Route, Routes } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { keys } from '../api/keys';
import type { Device, Position } from '../api/types';
import { es } from '../i18n/es';
import { LiveMessagesContext } from '../live/LiveProvider';
import { createLiveMessages } from '../live/messages';
import { destination, haversineMeters } from '../lib/geo';
import { formatLaPaz } from '../lib/time';
import { makeDevice, makePosition } from '../test/fixtures';
import { renderWithProviders } from '../test/render';
import { recordFetch } from '../test/transport';
import { LiveMapPage } from './LiveMapPage';

// MapLibre needs WebGL; the page only uses Marker and a handful of map methods.
const h = vi.hoisted(() => {
  const markers: {
    el: HTMLElement;
    lngLat: [number, number] | null;
    removed: boolean;
    setLngLat(ll: [number, number]): unknown;
    getElement(): HTMLElement;
  }[] = [];
  class Marker {
    el: HTMLElement;
    lngLat: [number, number] | null = null;
    removed = false;
    constructor(opts: { element: HTMLElement }) {
      this.el = opts.element;
      markers.push(this);
    }
    setLngLat(ll: [number, number]) {
      this.lngLat = [ll[0], ll[1]];
      return this;
    }
    addTo() {
      return this;
    }
    getElement() {
      return this.el;
    }
    remove() {
      this.removed = true;
      return this;
    }
  }
  const calls = { fitBounds: [] as unknown[][], jumpTo: [] as { center: [number, number] }[], flyTo: [] as unknown[] };
  const map = {
    fitBounds: (...a: unknown[]) => calls.fitBounds.push(a),
    easeTo: () => {},
    flyTo: (o: unknown) => calls.flyTo.push(o),
    jumpTo: (o: { center: [number, number] }) => calls.jumpTo.push(o),
    isMoving: () => false,
    getZoom: () => 12,
  };
  return { markers, Marker, map, calls };
});
vi.mock('maplibre-gl', () => ({ Marker: h.Marker }));
vi.mock('../map/useMap', () => ({ useMap: () => h.map, boundsOf: () => [[0, 0], [1, 1]] }));

const A = { lat: -17.7833, lon: -63.1821 };
const T0 = Date.parse('2026-12-24T15:00:00Z');
const S = 1000;
const iso = (ms: number) => new Date(ms).toISOString();

let clock = 0;
let nextFrame = 0;
const frames = new Map<number, FrameRequestCallback>();
let reducedMotion = false;
let hidden = false;

function flushFrame() {
  const due = [...frames.values()];
  frames.clear();
  act(() => due.forEach((cb) => cb(clock)));
}

/** Runs animation frames every `step` ms until `untilMs`, calling `each` after every frame. */
function play(untilMs: number, each?: () => void, step = 250) {
  while (clock < untilMs) {
    clock += step;
    flushFrame();
    each?.();
  }
}

beforeEach(() => {
  h.markers.length = 0;
  h.calls.fitBounds.length = 0;
  h.calls.jumpTo.length = 0;
  h.calls.flyTo.length = 0;
  frames.clear();
  clock = T0 + S;
  reducedMotion = false;
  hidden = false;
  vi.spyOn(Date, 'now').mockImplementation(() => clock);
  vi.spyOn(document, 'visibilityState', 'get').mockImplementation(() => (hidden ? 'hidden' : 'visible'));
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    nextFrame += 1;
    frames.set(nextFrame, cb);
    return nextFrame;
  });
  vi.stubGlobal('cancelAnimationFrame', (id: number) => frames.delete(id));
  vi.stubGlobal('matchMedia', (q: string) => ({ matches: reducedMotion && q.includes('prefers-reduced-motion'), media: q }));
});

afterEach(() => {
  resetClient();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { 'Content-Type': 'application/json' } });

const at = (p: { lat: number; lon: number }, secs: number, over: Partial<Position> = {}) =>
  makePosition({ device_id: 1, lat: p.lat, lon: p.lon, device_time: iso(T0 + secs * S), server_time: iso(T0 + secs * S + S), speed_kmh: 50, ...over });

const truck = (over: Partial<Device> = {}, pos: Partial<Position> = {}) => {
  const id = over.id ?? 1;
  return makeDevice({ id, name: `Camión 0${id}`, ...over, last_position: at(A, 0, { device_id: id, ...pos }) });
};

async function renderPage(devices: Device[]) {
  setTransport(recordFetch(() => json(devices)).fetch);
  const bus = createLiveMessages();
  const r = renderWithProviders(
    <LiveMessagesContext.Provider value={bus}>
      <Routes>
        <Route path="/" element={<LiveMapPage />} />
        <Route path="/vehicles/:id" element={<p>detalle del vehículo</p>} />
      </Routes>
    </LiveMessagesContext.Provider>,
  );
  await screen.findAllByText(devices[0]!.name);
  expect(h.markers).toHaveLength(devices.filter((d) => d.last_position).length);
  // React Query notifies subscribers on a later tick.
  const update = (list: Device[]) =>
    act(async () => {
      r.qc.setQueryData(keys.devices, list);
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  /** What LiveProvider does for live positions: cache update (newest only), then every message to subscribers. */
  const deliver = (list: Device[], positions: Position[]) =>
    act(async () => {
      r.qc.setQueryData(keys.devices, list);
      for (const p of positions) bus.publish({ type: 'position', data: p });
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  return { ...r, update, deliver };
}

const lngLat = (p: { lat: number; lon: number }): [number, number] => [p.lon, p.lat];
const ll = (m: { lngLat: [number, number] | null }) => ({ lon: m.lngLat![0], lat: m.lngLat![1] });
const arrow = (m: { el: HTMLElement }) => m.el.querySelector<HTMLElement>('.vmarker-arrow')!.style.transform;

describe('LiveMapPage existing behaviors (preserve)', () => {
  it('keeps list order, state and heading badges, marker click-through and the initial fitBounds', async () => {
    const parked = truck({ id: 2 }, { speed_kmh: 0, acc: false, course: 90 });
    const offline = truck({ id: 3, online: false });
    const { update } = await renderPage([offline, parked]);
    const marker = h.markers.find((m) => m.el.title.startsWith('Camión 02'))!;
    expect(marker.el.dataset.state).toBe('idle');
    expect(arrow(marker)).toBe('rotate(90deg)');
    expect(h.calls.fitBounds).toEqual([[[[0, 0], [1, 1]], { padding: 60, maxZoom: 15, duration: 0 }]]);

    const B = destination(A, 72, 0);
    clock = T0 + 6 * S;
    await update([offline, truck({ id: 2 }, { lat: B.lat, lon: B.lon, device_time: iso(T0 + 5 * S), speed_kmh: 52, course: 180 })]);
    expect(marker.el.dataset.state).toBe('moving');
    const names = within(screen.getByRole('list')).getAllByText(/^Camión 0/).map((n) => n.textContent);
    expect(names).toEqual(['Camión 02', 'Camión 03']);
    play(T0 + 60 * S);
    expect(marker.lngLat).toEqual(lngLat(B));
    expect(arrow(marker)).toBe('rotate(180deg)');
    expect(h.calls.fitBounds).toHaveLength(1);

    fireEvent.click(marker.el);
    expect(await screen.findByText('detalle del vehículo')).toBeInTheDocument();
  });
});

describe('LiveMapPage real-point playback (live-playback L5)', () => {
  it('feeds the playback from every position message, including a burst between frames (L5.1, L5.3)', async () => {
    const { deliver } = await renderPage([truck()]);
    const marker = h.markers[0]!;
    // A → M heads east, M → B heads north; only B ends up in the cached last_position.
    const M = destination(A, 60, 90);
    const B = destination(M, 60, 0);
    clock = T0 + 11 * S;
    await deliver([truck({}, at(B, 10))], [at(M, 5, { course: 90 }), at(B, 10, { course: 0 })]);
    let onSecondLeg = false;
    let maxEastOfM = -Infinity;
    play(T0 + 60 * S, () => {
      const p = ll(marker);
      maxEastOfM = Math.max(maxEastOfM, p.lon - M.lon);
      if (p.lon === M.lon && p.lat > M.lat && p.lat < B.lat) {
        onSecondLeg = true;
        expect(arrow(marker)).toMatch(/^rotate\(0(\.\d+)?deg\)$|^rotate\(359\.\d+deg\)$/);
      }
    });
    expect(onSecondLeg).toBe(true);
    expect(maxEastOfM).toBeLessThanOrEqual(1e-12);
    expect(marker.lngLat).toEqual(lngLat(B));
  });

  it('never draws a re-uploaded position', async () => {
    const { deliver } = await renderPage([truck()]);
    const marker = h.markers[0]!;
    clock = T0 + 30 * S;
    await deliver([truck()], [at(destination(A, 800, 0), 20, { reupload: true })]);
    play(T0 + 60 * S);
    expect(marker.lngLat).toEqual(lngLat(A));
    expect(frames.size).toBe(0);
  });

  it('the list keeps the newest real time and speed while the marker is still behind (L5.7)', async () => {
    const { deliver } = await renderPage([truck()]);
    const marker = h.markers[0]!;
    const B = destination(A, 72, 0);
    clock = T0 + 6 * S;
    await deliver([truck({}, at(B, 5, { speed_kmh: 52 }))], [at(B, 5, { speed_kmh: 52 })]);
    expect(marker.lngLat).toEqual(lngLat(A));
    const item = screen.getByRole('listitem');
    expect(within(item).getByText(formatLaPaz(iso(T0 + 5 * S)))).toBeInTheDocument();
    expect(within(item).getByText('52 km/h')).toBeInTheDocument();
  });

  it('holds on the newest point with a waiting notice, then resumes from there; the legend shows the delay (L5.4, L5.7)', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    const { deliver } = await renderPage([truck()]);
    const marker = h.markers[0]!;
    // Snapshot latency 1 s + default profile interval 10 s + 2 s margin.
    expect(screen.getByText(es.map.playbackLegend(13))).toBeInTheDocument();
    expect(screen.queryByText(/Esperando señal/)).toBeNull();

    clock = T0 + 20 * S;
    act(() => vi.advanceTimersByTime(1_000));
    const notice = es.vehicle.waitingSignal('hace 20 s');
    expect(within(screen.getByRole('listitem')).getByText(notice)).toBeInTheDocument();
    expect(marker.el.querySelector('.vmarker-wait')!.textContent).toBe(notice);
    expect(marker.lngLat).toEqual(lngLat(A));
    expect(frames.size).toBe(0);

    const C = destination(A, 250, 0);
    clock = T0 + 21 * S;
    await deliver([truck({}, at(C, 18))], [at(C, 18)]);
    act(() => vi.advanceTimersByTime(1_000));
    expect(screen.queryByText(/Esperando señal/)).toBeNull();
    expect(marker.el.querySelector('.vmarker-wait')?.textContent ?? '').toBe('');
    let last = haversineMeters(A, ll(marker));
    expect(last).toBeLessThan(2);
    play(T0 + 60 * S, () => {
      const d = haversineMeters(A, ll(marker));
      expect(d).toBeGreaterThanOrEqual(last - 1e-9);
      last = d;
    });
    expect(marker.lngLat).toEqual(lngLat(C));
  });

  it('follow mode centres the map on the drawn marker (L5.7)', async () => {
    const { deliver } = await renderPage([truck()]);
    const marker = h.markers[0]!;
    const B = destination(A, 72, 0);
    clock = T0 + 6 * S;
    await deliver([truck({}, at(B, 5))], [at(B, 5)]);
    fireEvent.click(screen.getByRole('button', { name: es.vehicle.follow }));
    play(T0 + 9 * S);
    expect(h.calls.jumpTo.length).toBeGreaterThan(0);
    expect(h.calls.jumpTo[h.calls.jumpTo.length - 1]!.center).toEqual(marker.lngLat);
    expect(marker.lngLat).not.toEqual(lngLat(A));
    expect(marker.lngLat).not.toEqual(lngLat(B));
  });

  it('a new vehicle appears at its latest point at once (L5.6)', async () => {
    const { update } = await renderPage([truck()]);
    const P = destination(A, 900, 200);
    await update([truck(), truck({ id: 4 }, { lat: P.lat, lon: P.lon })]);
    expect(h.markers).toHaveLength(2);
    expect(h.markers[1]!.lngLat).toEqual(lngLat(P));
  });

  it('reduced motion shows the latest real point directly; a hidden tab animates nothing and returns to the drawn position (L5.6)', async () => {
    const { deliver } = await renderPage([truck()]);
    const marker = h.markers[0]!;
    reducedMotion = true;
    const B = destination(A, 72, 0);
    clock = T0 + 6 * S;
    await deliver([truck({}, at(B, 5))], [at(B, 5)]);
    expect(marker.lngLat).toEqual(lngLat(B));
    expect(frames.size).toBe(0);

    reducedMotion = false;
    hidden = true;
    const C = destination(B, 72, 0);
    await deliver([truck({}, at(C, 10))], [at(C, 10)]);
    act(() => document.dispatchEvent(new Event('visibilitychange')));
    expect(marker.lngLat).toEqual(lngLat(B));
    expect(frames.size).toBe(0);

    clock = T0 + 9 * S;
    hidden = false;
    act(() => document.dispatchEvent(new Event('visibilitychange')));
    const d = haversineMeters(B, ll(marker));
    expect(d).toBeGreaterThan(5);
    expect(d).toBeLessThan(haversineMeters(B, C));
    expect(frames.size).toBe(1);
  });

  it('the frame loop stops when idle; removing a vehicle or leaving the page cancels it (L5.8)', async () => {
    const other = truck({ id: 2 }, { lat: A.lat + 0.01 });
    const { deliver, unmount } = await renderPage([truck(), other]);
    const [first, second] = h.markers;
    const B = destination(A, 72, 0);
    const B2 = { lat: B.lat + 0.01, lon: B.lon };
    const moved = truck({}, at(B, 5));
    const movedOther = truck({ id: 2 }, at(B2, 5, { device_id: 2 }));
    clock = T0 + 6 * S;
    await deliver([moved, movedOther], [at(B, 5), at(B2, 5, { device_id: 2 })]);
    flushFrame();
    expect(frames.size).toBe(1);

    await deliver([movedOther], []);
    expect(first!.removed).toBe(true);
    const removedAt = first!.lngLat;
    play(T0 + 60 * S);
    expect(first!.lngLat).toEqual(removedAt);
    expect(second!.lngLat).toEqual(lngLat(B2));
    expect(frames.size).toBe(0);

    await deliver([truck({ id: 2 }, at(destination(B2, 72, 0), 10, { device_id: 2 }))], [at(destination(B2, 72, 0), 10, { device_id: 2 })]);
    flushFrame();
    expect(frames.size).toBe(1);
    unmount();
    expect(second!.removed).toBe(true);
    expect(frames.size).toBe(0);
  });
});
