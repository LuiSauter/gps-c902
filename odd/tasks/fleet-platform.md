# Fleet tracking platform for the dimax C902 (Rust)

A fast, lean Rust platform (web only) covering every C902 feature for Nextlog's own 100-device fleet in Bolivia, portable to another backend.
Plan: `docs/plan.md`. Device reference and feature IDs F01–F48: `docs/c902-device.md`.

## Specs

- **S1** "Todas las funcionalidades que ofrece este dispositivo gps quiero que esten en el plan de desarrollo." Every feature F01–F48 in `docs/c902-device.md` §3 maps to at least one task (`docs/plan.md` §7).
- **S2** "Prefiero RUST!" The backend (gateway, worker, api, tooling) is written in Rust.
- **S3** "Todo esto puede gestionarse desde nuestro backend?" Device data, alarms and commands go through our own backend. Voice-only features (listening, SOS call) and first-time SMS setup are the documented exceptions.
- **S4** "si hago este backend y hago la conexion de estos dispositivos (100) lo podre pasar a otro backend?" The 100 devices can move to another backend: our own domain, a fixed port, raw packets kept, data exports, tee mode (`docs/plan.md` §9).
- **S5** "Necesito que arranques con la planificacion completa!" The full plan exists as `docs/plan.md`, `docs/c902-device.md` and this document.
- **S6** "Solo quiero desarrollar algo rapido con todas las funcionalidades que ofrece el c902, con rust, solo web." One Rust server binary plus a web app; no native mobile app, no extra notification channels (`docs/plan.md` §2, D4, D5, D12).
- **S8** "Quita todo lo referente a docker por favor" No Docker anywhere: native systemd install on the office server (AlmaLinux), local testing natively on the user's MacBook Air M3.
- **S9** "No quiero ver ningun dato de pruebas en el proyecto por favor" No demo or fake data in the product: remove the web mock mode and any seed data; automated tests keep temporary data that is dropped after each run.
- **S10** "desde el .env se cree un usuario administrador admin_email y admin_password" The first admin is created from `ADMIN_EMAIL` and `ADMIN_PASSWORD` when it does not exist (never overwritten afterwards); every user logs in with email + password.
- **S11** "agregues un readme principal explicando como levantar el frotend y como levantar el backend con paso a paso para probarlo en localhost sin docker. no hables de docker nunca." + "en el readme agrega bloques de .envs asi ```bash para que sea facil copiar y pegar y ademas una instuccion de como crear el .env para backend y frontend" Root README: step-by-step localhost setup for backend and frontend, copy-paste bash blocks for both env files and how to create them; never mention Docker. Backend reads its env file at startup; frontend uses Vite env files.
- **S12** "Haz un guia intuitiva para vincular vehiculos nuevos por favor. es un diseño en la web funcional que sea facil de usar como para que cualuqiera entienda..." A functional step-by-step wizard in the web app to link a new vehicle and its GPS, understandable by anyone.
- **S7** "No implementes aun, terminemos de definir el plan!" No implementation until the user approves the plan.

## Tasks

| ID | Task | Specs | Route | Commit |
|----|------|-------|-------|--------|
| T0 | Planning documents | S1–S7 | inline | 8c0888b, 8009e92 |
| T1 | Field validation: T1a bench test, T1b vehicle test (capture mode + test script) | S1, S3 | inline | — |
| T2 | Protocol crate `gt06` + simulator | S1, S2, S3 | worker | 9d1d2b5, e8c1445 |
| T3 | Gateway crate `crates/gateway` (sessions, ACKs, capture mode, command delivery, tee mode) | S2, S3, S4 | worker | c224276 |
| T4 | Storage `crates/store` (worker); decoding pipeline in `crates/server` | S1, S3, S4 | worker | store: see git log `feat(store)` |
| T5 | Commands, remote configuration, automatic config profile | S1, S3 | worker | 036ed52, a5de3c8 |
| T6 | Alarms and rules: pure logic in `crates/rules` (worker); wiring in `crates/server` | S1, S3 | worker | see git log `feat(rules)` |
| T7 | Notifications (browser push + in-app) | S1, S6 | worker | 036ed52, a5de3c8, 96879d7 |
| T8 | Fleet rollout (bulk registration, setup checklist) | S1, S3, S4 | worker | docs/rollout.md, deploy/register-devices.sh; rollout itself pending |
| T9 | API and real time | S2, S3 | worker | 036ed52, 5d960af |
| T10 | Reports | S1 | worker | 1e5bfe7, 036ed52 |
| T11 | Web app (React + TypeScript) | S1, S6 | worker | 96879d7 (+ contract alignment) |
| T12 | ~~Mobile app~~ dropped: web only (S6) | S6 | — | — |
| T14 | Vehicle linking wizard in the web (S12) | S12, S1 | worker | setup-sms fix + wizard commits |
| T13 | Operations, security, migration drill | S4 | worker | 594dc70; drill pending (needs the server) |

Order: M1 T2→T1a→T3→T4→T1b · M2 T9→T11→T5 · M3 T6→T7→T10 · M4 T8→T13 (`docs/plan.md` §1).

Routes are defaults. Each task is re-evaluated against the delegation triggers when it starts. Blockers: implementation waits for plan approval (S7). T1 also needs the DNS record `gps.nextlogsrl.com` and TCP 5023 forwarded to the office server.

## Log

- **L1** (original request) "Acabo de comprar este dispositivo gps c902 para el rastreo de vehiculos. analizalo bien a detalle y tecnicamente por favor. Aqui estana las imagenes y pdf /device/"
  - Analysis delivered: datasheet, protocol PDF and photos. Every valid protocol example passes the CRC check; the corrupt page-11 example and the other errata are recorded in `docs/c902-device.md`.
- **L2** "Cual es la mejor tecnlogia para todo esto?"
- **L3** "cuales son todas las funcionalidades de este gps?"
- **L4** "Dame un listado de todo lo que ofrece este dispositivo, no lo expliques tecnicamente, quiero mostrarlo al CEO"
- **L5** "Todo esto puede gestionarse desde nuestro backend?" → S3
- **L6** "Que es mejor RUST o GO para este proyecto?" → recommended Go
- **L7** "Prefiero RUST!" → S2. Decision: Rust backend with our own GT06 gateway instead of Traccar, because the user wants to own the device connection. Traccar stays the migration and fallback target (S4).
- **L8** "Todas las funcionalidades que ofrece este dispositivo gps quiero que esten en el plan de desarrollo. Una pregunta, si hago este backend y hago la conexion de estos dispositivos (100) lo podre pasar a otro backend?" → S1, S4
- **L9** "Necesito que arranques con la planificacion completa!" → S5. T0 written: `docs/plan.md`, `docs/c902-device.md`, this document.
- **L10** "Si si, tenemos un servidor propio en mi oficina con una ip publica y un subdomain que aun no cree para este proyecto, pero luego voy a crear gps.nextlogsrl.com pero no entiendo para que necesitas todo eso." → D1: own office server with a public IP; domain `gps.nextlogsrl.com` (DNS record not created yet). T1 stays blocked until the DNS record exists and TCP port 5023 is forwarded to the server. T2 started (approved).
- **L11** "No implementes aun, terminemos de definir el plan!" → S7. T2 stopped before any code was written.
- **L12** Answers: office IP "Fija"; platform for "Flota propia"; team "Solo yo + IA"; alerts "Solo quiero desarrollar algo rapido con todas las funcionalidades que ofrece el c902, con rust, solo web." (selected: App / push) → S6.
- **L13** Answers: web "React + TypeScript"; country "Bolivia"; first-time SMS setup "No entiendo" → decided D6: 2 SMS by hand per device, everything else sent by the platform; listening "Sí, incluirla" → D8.
- Plan v2: single Rust binary + PostgreSQL/PostGIS, no NATS/Timescale, Caddy HTTPS, office deployment, mobile dropped, browser push only.
- **L14** "Aun no conectamos el dispositivo a un automovil, pero lo haremos luego." → T1 split into T1a (bench, 12 V supply) and T1b (vehicle, after installation). T2 moves first because it needs no device.
- **L15** "Comienza a desarrollarlo por favor, hazlo completamente!" → plan approved (S7 lifted). Decisions while starting: D13 no PostGIS/Timescale (local PostgreSQL 14 has no PostGIS; plain PostgreSQL + `geo` crate), runtime-checked sqlx queries, D14 API contract `docs/api.md`, D15 Spanish UI copy. T2 (worker) and T11 (worker, mock mode against `docs/api.md`) run in parallel on disjoint surfaces.
- **L16** "inicia varios workers para terminarlo antes" → parallel workers on disjoint surfaces: web/, crates/store, crates/rules, deploy+docs, then crates/gateway. Layout adds `crates/store`, `crates/rules`, `crates/gateway`; `crates/server` wires them. T2 finding: the "Already in the state…" reply ending `F3 0D 0D 0A` is valid (CRC 0xF30D), not a typo.
- **L17** T13/T8/T1 docs and deploy delivered (`feat(deploy)` d8e6c48). Pending: the environment template file in deploy/ is blocked by the safety policy for sensitive paths; not worked around; needs the user. Unverified without Docker/Caddy: compose up, image build, Caddy runtime.
- **L18** T4 store delivered (23 tests verified). Decisions for the server task: default `center_numbers` is empty; reprocess must upsert positions/status (decoded fields) and keep events/acks; `DELETE /api/devices/{id}` answers 409 `device_has_history` when the device has positions (no silent history loss); `from`/`to` are half-open [from, to).
- **L19** T6/T10 rules delivered (64 tests verified). Decisions: overspeed events come from the server rule (device code 0x06 is deduped under the same type); summary `distance_km` = GPS trip distance; engine cut allowed when the last position is 120 s old or more. User chose to name the env template `deploy/env.example` (no leading dot) to respect the sensitive-path policy.
- **L20** T11 web delivered (63 tests, build verified, browser-checked in mock mode). Contract gaps it reported are closed in `docs/api.md` (error code table with details, optional `to`, push unsubscribe and payload, device_updated/device_deleted/resync live messages, file names, validation limits); the API worker and a web alignment worker follow the amended contract.
- **L21** "Quita todo lo referente a docker por favor" → S8. Docker removed; native systemd deployment.
- **L22** Server OS "Otro Linux" then "Tiene almalinux, pero mi laptop es macbook air m3 ahi quiero hacer las pruebas." → install guide for AlmaLinux 9 (dnf, firewalld, SELinux); local test guide for macOS (Apple Silicon) with native PostgreSQL, cargo and npm.
- **L23** T3 gateway delivered (workspace tests verified; 1,000 simulated devices, ACK max under 3 ms).
- **L24** "No quiero ver ningun dato de pruebas en el proyecto por favor, ademas te voy a pedir que desde el .env se cree un usuario administrador admin_email y admin_password" + answers: "Demo y datos falsos (Recomendado)", "Sí, todos con email", "ADMIN_EMAIL / ADMIN_PASSWORD", "No tocarla" → S9, S10. Follow-up task after the server worker: email login, ADMIN_* bootstrap, remove web mock mode.
- **L25** "el frontend no utiliza .env??? Quiero que sepas una cosa, este este repositorio quiero que agregues un readme principal explicando como levantar el frotend y como levantar el backend con paso a paso para probarlo en localhost sin docker. no hables de docker nunca. Lo vamos a desplegar en almalinux, pero eso luego... Ademas, en el readme agrega bloques de .envs asi ```bash para que sea facil copiar y pegar y ademas una instuccion de como crear el .env para backend y frontend..." → S11. Folded into the S9/S10 follow-up task (same files). AlmaLinux deployment deferred.
- **L26** "Recuerda que el proyecto tiene que ser algo simple! Solo vamos a testear los gps!" + answer "Dejarlo como está (Recomendado)" → keep every built feature, add nothing new; README kept short and focused on testing the GPS (real C902 via router port forward to the Mac, optional simulator).
- **L27** S9/S10/S11 delivered: demo mode removed (6f563d8), email login + ADMIN_EMAIL/ADMIN_PASSWORD + env file loading (5d960af), root README + env templates + git-ignored env files (7745fbf). Verified: 236 Rust tests, 79 web tests, build, and the README flow followed on localhost (login by email, device registered, simulator positions at La Paz received, web served). Open: F07 reply and T1 field test need the real device; T8 rollout and T13 drill need the office server. RDD was off (global), so no native review ran.
- **L28** "Haz un guia intuitiva para vincular vehiculos nuevos por favor. es un diseño en la web funcional que sea facil de usar como para que cualuqiera entienda..." → S12, T14: wizard (vehicle → GPS → install → SMS → wait for connection → done), web-only plus a small setup-sms fix (SERVER,0 when the server address is an IP).
- **L29** T14 delivered: wizard verified (96 web tests, typecheck, lint, build); setup SMS uses SERVER,0 for IP addresses (api tests ok). Three worker stalls were caused by the user's internet outage ("Continua por favor, ya tengo internet"). Not yet checked in a real browser against a real device.
