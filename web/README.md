# Fleet web app (T11)

React + TypeScript (Vite) + MapLibre GL client for the fleet server. It talks to the server
only through the contract in [`../docs/api.md`](../docs/api.md). UI copy is Spanish and lives
in `src/i18n/es.ts`; times are shown in `America/La_Paz` as `dd/MM/yyyy HH:mm:ss`.

## Scripts

| Command | What it does |
|---------|--------------|
| `npm install` | Install dependencies (Node ≥ 22.12) |
| `npm run dev` | Dev server on :5173, proxies `/api` (HTTP and WebSocket) to `http://localhost:8080` |
| `npm run dev:mock` | Dev server with the in-browser fake server (no backend needed) |
| `npm run build` | Type-check and build to `web/dist` (served by the Rust server with SPA fallback) |
| `npm run typecheck` / `npm run lint` | `tsc -b` / ESLint |
| `npm test -- --run` | Vitest + React Testing Library, single run |

## Mock mode

`npm run dev:mock` (or `VITE_MOCK=1 npm run dev`) replaces the HTTP transport and the
`/api/ws` socket with `src/mock/` — an implementation of the whole contract with five
vehicles moving around La Paz / El Alto, random alarms (including `sos` and `power_cut`),
commands that go `pending → sent → acknowledged`, the `409 speed_too_high` engine-cut guard,
trips/stops/reports and CSV export, the error codes and validation limits of the contract, and
the live `device_updated` / `device_deleted` / `resync` messages (`resync` after a simulation
gap, e.g. a throttled background tab). Logins: `admin/admin` (operator), `viewer/viewer` (viewer).
State is kept in memory and resets on reload. XLSX export and browser push need the real server
(the mock answers them with its own `xlsx_mock` / `push_unavailable` codes).

## Environment

| Variable | Effect |
|----------|--------|
| `VITE_MAPTILER_KEY` | Use the MapTiler *streets* style; without it the map uses OpenStreetMap raster tiles |
| `VITE_MOCK=1` | Mock mode (same as `--mode mock`) |

## Layout

- `src/api/` — typed models (`types.ts`), the single API client (`client.ts`), query keys.
- `src/live/` — WebSocket connection with backoff, cache reducer for live messages, alerts.
- `src/mock/` — fake server for mock mode.
- `src/lib/` — pure helpers: time, profile validation, CSV import, geofence geometry, and
  `errors.ts`, which turns API error codes into Spanish (the server `message` is never shown).
- `src/pages/`, `src/components/`, `src/map/` — UI.
- `public/sw.js` — service worker for browser push (payload: `{"event": Event, "device_name"}`). Its Spanish event
  labels mirror `es.events.types`, because a service worker cannot import the app bundle.
