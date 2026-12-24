# Fleet tracking platform: development plan

A fast, lean build of our own tracking platform for **Nextlog's own fleet** of **100 dimax C902** trackers in **Bolivia**.
It covers **every feature the device offers**, with a **Rust** backend and a **web-only** frontend (React + TypeScript). It is built by one developer with AI assistance and runs on **our office server**.
The devices connect to `gps.nextlogsrl.com`, and every raw packet is kept, so the fleet can move to another backend at any time.

- Device reference and feature IDs (F01–F48): [`c902-device.md`](c902-device.md)
- Task tracking (ODD): [`../odd/tasks/fleet-platform.md`](../odd/tasks/fleet-platform.md)

## 1. Quick path

| Milestone | Tasks | Outcome |
|-----------|-------|---------|
| **M1: Devices online** | T2 → T1a (bench) → T3 → T4 → T1b (vehicle) | One C902 on the bench, then in a vehicle, reporting to our server; positions and status stored |
| **M2: Usable web** | T9 → T11 → T5 | Login, live map, history, vehicle status, engine cut and all remote configuration |
| **M3: Alerts and reports** | T6 → T7 → T10 | Every alarm, geofences, overspeed, browser notifications, reports |
| **M4: Fleet rollout** | T8 → T13 | 100 devices registered and configured, backups, monitoring, migration drill |

Each milestone ends with something usable on the real fleet. Sizes are relative (S/M/L); there is no calendar yet.

## 2. Decisions

| ID | Decision | Answer |
|----|----------|--------|
| D1 | Server and domain | Office server (AlmaLinux 9, native systemd install) with a **static** public IP; `gps.nextlogsrl.com` (DNS record still to be created) |
| D2 | Who uses it | **Own fleet only.** Single company, no multi-tenant model |
| D3 | Web frontend | **React + TypeScript** (Vite) + MapLibre GL, served by the Rust server |
| D4 | Mobile | **Web only.** Responsive layout, so it also works on a phone browser. No native app |
| D5 | Notification channels | **Browser push + in-app alerts.** No email, WhatsApp or device SMS |
| D6 | First-time device setup | **2 SMS per device sent by hand** (APN and server). The platform sends everything else over the internet (§7) |
| D7 | Maps, addresses, cell database | MapLibre + hosted OSM-based tiles (MapTiler free tier); public Nominatim with a local cache (our volume is small); OpenCellID data for Bolivia (MCC 736). *Default, change if needed* |
| D8 | Remote cabin listening (F31) | **Included**, with a legal notice in the UI. Get legal advice on Bolivian law before using it with employees |
| D9 | Data retention | Raw packets 180 days; positions kept indefinitely. *Default* |
| D10 | Engine-cut speed limit | Refuse above 20 km/h. *Default* |
| D11 | Team | One developer + AI (el Gentleman) |
| D12 | Architecture | **One Rust server binary** (gateway + processing + API + web), PostgreSQL, no message broker. Chosen because of D2, D11 and "fast" |
| D13 | Database extensions | No PostGIS or TimescaleDB. 100 devices fit plain PostgreSQL; geofence math runs in Rust |
| D14 | API contract | [`api.md`](api.md) is the single contract between the server (T9) and the web app (T11) |
| D15 | Web UI language | Spanish UI copy (Bolivian operators), kept in one module for easy editing |

## 3. Scope

**In scope:** every feature F01–F48 in the device catalog, either through the device or computed on the server. Also: a web app, browser notifications, reports, device registration with automatic configuration, and migration readiness.

**Out of scope:**
- Features the 8-wire 4G C902 does not have: driver ID (iButton), door input, general output, CAN/OBD, fuel level, temperature, camera, Bluetooth.
- Multi-company accounts, native mobile apps, email, WhatsApp, other device brands.

## 4. Architecture

```
C902 ×100 (Entel / Tigo / Viva)
   │ TCP GT06, port 5023
   ▼
gps.nextlogsrl.com ── office router (static IP) ── forwards 5023, 443 and 80 to the office server
                                                      │
┌─────────────────────────── fleet-server (one Rust binary) ───────────────────────────┐
│ gateway     TCP sessions, ACK login/heartbeat first, raw capture, command delivery   │
│ pipeline    decode → positions, status, alarms → rules (geofence, overspeed, trips)  │
│ api         axum REST + WebSocket (live map, events, command status), web push      │
│ web         serves the built React app                                              │
└───────────────────────────────────────────┬──────────────────────────────────────────┘
                                            ▼
                                   PostgreSQL
Caddy in front of port 443: automatic HTTPS certificate for gps.nextlogsrl.com
```

Modules talk through in-process `tokio` channels. If we ever need to split the binary, the channel boundaries become network boundaries. Until then there is one thing to deploy, one thing to monitor, and one log.

### Design rules

1. **The gateway replies to login and heartbeat before anything else.** A slow database must never make devices reconnect.
2. **Every raw packet is stored** next to its decoded form, so a parser bug can be fixed by reprocessing.
3. **Order by device time, never by arrival time.** Re-uploaded points (F04) arrive late.
4. **Store UTC; display Bolivia time** (`America/La_Paz`, UTC−4, no daylight saving).
5. **Commands are records:** queued, audited and tracked: pending → sent → acknowledged, failed or expired.
6. **The `gt06` crate is pure.** Bytes in, structs out. No network, no database.
7. **Devices point to the domain, never to the IP.**

## 5. Technology stack

| Layer | Choice |
|-------|--------|
| Backend | Rust stable, Cargo workspace |
| Async and TCP | `tokio`, `tokio-util` codec, `bytes` |
| CRC | `crc` (`CRC_16_IBM_SDLC` = CRC-16/X-25) |
| HTTP / WebSocket | `axum`, `tower-http` |
| Database | PostgreSQL (14+), `sqlx` with migrations and runtime-checked queries (no database needed to compile) |
| Geometry | Geofences stored as JSON; `geo` crate for checks in memory (no PostGIS: one less extension on the office server) |
| Web push | `web-push` crate (VAPID) |
| Auth | Session cookies, `argon2` password hashes |
| Observability | `tracing` logs, a `/metrics` endpoint (Prometheus format) |
| Testing | `cargo test`, `proptest`, `cargo-fuzz`, a local PostgreSQL server for integration tests (`FLEET_TEST_DATABASE_URL`), device simulator |
| Frontend | React + TypeScript + Vite + MapLibre GL, TanStack Query |
| Deploy | Native install on the office Linux server: systemd service, PostgreSQL, Caddy |

## 6. Repository layout

```
Cargo.toml                 workspace
crates/
  gt06/                    protocol: frame codec, CRC, packet types, encoders, typed commands (pure)
  gateway/                 device TCP sessions, ACKs, command delivery, capture and tee modes
  store/                   PostgreSQL schema, migrations, repository
  rules/                   pure business logic: alarms, geofences, overspeed, trips, reports
  server/                  fleet-server binary: wires gateway + store + rules, pipeline, api, web serving
  simulator/               emulates C902 devices (tests, load, demos without a vehicle)
migrations/                sqlx migrations
web/                       React + TypeScript app
deploy/                    systemd units, Caddyfile, env template, backup scripts, install guide
docs/                      plan, device reference, runbooks
```

## 7. First-time device setup (D6)

A new C902 does not know where to connect, and the internet cannot reach it until it connects. So **only 2 SMS per device** are sent by hand, from any phone, to the number of the device's SIM:

```
APN,<operator APN>,,#
SERVER,1,gps.nextlogsrl.com,5023,0#
```

From the moment the device connects, **the platform sends the rest over the internet**: intervals, alarms, V3 protocol, voltage report, ICCID, time zone and center numbers. That is the configuration profile in T5. For 100 devices this is 200 SMS and a checklist. The web shows the exact SMS text for each device.

Optional: ask the vendor (dimax) to ship the devices with the server already configured.

## 8. Tasks

Every task follows test-first: fixtures and failing tests first, then code. Each task closes only with its acceptance checklist observed.

### T1: Field validation on the real device (S): M1

**Goal:** know what our firmware really does before building on it. The vendor document has errors, and seven features have no documented command.

- A capture mode in `fleet-server` (`--capture`): ACKs login and heartbeat and logs every frame in hex with a timestamp.
- Infrastructure prerequisite: DNS `gps.nextlogsrl.com` → office IP, and router forwarding TCP 5023 to the server.
- Point one C902 at it with the 2 setup SMS.
- Confirm the Bolivian operator, APN, LTE coverage and MCC/MNC values.

T1 runs in two stages, because the device is not installed in a vehicle yet:

**T1a: bench test (no vehicle needed).** Parts: a 12 V power supply (at least 1 A) or a 12 V battery, the 2 A fuse, a switch, a 12 V relay or LED, and a data SIM without a PIN. Keep the device next to a window so it gets a GPS fix.

| Wire | Bench connection | What it tests |
|------|------------------|---------------|
| Red (through the fuse) / Black | 12 V supply + / − | Power, login, heartbeat |
| Orange | 12 V + through the switch | Ignition on/off (F11, F16, F17, F33) |
| Yellow | Relay coil (other side to 12 V +) or LED | Engine cut and restore (F27–F29); you hear the relay click |
| SOS / microphone | The kit accessories | SOS (F18), listening call (F31) |

Also on the bench: shake the device (vibration, F15); unplug the supply (power cut and battery backup, F14, F22); test every SMS command, V3 mode, voltage and ICCID reports, `DWXX`, and the time zone.

**T1b: vehicle test (after installation).** Driving: speed and overspeed, heading-change points, odometer, harsh acceleration and braking, real vehicle battery voltage, buffering when out of coverage, and the engine cut with the vehicle stopped.

T2 does not need the device at all. It is built on the vendor examples and the simulator, and the T1 fixtures are added when they exist.

**Acceptance**
- [ ] F07, F09, F19, F20, F21, F23 and F24 are each marked confirmed, not supported, or server-side in `c902-device.md`.
- [ ] Login length (`0x0D` vs `0x11`) and the `0x16` alarm ACK behavior are confirmed.
- [ ] Whether the device accepts SMS commands from numbers that are not center numbers is known.
- [ ] Captured traffic is saved as anonymized fixtures in `crates/gt06/tests/fixtures/real/`.

### T2: Protocol crate `gt06` + simulator (M): M1

- Frame codec for `78 78` and `79 79`, CRC-16/X-25, resynchronization after garbage bytes.
- Decoders: `0x01`, `0x12`, `0x22`, `0x13`, `0x16`, `0x15`, `0x1A`, `0x94` (`0x00`, `0x0A`). Unknown packets become `Unknown { proto, bytes }`, never a panic.
- Encoders: ACKs, `0x80` commands, `0x1A` address response. Typed builder for every command in `c902-device.md` §4.
- `simulator` crate: scripted trips, alarms and offline buffering, built on the same encoder.

**Acceptance**
- [ ] Every verified example in `c902-device.md` §5 passes; the corrupt page-11 example is rejected.
- [ ] Bolivian coordinates (south, west) decode as negative.
- [ ] `proptest` round-trips every packet type; `cargo-fuzz` runs on the decoder without a panic.
- [ ] T1 real-traffic fixtures decode.

### T3: Gateway (M): M1

- TCP listener, one task per connection, session keyed by IMEI.
- ACK login and heartbeat (target under 100 ms; device limit 5 s).
- Unknown IMEIs still get ACKs (protocol rule 7) but are quarantined.
- Raw packet capture, online/offline state and last-seen.
- Command delivery: a `0x80` with a server flag, the `0x15` reply matched by flag, then a timeout.
- Tee mode: forward raw traffic to a second backend (§11).

**Acceptance**
- [ ] The simulator holds 1,000 concurrent devices (10× the fleet) with ACKs under 100 ms.
- [ ] With the database down, devices stay connected and still get ACKs.
- [ ] A reconnect under the same IMEI replaces the old session cleanly.

### T4: Storage and decoding pipeline (M): M1

- Schema: users, vehicles, devices (IMEI, ICCID, SIM phone, vehicle, config profile), raw_packets, positions (device time, server time, lat/lon, speed, course, satellites, fix, ACC, mileage, cell, re-upload flag, GPS/LBS source), device_status, events, commands, geofences, rules, push_subscriptions.
- Idempotent inserts keyed by IMEI + device time + serial. A `reprocess` command rebuilds everything from raw packets.
- LBS fallback position from OpenCellID data for MCC 736.

**Features:** F01–F04, F13, F33–F40.

**Acceptance**
- [ ] Re-uploaded points are stored in device-time order and flagged.
- [ ] Replaying the same raw packets twice creates no duplicates.

### T9: API and real time (M): M2

- Login with session cookies. Two roles: **viewer** and **operator** (only operators can cut the engine).
- Endpoints:

| Area | Endpoints |
|------|-----------|
| Devices | `GET/POST/PATCH /api/devices`, `GET /api/devices/{id}/status` |
| Positions | `GET /api/devices/{id}/positions?from&to`, `GET /api/devices/{id}/last` |
| Trips | `GET /api/devices/{id}/trips`, `GET /api/devices/{id}/stops` |
| Commands | `POST /api/devices/{id}/commands`, `GET /api/commands/{id}` |
| Events | `GET /api/events`, `POST /api/events/{id}/ack` |
| Geofences / rules | CRUD `/api/geofences`, `/api/rules` |
| Reports | `GET /api/reports/{type}` |
| Push | `POST /api/push/subscribe` |
| Live | `WS /api/ws`: positions, events, command status |

**Acceptance**
- [ ] Every endpoint rejects requests without a session.
- [ ] Only operators can send F27.

### T11: Web app (L): M2

- Live map with every vehicle and its status: online, ignition, speed, battery, signal, cut state.
- Route playback, vehicle detail, device admin (including the setup SMS text per device), users.
- Command panel: engine cut and restore with double confirmation, plus all remote configuration.
- Geofence editor, events inbox, reports.
- "Listen to cabin" button (F31): calls the device SIM from a phone, with a legal notice.
- Responsive layout for phone browsers.

### T5: Commands and remote configuration (M): M2

- Typed commands: engine cut and restore, report intervals, each alarm on/off with mode, V3 mode, voltage report, ICCID report, odometer unit, time zone (`GMT,W,4,0#`, verify in T1), center numbers, anti-jamming, reboot, status/parameter/version queries, position query (`DWXX`). Raw text commands are operator-only and audited.
- Commands for offline devices wait until the device reconnects or the command expires.
- **Engine-cut safety:** refuse above D10, double confirmation, audit (who, when, speed, device reply).
- **Configuration profile:** applied automatically on first login and whenever it changes; drift check through `PARAM#`.

**Features:** F06, F08–F12, F25, F26, F27–F30, F32, F41–F46.

**Acceptance**
- [ ] Each command type is tested from builder to `0x80` bytes to a parsed `0x15` reply.
- [ ] A cut above the speed limit is refused and audited.
- [ ] A new device receives its full profile on first login without manual steps.

### T6: Alarms and rules (M): M3

- Device alarms: power cut, vibration, ignition on/off, SOS, internal battery low, jammer, and the ones T1 confirms.
- Server rules: overspeed per vehicle (F19), geofence enter/exit (F20), low vehicle battery from voltage reports (F21 fallback).
- Event lifecycle: open → acknowledged, with who and when. Duplicate alarms collapse into one event.
- Reverse geocoding with cache (F48), `0x1A` address response (F07), engine hours, stops and idle time (F47).

**Features:** F07, F14–F25, F47, F48.

### T7: Notifications (S): M3

- Browser push (works on desktop and on Android; iPhone needs the site added to the home screen).
- In-app alert banner with sound for SOS, power cut and engine cut.
- Device-side SMS/call alarms off by default (`M=0`). The SOS call (F32) can be enabled per vehicle through the profile.

### T10: Reports (S): M3

Trips, stops, engine hours, distance, overspeed, alarms and geofence visits, with CSV and XLSX export.

### T8: Fleet rollout (S): M4

- Bulk device registration from CSV (IMEI, ICCID, SIM phone, vehicle).
- Per-device setup checklist: 2 SMS, physical install, first login, profile applied.
- Move any device off the vendor platform (gps16888) onto our domain.

### T13: Operations, security and migration drill (M): M4

- Daily PostgreSQL backups **copied outside the office**, with a tested restore.
- A UPS for the server and the router.
- An alert to the operator when the server or the internet link is down (an external uptime check).
- Monitoring of connected devices, packets/s, CRC errors, ACK latency and offline devices.
- Security hardening (§10) and the migration drill (§11).
- Runbooks: device offline, engine cut failed, server restore, office internet outage.

## 9. Feature coverage

Every device feature maps to at least one task.

| Feature IDs | Tasks |
|-------------|-------|
| F01 real-time tracking | T3, T4, T9, T11 |
| F02 history and playback | T4, T10, T11 |
| F03 LBS fallback | T4 |
| F04 offline buffering | T3, T4 |
| F05 SMS location link | T1 (verify), T8 (runbook) |
| F06 position query over GPRS | T5 |
| F07 address query | T1, T6 |
| F08–F12 reporting modes | T1, T5 |
| F13 heartbeat | T3, T4 |
| F14–F18 device alarms | T5 (config), T6, T7 |
| F19 overspeed, F20 geofences | T6, T10, T11 |
| F21–F24 voltage, battery, removal, harsh driving | T1, T6 |
| F25 anti-jamming | T5, T6 |
| F26 alarm mode and center numbers | T5, T7 |
| F27–F30 engine cut/restore, cut state, reboot | T5, T9, T11 |
| F31 remote listening | T11 |
| F32 SOS call | T5, T7 |
| F33–F40 status data | T4, T11 |
| F41–F46 configuration | T5, T8 |
| F47 engine hours and stops | T6, T10 |
| F48 addresses | T6 |

## 10. Non-functional requirements and security

| Requirement | Target |
|-------------|--------|
| Fleet | 100 devices; tested with 1,000 simulated |
| ACK latency | Under 100 ms (device limit: 5 s) |
| Live map delay | Under 2 s from packet to screen |
| Office outage | Devices buffer positions and re-upload; no data loss, no live map or commands meanwhile |

**Security**
- GT06 has no authentication or encryption. Mitigations: an IMEI allowlist, quarantine for unknown IMEIs, plausibility filters (impossible jumps or speeds), connection limits per IP.
- The web is exposed to the internet: HTTPS only (Caddy), strong passwords, login rate limiting, audit log for commands and configuration.
- Only ports 80 (certificate validation and redirect), 443 and 5023 are open on the router. PostgreSQL is never exposed. See [`config.md`](config.md).
- Change default passwords: vendor platform `123456`, and the command password `000000` if the firmware allows it.
- Data-only SIMs, or SIM numbers that are never published.

## 11. Portability: moving the fleet to another backend

1. Devices point to `gps.nextlogsrl.com`, never to the IP. Use a DNS TTL of 300 s. Moving means changing one DNS record.
2. The port (5023) never changes. Traccar, Wialon and most platforms speak GT06.
3. SIM cards are in Nextlog's name.
4. Raw packets are kept, so any new system can rebuild history. Exports: SQL dump, CSV of positions and events, GeoJSON of geofences.
5. Tee mode forwards live traffic to the new backend in parallel. Compare, then switch DNS. No downtime.

**Migration drill (T13):** tee traffic to a Traccar instance for a day, compare positions, and document the result.

## 12. Testing strategy

| Level | What |
|-------|------|
| Unit | `gt06` fixtures (vendor examples plus real traffic), rules, command builders |
| Property / fuzz | `proptest` round-trips, `cargo-fuzz` on the decoder |
| Integration | `fleet-server` against a local PostgreSQL server (one scratch database per test, `FLEET_TEST_DATABASE_URL`) and the simulator |
| End-to-end | Simulator trip → live map → alarm → push notification |
| Field | The T1 script, repeated on every firmware change |

## 13. Risks

| Risk | Mitigation |
|------|------------|
| Firmware differs from the document | T1 first; raw capture; real fixtures |
| Engine cut while driving | Speed limit, double confirmation, operator role, audit |
| Jammer false positive cuts fuel | Anti-jamming is never enabled: every profile sends `JAMMER,OFF#` and no setting can turn it on |
| Office power or internet outage | UPS, external uptime alert, device-side buffering |
| Office server disk failure | Off-site daily backups with tested restore |
| Device spoofing (no protocol authentication) | Allowlist, plausibility filters, quarantine |
| Vendor lock (gps16888, vendor SIMs) | Own domain and SIMs before rollout (T8) |
| Small backup battery (≈1–2 h) | Power-cut alarm with high priority; hide the device well |
| Weak cell database coverage in Bolivia | LBS shown as approximate; GPS preferred |
| Legal exposure from cabin listening | Legal notice in the UI, legal advice before use, access audit |
| One developer (bus factor) | Plan, ODD document, runbooks and tests kept in the repo |
