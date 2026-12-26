# live-playback

The live map draws each vehicle continuously at its real speed by replaying only real reported points a few seconds behind, instead of gliding and pausing. The real car reports every 5 s while moving.
Branch `feat/live-playback` on top of `main` 88c9bae (production runs c41d709 plus docs). Parent session owns this file; workers read until `## Log`.

## Specs

- **S1** "el monitorea tiene cortes y pausas, me gustaria que todo se vea en tiempo real en funcion a la velocidad de dicho vehiculo, no quiero posiciones falsas o algo asi, todo lo quiero en tiempo real y bien hecho!"
- **S2** Selected option "Continuo, con unos segundos de atraso (recomendado)": "El marcador recorre los puntos reales a su velocidad real, sin pausas. Va atrasado aproximadamente un intervalo de reporte. Si deja de llegar señal, se detiene en el último punto real y lo indica."
- **S3** Selected option "Sí, cada 5 segundos (recomendado)": "Puntos cada unos 85 m a 60 km/h, recorridos más fieles y menos atraso en el mapa. Usa aproximadamente el doble de megas."

## Tasks

- **T1** S1, S2: replace the live map glide with real-point playback. Route: writer. Risk: none (web rendering only). Commit: 458c15f (own slice).
- **T2** S1, S2: parent checks it in a real browser against a local server and the simulator, then deploys to production and checks the real car. Commit: closes the feature.
- **T3** S3: set the real car's engine-on interval to 5 s in production (profile, sends `TIMER`). Route: user in the web (parent has no production credentials). Commit: none. Done: the device answered `TIMER ACC ON:5s,ACC OFF:300s` (raw_packets 2026-12-26 15:44:47 UTC); the web showed "Fallido" because of the `0x21` reply format (odd/tasks/gt06-replies.md).

## Log

- **L1** User message, verbatim: "Disculpa, el monitorea tiene cortes y pausas, me gustaria que todo se vea en tiempo real en funcion a la velocidad de dicho vehiculo, no quiero posiciones falsas o algo asi, todo lo quiero en tiempo real y bien hecho!"
- **L2** Parent evidence, production, real C902 (device_id 3), last 6 h (2026-12-26 05:41-11:38 La Paz), 484 positions, 0 re-uploads: moving gaps p50 9 s, p90 10 s, max 135 s, 9 gaps over 12 s (no data sent: coverage); parked gaps p90 300 s; upload modes 0 (323), 2 heading change (155, often 2 s after the previous point), 5 (2), 8 (3); arrival delay `server_time - device_time` p50 5 s, p90 7 s, max 15 s. ACC is reported 0 even at 55-70 km/h: the ignition wire is not connected to the ignition, so the device uses the engine-off interval (300 s) when parked and idle/ACC events cannot work (installer must fix; not software).
- **L3** Root cause of the visible pauses (`web/src/map/glide.ts`, fbe62e2): each glide lasts 0.9 x the gap to the *previous* point, so after a heading-change point 2 s after the last one the marker glides 1.8 s and then stands still about 8 s until the next point.
- **L4** User decisions: S2 and S3 (verbatim). Not chosen: "Inmediato, aceptando pausas" and "No, mantener 10 segundos".
- **L6** T1 evidence: RED 23/23 playback unit tests (stub), LiveProvider test (missing API), 6 of 9 page tests on the glide page; GREEN 146 web tests (parent re-ran: 30 files, 146 passed), typecheck and lint clean. glide.ts and its tests removed (parent `git rm`). Writer choices accepted: the waiting notice only shows when the newest point has speed above 0 (parked cars report every 300 s); text "Esperando señal · último punto hace N s"; legend shows the largest delay; a vehicle known only by a re-uploaded point is drawn static. Browser check pending (T2).
- **L5** Parent design for T1 (binding):
  1. Per vehicle, keep a time-ordered buffer of the real points received (device_time, lat, lon, course, speed), fed from **every** live position message, not only from `last_position` snapshots, so heading-change points between renders are never lost. Points older than the drawn time are history; a re-uploaded point is never drawn live.
  2. Drawn time = now - latency - delay. Latency = a stable estimate of arrival time minus device time over the recent points (robust to jitter, never negative, at most 60 s). Delay = the vehicle's typical real-time gap between points (from the recent gaps, clamped 3-30 s; before enough data, its profile `timer_acc_on_secs`, else 10 s) plus a small margin, so the next real point normally arrives before it is needed. Delay changes smoothly; the drawn position never moves backward along the path.
  3. Drawn position = linear interpolation between the two real points around the drawn time, by device time; heading from those points. On screen the vehicle therefore moves at its reported speed.
  4. Never extrapolate: if the drawn time passes the newest real point, the marker holds exactly on it until a newer one arrives, and the vehicle shows a short Spanish notice that it is waiting for signal (since how long). When a newer point arrives the playback resumes from there without jumping backward.
  5. No interpolation across a coverage gap: two consecutive points more than 60 s or more than 2 km apart are not joined; the marker holds on the earlier one and then jumps to the later one when the drawn time reaches it.
  6. A new vehicle draws at its latest point at once. Reduced motion (`prefers-reduced-motion: reduce`) shows the latest real point directly (no playback). While the tab is hidden nothing animates; on return the marker goes straight to the current drawn position.
  7. The side list, the vehicle popup and status keep showing the newest real data (time, speed). The live map shows a small legend that the map replays real positions with about N s of delay. Follow mode centres on the drawn marker.
  8. One shared `requestAnimationFrame` loop draws all vehicles and stops when none needs drawing; removing a vehicle or leaving the page cancels everything. Buffers are trimmed (for example the last 10 minutes).
  9. Pure module with injected time and unit tests for each rule; no new npm dependencies. The glide module is removed or replaced; its behavior must not remain in parallel.
