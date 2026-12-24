# realistic-tracking

Make live tracking look real: markers glide between reports on the live map, and the 10 simulated vehicles drive on real Santa Cruz de la Sierra streets.
Branch `feat/realistic-tracking`, on top of `navigation-events` (local `main`, not pushed). Parent session owns this file; workers read until `## Log`.

## Specs

- **S1** "Porque se mueven lento? no se ve nada realista!"
- **S2** Selected option "Movimiento suave en el mapa (recomendado)": "El marcador se desliza entre una posición y la siguiente en vez de saltar. Aplica también a los vehículos reales, como en la mayoría de las plataformas de rastreo."
- **S3** Selected option "Recorridos por calles reales (recomendado)": "Genero una sola vez los recorridos por calles de Santa Cruz con datos de OpenStreetMap y los guardo en el simulador. Usa un servicio público de rutas solo durante esa generación."

## Tasks

- **T1** S1, S2: smooth marker movement on the live map. Route: writer A. Risk: none. Commit: fbe62e2 (own slice).
- **T2** S1, S3: real-street routes for the `fleet` simulator scenario. Route: writer B. Risk: none. Commit: ac2e100 (own slice).
- **T3** S1-S3: parent checks both together with the local server and the running simulator. Commit: closes the feature (L8). Visual confirmation in the browser: pending, by the user.

## Log

- **L1** User message, verbatim: "Porque se mueven lento? no se ve nada realista!"
- **L2** Parent diagnosis (local DB, 2026-12-24): speeds are realistic. "SIM 01" at 52 km/h moves 72 m per 5 s report (matches speed × interval), the speeding vehicle reaches 95 km/h. Two real causes: (a) `web/src/pages/LiveMapPage.tsx` calls `marker.setLngLat` on each update, so markers jump once per report and look almost still on a city-wide map; (b) `crates/simulator/src/fleet.rs` routes are hand-drawn polygons (rings as octagons, avenues as straight lines), so vehicles cross blocks instead of following streets.
- **L3** User selection (verbatim option texts in S2 and S3). Not selected: "Simulación acelerada".
- **L4** Parent design for T1 (applies to every vehicle on the live map, real or simulated):
  - When a vehicle already on the map gets a newer position, its marker moves linearly from where it is drawn right now to the new point. Duration = the device-time gap between the previous and the new position, times 0.9, clamped to 0.3-10 s, so it finishes before the next report. The marker always ends exactly on the latest reported position; it never extrapolates past it (no invented positions ahead of the vehicle).
  - No animation, jump directly, when: the marker is new; the jump is longer than 2 km; the device-time gap is above 60 s or not positive; the position is a re-upload; the browser prefers reduced motion (`prefers-reduced-motion: reduce`); the tab is hidden. A newer position arriving mid-animation starts the next animation from the currently drawn point.
  - Heading and state of the marker element update immediately, as today. The side list, fitBounds and click-through behave as before. Removing a vehicle cancels its animation; leaving the page cancels all animations (no `requestAnimationFrame` left running).
  - No new npm dependencies. Interpolation logic lives in a small pure module with unit tests (time injected, no real timers); the page wires it to `requestAnimationFrame`.
- **L6** T1 evidence: RED 11 of 17 glide unit tests and 2 of 4 page tests failing on the old jump behavior; GREEN 127 web tests (parent re-ran: 28 files, 127 passed), typecheck and lint clean. Writer choices accepted: the 2 km jump rule is measured from the drawn point; the same report arriving again keeps the running glide. Known gap: in follow mode `easeTo` centres on the reported point while the marker is still gliding toward it. Visual check pending in T3.
- **L7** T2 evidence: RED 3 of 23 fleet tests failing on the old polygons (closed loop, road line, attribution); GREEN 23 fleet + 7 simulator tests (parent re-ran: 23 + 7 passed). 9 road loops (437-952 points, 6-25 km) generated with 3 OSRM requests in total, User-Agent `gps-c902-simulator-route-generator`; `Route::position_at` differential on the La Paz route byte-identical. Deviations: the 3er anillo is not a full loop (router detours near the rail area), Av. Banzer not used.
- **L8** T3 run (local server, `c902-sim --scenario fleet` rebuilt from ac2e100, web dev server with fbe62e2): 10/10 connected, every vehicle reporting about every 5 s within the last 20 s, speeds as designed (SIM 03 up to 95 km/h, SIM 10 parked at 0), 0 error lines in the server log. The parent could not watch the browser (no session credentials); the user checks the glide and the streets on the live map.
- **L5** Parent design for T2:
  - Generate road-following loops once with the public OSRM demo router (`https://router.project-osrm.org/route/v1/driving/...`, `overview=full`, `geometries=geojson`), a handful of requests in total, with a descriptive non-personal User-Agent. Commit the result as a static data file inside `crates/simulator` (for example `routes/santa-cruz.json`) plus the small generator script that produced it. Tests and normal builds never touch the network.
  - Data © OpenStreetMap contributors, ODbL: state the attribution in the data file header or next to it and in the README simulator section.
  - Keep each route a closed loop on real streets the vehicle names already refer to (2do, 3er and 4to anillo, Av. Brasil, Av. Banzer, Av. San Martín, Av. Busch, Av. Cristo Redentor, Av. Alemana, Av. Grigotá, Av. Roca y Coronado or similar). Thin the geometry so consecutive points are at most about 30 m apart after interpolation and drop duplicates; keep corners.
  - Every T2 behavior of `odd/tasks/navigation-events.md` L5 still holds and its 18 fleet tests stay green (thresholds of L4 there still fire). The speeding vehicle drives a long avenue or ring where 80+ km/h is plausible. Cornering slows down on real turns, not on every small bend of the polyline. Heading-change reports (upload mode 2) fire on real turns of 30 degrees or more.
  - `normal`, `alarms`, `offline` scenarios and the La Paz route are unchanged. No new crates.
