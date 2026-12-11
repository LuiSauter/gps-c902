# Fleet web app (T11)

React + TypeScript (Vite) + MapLibre GL client for the fleet server. It talks to the server
only through the contract in [`../docs/api.md`](../docs/api.md). UI copy is Spanish and lives
in `src/i18n/es.ts`; times are shown in `America/La_Paz` as `dd/MM/yyyy HH:mm:ss`.

## Scripts

| Command | What it does |
|---------|--------------|
| `npm install` | Install dependencies (Node ≥ 22.12) |
| `npm run dev` | Dev server on :5173, proxies `/api` (HTTP and WebSocket) to `API_PROXY_TARGET` (default `http://localhost:8080`) |
| `npm run build` | Type-check and build to `web/dist` (served by the Rust server with SPA fallback) |
| `npm run typecheck` / `npm run lint` | `tsc -b` / ESLint |
| `npm test -- --run` | Vitest + React Testing Library, single run |

The app always talks to the real server; there is no offline or sample-data mode. Tests use
their own small fixtures and a recorded `fetch` stand-in (`src/test/transport.ts`).

## Environment

Template: `env.example` in this folder (setup steps in the root [`README.md`](../README.md)).
Only `VITE_*` variables reach the browser bundle, so they are public: never put a secret in one.

| Variable | Effect |
|----------|--------|
| `VITE_MAPTILER_KEY` | Optional. Use the MapTiler *streets* style; without it the map uses OpenStreetMap raster tiles |
| `API_PROXY_TARGET` | `npm run dev` only: where `/api` and `/api/ws` are proxied. Read in `vite.config.ts`, never bundled |

## Layout

- `src/api/` — typed models (`types.ts`), the single API client (`client.ts`), query keys.
- `src/live/` — WebSocket connection with backoff, cache reducer for live messages, alerts.
- `src/lib/` — pure helpers: time, profile validation, CSV import, geofence geometry, and
  `errors.ts`, which turns API error codes into Spanish (the server `message` is never shown).
- `src/pages/`, `src/components/`, `src/map/` — UI.
- `public/sw.js` — service worker for browser push (payload: `{"event": Event, "device_name"}`). Its Spanish event
  labels mirror `es.events.types`, because a service worker cannot import the app bundle.
