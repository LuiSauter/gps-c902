// Base map: MapTiler streets when VITE_MAPTILER_KEY is set (D7), otherwise OSM raster tiles.
import type { StyleSpecification } from 'maplibre-gl';

/** Default map view: Santa Cruz de la Sierra, Bolivia ([lon, lat]). */
export const DEFAULT_CENTER: [number, number] = [-63.1821, -17.7833];

export const OSM_ATTRIBUTION =
  '© <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener">OpenStreetMap</a> contributors';

export function osmRasterStyle(): StyleSpecification {
  return {
    version: 8,
    sources: {
      osm: {
        type: 'raster',
        tiles: ['https://tile.openstreetmap.org/{z}/{x}/{y}.png'],
        tileSize: 256,
        maxzoom: 19,
        attribution: OSM_ATTRIBUTION,
      },
    },
    layers: [{ id: 'osm', type: 'raster', source: 'osm' }],
  };
}

export function mapStyle(maptilerKey: string | undefined): string | StyleSpecification {
  if (maptilerKey) return `https://api.maptiler.com/maps/streets-v2/style.json?key=${encodeURIComponent(maptilerKey)}`;
  return osmRasterStyle();
}
