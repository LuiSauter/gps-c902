import { act, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetClient, setTransport } from '../api/client';
import { keys } from '../api/keys';
import type { Device } from '../api/types';
import { destination } from '../lib/geo';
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
  const map = { fitBounds: () => {}, easeTo: () => {}, flyTo: () => {}, getZoom: () => 12 };
  return { markers, Marker, map };
});
vi.mock('maplibre-gl', () => ({ Marker: h.Marker }));
vi.mock('../map/useMap', () => ({ useMap: () => h.map, boundsOf: () => null }));

const A = { lat: -17.7833, lon: -63.1821 };
const B = destination(A, 72, 0);
const T0 = '2026-12-24T15:00:00Z';
const T5 = '2026-12-24T15:00:05Z';

let clock = 0;
let nextFrame = 0;
const frames = new Map<number, FrameRequestCallback>();
let reducedMotion = false;

function flushFrame() {
  const due = [...frames.values()];
  frames.clear();
  act(() => due.forEach((cb) => cb(clock)));
}

beforeEach(() => {
  h.markers.length = 0;
  frames.clear();
  clock = 0;
  reducedMotion = false;
  vi.spyOn(performance, 'now').mockImplementation(() => clock);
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
  vi.restoreAllMocks();
});

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { 'Content-Type': 'application/json' } });

const truck = (over: Partial<Device> = {}, pos: Parameters<typeof makePosition>[0] = {}) =>
  makeDevice({ id: 1, name: 'Camión 01', ...over, last_position: makePosition({ device_id: over.id ?? 1, lat: A.lat, lon: A.lon, device_time: T0, ...pos }) });

async function renderPage(devices: Device[]) {
  setTransport(recordFetch(() => json(devices)).fetch);
  const r = renderWithProviders(<LiveMapPage />);
  await screen.findAllByText(devices[0]!.name);
  expect(h.markers).toHaveLength(devices.filter((d) => d.last_position).length);
  // React Query notifies subscribers on a later tick.
  const update = (list: Device[]) =>
    act(async () => {
      r.qc.setQueryData(keys.devices, list);
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  return { ...r, update };
}

const lngLat = (p: { lat: number; lon: number }): [number, number] => [p.lon, p.lat];

describe('LiveMapPage marker updates', () => {
  it('updates heading and state at once and keeps the list order (existing behavior)', async () => {
    const parked = truck({ id: 2, name: 'Camión 02' }, { speed_kmh: 0, acc: false, course: 90 });
    const offline = truck({ id: 3, name: 'Camión 03', online: false });
    const { update } = await renderPage([offline, parked]);
    const marker = h.markers.find((m) => m.el.title.startsWith('Camión 02'))!;
    expect(marker.el.dataset.state).toBe('idle');

    await update([offline, truck({ id: 2, name: 'Camión 02' }, { lat: B.lat, lon: B.lon, device_time: T5, speed_kmh: 52, course: 180 })]);

    expect(marker.el.dataset.state).toBe('moving');
    expect(marker.el.querySelector<HTMLElement>('.vmarker-arrow')!.style.transform).toBe('rotate(180deg)');
    const names = within(screen.getByRole('list')).getAllByText(/^Camión 0/).map((n) => n.textContent);
    expect(names).toEqual(['Camión 02', 'Camión 03']);
  });

  it('glides with requestAnimationFrame from the drawn point and ends exactly on the new position', async () => {
    const { update } = await renderPage([truck()]);
    const marker = h.markers[0]!;
    expect(marker.lngLat).toEqual(lngLat(A));

    clock = 1_000;
    await update([truck({}, { lat: B.lat, lon: B.lon, device_time: T5 })]);
    expect(marker.lngLat).toEqual(lngLat(A));
    expect(frames.size).toBe(1);

    clock = 1_000 + 2_250;
    flushFrame();
    expect(marker.lngLat![1]).toBeCloseTo((A.lat + B.lat) / 2, 12);
    expect(frames.size).toBe(1);

    clock = 1_000 + 4_500;
    flushFrame();
    expect(marker.lngLat).toEqual(lngLat(B));
    expect(frames.size).toBe(0);
  });

  it('jumps directly when the browser prefers reduced motion or the tab is hidden', async () => {
    const { update } = await renderPage([truck()]);
    const marker = h.markers[0]!;
    reducedMotion = true;
    await update([truck({}, { lat: B.lat, lon: B.lon, device_time: T5 })]);
    expect(marker.lngLat).toEqual(lngLat(B));
    expect(frames.size).toBe(0);

    reducedMotion = false;
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
    await update([truck({}, { lat: A.lat, lon: A.lon, device_time: '2026-12-24T15:00:10Z' })]);
    expect(marker.lngLat).toEqual(lngLat(A));
    expect(frames.size).toBe(0);
  });

  it('removing a vehicle cancels its animation and leaving the page cancels all', async () => {
    const other = truck({ id: 2, name: 'Camión 02' }, { lat: A.lat + 0.01 });
    const { update, unmount } = await renderPage([truck(), other]);
    const [first, second] = h.markers;

    clock = 1_000;
    const movedOther = truck({ id: 2, name: 'Camión 02' }, { lat: B.lat + 0.01, lon: B.lon, device_time: T5 });
    await update([truck({}, { lat: B.lat, lon: B.lon, device_time: T5 }), movedOther]);
    expect(frames.size).toBe(1);

    await update([movedOther]);
    expect(first!.removed).toBe(true);
    const removedAt = first!.lngLat;
    clock = 2_000;
    flushFrame();
    expect(first!.lngLat).toEqual(removedAt);
    expect(frames.size).toBe(1);

    unmount();
    expect(second!.removed).toBe(true);
    expect(frames.size).toBe(0);
  });
});
