// Build-time settings (Vite `VITE_*` variables, see web/env.example).
/** Optional MapTiler key; without it the map uses OpenStreetMap raster tiles. */
export const MAPTILER_KEY: string | undefined = import.meta.env.VITE_MAPTILER_KEY || undefined;
