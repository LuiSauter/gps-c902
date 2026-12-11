import { describe, expect, it } from 'vitest';
import { OSM_ATTRIBUTION, mapStyle } from './style';

describe('map style', () => {
  it('uses MapTiler streets when a key is set', () => {
    expect(mapStyle('abc 1')).toBe('https://api.maptiler.com/maps/streets-v2/style.json?key=abc%201');
  });

  it('falls back to OSM raster tiles with attribution', () => {
    const style = mapStyle(undefined);
    expect(typeof style).toBe('object');
    const s = style as Exclude<typeof style, string>;
    const src = s.sources.osm as { tiles: string[]; attribution: string };
    expect(src.tiles[0]).toContain('tile.openstreetmap.org');
    expect(src.attribution).toBe(OSM_ATTRIBUTION);
    expect(src.attribution).toContain('OpenStreetMap');
  });
});
