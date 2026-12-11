// Build-time switches. Mock mode: `npm run dev:mock` (vite --mode mock) or VITE_MOCK=1.
export const MOCK: boolean = import.meta.env.VITE_MOCK === '1' || import.meta.env.MODE === 'mock';
/** Optional MapTiler key; without it the map uses OpenStreetMap raster tiles. */
export const MAPTILER_KEY: string | undefined = import.meta.env.VITE_MAPTILER_KEY || undefined;
