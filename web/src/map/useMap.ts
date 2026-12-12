import * as maplibregl from 'maplibre-gl';
import 'maplibre-gl/dist/maplibre-gl.css';
import workerUrl from 'maplibre-gl/dist/maplibre-gl-worker.mjs?url';
import { useEffect, useState, type RefObject } from 'react';
import { MAPTILER_KEY } from '../api/runtime';
import { DEFAULT_CENTER, mapStyle } from './style';

// MapLibre v6 locates its worker relative to its own module URL, which does not survive
// bundling; point it at the worker file emitted by Vite instead.
maplibregl.setWorkerUrl(workerUrl);

/** Creates a MapLibre map in the container; returns it once the style has loaded. */
export function useMap(container: RefObject<HTMLDivElement | null>, opts: { zoom?: number; center?: [number, number] } = {}) {
  const [map, setMap] = useState<maplibregl.Map | null>(null);
  const { zoom = 12, center = DEFAULT_CENTER } = opts;
  useEffect(() => {
    if (!container.current) return;
    const m = new maplibregl.Map({
      container: container.current,
      style: mapStyle(MAPTILER_KEY),
      center,
      zoom,
      attributionControl: { compact: true },
    });
    m.addControl(new maplibregl.NavigationControl({ visualizePitch: false }), 'top-right');
    m.on('load', () => setMap(m));
    return () => {
      setMap(null);
      m.remove();
    };
    // center/zoom only set the initial view
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [container]);
  return map;
}

export type LngLatBoundsTuple = [[number, number], [number, number]];

export function boundsOf(points: { lat: number; lon: number }[]): LngLatBoundsTuple | null {
  if (points.length === 0) return null;
  let minLon = Infinity;
  let minLat = Infinity;
  let maxLon = -Infinity;
  let maxLat = -Infinity;
  for (const p of points) {
    minLon = Math.min(minLon, p.lon);
    maxLon = Math.max(maxLon, p.lon);
    minLat = Math.min(minLat, p.lat);
    maxLat = Math.max(maxLat, p.lat);
  }
  return [
    [minLon, minLat],
    [maxLon, maxLat],
  ];
}

/** Adds or replaces a GeoJSON source's data. */
export function setGeoJson(map: maplibregl.Map, id: string, data: GeoJSON.FeatureCollection | GeoJSON.Feature): void {
  const src = map.getSource(id) as maplibregl.GeoJSONSource | undefined;
  if (src) src.setData(data);
  else map.addSource(id, { type: 'geojson', data });
}
