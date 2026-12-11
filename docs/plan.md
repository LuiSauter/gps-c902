# Fleet tracking platform: development plan

We are building our own tracking platform in **Rust** for the dimax C902 4G tracker. It covers **every feature the device offers** and starts with **100 devices**.
The devices connect to our own domain, and we keep every raw packet, so the fleet can move to another backend at any time.

- Device reference and feature IDs (F01–F48): [`c902-device.md`](c902-device.md)
- Task tracking (ODD): [`../odd/tasks/fleet-platform.md`](../odd/tasks/fleet-platform.md)

## 1. Quick path

| Milestone | Tasks | Outcome |
|-----------|-------|---------|
| **M1: Devices online** | T1–T4 | The 100 devices report to our server; positions and status are stored |
| **M2: Control** | T5–T8 | Engine cut, alarms, notifications, bulk device setup |
| **M3: Product** | T9–T12 | API, reports, web app, mobile app |
| **M4: Operations** | T13 | Monitoring, backups, security hardening, migration drill |

Sizes are relative (S/M/L), not calendar estimates. The calendar depends on team size, which is still open (§11).

## 2. Scope

**In scope:** every feature F01–F48 in the device catalog, through the device or computed on the server. Multi-company data model, web and mobile apps, notifications, reports, device provisioning, and migration readiness.

**Out of scope:** features the 8-wire 4G C902 does not have: driver ID (iButton), door input, general output, CAN/OBD, fuel level, temperature, camera, Bluetooth. Other device brands are not in scope either, but the protocol crate keeps the door open for them.

## 3. Architecture

```
C902 ×100 ──TCP GT06 :5023──► gateway (Rust, tokio)
                                 │ ACK login/heartbeat first, then:
                                 ├─► raw_packets (PostgreSQL)          ◄── kept forever-ish: replay + migration
                                 ├─► NATS  gt.<imei>.{login,position,status,alarm,reply}
                                 └◄─ NATS  cmd.<imei> (request/reply)  ◄── commands to devices

worker (Rust) ◄── NATS: decode → positions, status, alarms, rules (geofence, overspeed),
                       trips/stops, reverse geocoding, notifications

api (Rust, axum) ◄──► PostgreSQL + TimescaleDB + PostGIS
   ├─ REST  (web, mobile, integrations)
   └─ WebSocket (live map, live events, command status)

web (React + TypeScript + MapLibre)     mobile (PWA first, then native)
```

### Design rules

1. **The gateway replies to login and heartbeat before anything else.** A slow database must never make devices reconnect.
2. **Store every raw packet** next to its decoded form, so a parser bug can be fixed by reprocessing history.
3. **Order by device time, never by arrival time.** Re-uploaded points (F04) arrive late.
4. **Everything in UTC.** Time zones only apply when displaying.
5. **Commands are records, not button clicks.** Each one is queued, audited and tracked: pending → sent → acknowledged or failed or expired.
6. **The protocol crate is pure.** Bytes in, structs out. No network, no async, no database.
7. **Devices point to our domain, never to an IP** (portability, §9).

## 4. Technology stack

| Layer | Choice |
|-------|--------|
| Language (backend) | Rust (stable), Cargo workspace |
| Async and TCP | `tokio`, `tokio-util` codec, `bytes` |
| CRC | `crc` (`CRC_16_IBM_SDLC` = CRC-16/X-25) |
| HTTP / WebSocket | `axum`, `tower-http` |
| Database | PostgreSQL 16 + TimescaleDB (time series) + PostGIS (geofences, distances), `sqlx` with compile-time checked queries |
| Messaging | NATS (`async-nats`), JetStream for durable event streams |
| Observability | `tracing`, Prometheus metrics, Grafana |
| Testing | `cargo test`, `proptest`, `cargo-fuzz`, `testcontainers` (PostgreSQL, NATS), device simulator |
| Web | React + TypeScript + MapLibre GL + OpenStreetMap tiles (decision D3) |
| Mobile | PWA first, native later (decision D4) |
| Deploy | Docker Compose on one VPS for M1–M3; documented path to multiple nodes |

## 5. Repository layout

```
Cargo.toml                 workspace
crates/
  gt06/                    protocol: frame codec, CRC, packet types, encoder (pure, no I/O)
  domain/                  shared types: Imei, Position, DeviceStatus, Alarm, Command, events
  gateway/                 TCP server, sessions, ACKs, command delivery, raw capture
  worker/                  decoding pipeline, rules, trips, geocoding, notifications
  api/                     axum REST + WebSocket, auth, RBAC
  simulator/               emulates N C902 devices (tests, load, demos)
  provision/               CLI: bulk SMS setup and device registration
migrations/                sqlx migrations
web/                       web app
mobile/                    mobile app / PWA
deploy/                    docker-compose, configs, backups
docs/                      this plan, device reference, ADRs, runbooks
```

## 6. Phases and tasks

Every task follows test-first: fixtures and failing tests first, then code. Each task closes with its acceptance checklist observed, not assumed.

### T1: Field validation on the real device (S): M1

**Goal:** know what our firmware really does before building on it. The vendor document has errors (`c902-device.md` §5) and several alarms have no documented command.

- Minimal capture server (Rust, in `gateway` with a `--capture` mode): ACKs login and heartbeat and logs every frame in hex with a timestamp.
- Point one C902 at it by SMS (`APN`, `SERVER,1,...`).
- Run a test script on a parked vehicle: every SMS command, every alarm, ignition cycles, power cut, relay cut/restore, V3 mode, voltage and ICCID reports, `DWXX`, no-coverage buffering.

**Acceptance**
- [ ] Every ⚙️ feature (F07, F09, F19, F20, F21, F23, F24) is marked confirmed, not supported, or server-side.
- [ ] Login length (`0x0D` vs `0x11`) and the `0x16` alarm ACK behavior are confirmed.
- [ ] Captured traffic is saved as fixtures under `crates/gt06/tests/fixtures/real/`. Data from real vehicles is anonymized before commit.
- [ ] `c902-device.md` is updated with the results.

### T2: Protocol crate `gt06` (M): M1

- Frame codec for `78 78` and `79 79`, CRC-16/X-25, resynchronization after garbage bytes.
- Decoders: `0x01`, `0x12`, `0x22`, `0x13`, `0x16`, `0x15`, `0x1A`, `0x94` (`0x00`, `0x0A`). Unknown packet types become `Unknown { proto, bytes }`, never a panic.
- Encoders: ACKs, `0x80` commands, `0x1A` address response.
- Typed command builder for every command in §4 of the device reference.
- Simulator crate (`simulator`) built on the same encoder.

**Acceptance**
- [ ] Every verified example in `c902-device.md` §5 is a passing test. The corrupt page-11 example is rejected.
- [ ] Southern and western coordinates decode as negative.
- [ ] `proptest` round-trips encode → decode for every packet type.
- [ ] `cargo-fuzz` runs on the decoder for at least 1 hour without a panic.
- [ ] T1 real-traffic fixtures decode.

### T3: Gateway (M): M1

- TCP listener; one task per connection; session keyed by IMEI after login.
- ACK login and heartbeat within 5 s (target: under 100 ms p99).
- Unknown IMEIs still get ACKs (protocol rule 7) but are quarantined, not stored as fleet data.
- Raw packet capture, publish to NATS, online/offline state with last-seen.
- Command delivery: receive on `cmd.<imei>`, send a `0x80` with a server flag, match the `0x15` reply by flag, time out.
- Optional **tee mode**: forward raw traffic to a second backend (§9).

**Acceptance**
- [ ] The simulator holds 10,000 concurrent devices on one instance with ACK p99 under 100 ms.
- [ ] With the database down, devices stay connected and still get ACKs.
- [ ] A device reconnecting under the same IMEI replaces its old session cleanly.
- [ ] Integration tests against real PostgreSQL and NATS (testcontainers).

### T4: Storage and decoding pipeline (M): M1

- Schema: tenants, users, vehicles, devices (IMEI, ICCID, SIM phone, vehicle), raw_packets, positions, device_status, events, commands, geofences, rules, notifications.
- `positions` and `device_status` are TimescaleDB hypertables with compression. Positions carry a PostGIS point, device time and server time.
- The worker decodes NATS events into tables, idempotently, keyed by IMEI + device time + serial.
- LBS fallback position from a cell database (OpenCellID import, decision D7).
- Status data: ACC, odometer, external voltage, battery, signal, charging, satellites, ICCID.

**Features:** F01, F02, F03, F04, F13, F33–F40.

**Acceptance**
- [ ] Re-uploaded points are stored in device-time order and flagged.
- [ ] Replaying the same raw packets twice produces no duplicates.
- [ ] A `reprocess` command rebuilds positions from raw packets.

### T5: Commands and remote configuration (M): M2

- Typed command API: engine cut / restore, report intervals, each alarm on/off with mode, V3 mode, voltage report, ICCID report, odometer unit, time zone, center numbers, anti-jamming, reboot, status/params/version queries, position query (`DWXX`). Raw text commands are admin-only.
- States: pending → sent → acknowledged / failed / expired. Commands for offline devices wait in the queue until the device reconnects or the command expires.
- **Engine-cut safety:** refuse when the last known speed is above the threshold (decision D10), require double confirmation in the UI, and record who, when, speed and device reply.
- Device configuration profile per vehicle, applied as a batch of commands; drift check through `PARAM#`.

**Features:** F06, F08–F12 (config), F25 (config), F26 (config), F27–F30, F41–F46.

**Acceptance**
- [ ] Each command type has a test from builder to `0x80` bytes to a parsed `0x15` reply.
- [ ] A cut above the speed threshold is refused and audited.
- [ ] The cut state (F29) shows from the next heartbeat.

### T6: Alarms and rules (M): M2

- Device alarms: power cut, vibration, ignition on/off, SOS, internal battery low, jammer, plus the ones T1 confirms (external low voltage, removal, harsh acceleration/braking).
- Server rules: overspeed per vehicle and per zone (F19), geofence enter/exit with PostGIS polygons and circles (F20), low vehicle battery from voltage reports (F21 if the device does not send it).
- Event lifecycle: open → acknowledged → closed, with who and when.
- Reverse geocoding (F48) and the `0x1A` address response (F07).
- Engine hours, stops and idle time (F47).

**Features:** F07, F14–F25, F47, F48.

**Acceptance**
- [ ] Every alarm code in `c902-device.md` §5 maps to an event type, with a test.
- [ ] Geofence and overspeed rules run on captured trips and match expected events.
- [ ] Duplicate alarms (the device repeats them) produce one event.

### T7: Notifications (S): M2

- Channels: web push, mobile push, email; WhatsApp as decision D5.
- Per-tenant routing: which event goes to whom, quiet hours, escalation when nobody acknowledges.
- Device-side SMS/call alarms (F26, F32) configured through T5. Default: GPRS only (`M=0`), so the platform sends notifications.

**Features:** F18, F26, F32 (configuration), all alarm notifications.

**Acceptance**
- [ ] SOS reaches every configured recipient, and escalation fires after the timeout.

### T8: Bulk provisioning (S): M2

- `provision` CLI: from a CSV (IMEI, ICCID, SIM phone, vehicle), send the SMS setup sequence (`APN`, `SERVER,1,<our domain>`, `TIMER`, alarms, `SZCS#GT06SEL=1`, `GT06IEXVOL`, `GT06ICCID`, `CENTER`), register the device, then wait for the first login.
- SMS channel per decision D6. Until then, setup by phone, following the runbook.
- Moving devices off the vendor platform (gps16888) onto our domain.

**Features:** F05 (SMS tooling), F41, F42, F43, F26.

**Acceptance**
- [ ] A new device goes from box to online in the platform with one CLI run plus physical install.
- [ ] A dry-run mode prints the SMS sequence without sending it.

### T9: API and real time (M): M3

- Auth (JWT plus refresh), tenants, users, roles: viewer, operator, can cut engine, admin.
- Endpoints:

| Area | Endpoints |
|------|-----------|
| Devices | `GET/POST/PATCH /devices`, `GET /devices/{id}/status` |
| Positions | `GET /devices/{id}/positions?from&to`, `GET /devices/{id}/last` |
| Trips | `GET /devices/{id}/trips`, `GET /devices/{id}/stops` |
| Commands | `POST /devices/{id}/commands`, `GET /commands/{id}` |
| Events | `GET /events`, `POST /events/{id}/ack` |
| Geofences / rules | CRUD `/geofences`, `/rules` |
| Reports | `GET /reports/{type}` |
| Notifications | CRUD `/notification-rules` |
| Live | `WS /ws`: positions, events, command status |

- OpenAPI spec generated from the code.

**Acceptance**
- [ ] A user never sees another tenant's data (tested on every endpoint).
- [ ] Only the "can cut engine" role can send F27.

### T10: Reports (S): M3

- Trips, stops, engine hours, distance (odometer and GPS), overspeed, alarms, geofence visits. Export to CSV, XLSX and PDF.
- TimescaleDB continuous aggregates for daily summaries.

**Features:** F02, F34, F47, F19/F20 reports.

### T11: Web app (L): M3

- Live map with clustering, vehicle list with status (online, ACC, battery, signal, cut state).
- Route playback, geofence editor, events inbox, command panel with double confirmation for engine cut, reports, user admin.
- "Listen to cabin" button that calls the device SIM (F31): only if decision D8 enables it, with a legal notice.

### T12: Mobile app (M): M3

- PWA first: live map, alerts, push notifications, engine cut with confirmation, SOS inbox. Native app per decision D4.

### T13: Operations, security and migration readiness (M): M4

- Monitoring: connected devices, packets/s, CRC errors, ACK latency, queue depth, offline devices. Alerts to the ops team.
- Daily PostgreSQL backups with a restore test; raw packet retention per decision D9.
- Security hardening (§8) and a run of the migration drill (§9).
- Runbooks: device offline, engine cut failed, restore from backup, DNS failover.

## 7. Feature coverage

Every device feature maps to at least one task.

| Feature IDs | Tasks |
|-------------|-------|
| F01 real-time tracking | T3, T4, T9, T11, T12 |
| F02 history and playback | T4, T10, T11 |
| F03 LBS fallback | T4 |
| F04 offline buffering | T3, T4 |
| F05 SMS location link | T8 (runbook), T1 (verify) |
| F06 position query over GPRS | T5 |
| F07 address query | T1, T6 |
| F08–F12 reporting modes | T1, T5 |
| F13 heartbeat | T3, T4 |
| F14–F18 device alarms | T5 (config), T6, T7 |
| F19 overspeed, F20 geofences | T6, T10, T11 |
| F21–F24 voltage, battery, removal, harsh driving | T1, T6 |
| F25 anti-jamming | T5, T6 |
| F26 alarm mode and center numbers | T5, T7, T8 |
| F27–F30 engine cut/restore, cut state, reboot | T5, T9, T11, T12 |
| F31 remote listening | T11 (if D8) |
| F32 SOS call | T5, T7 |
| F33–F40 status data | T4, T11 |
| F41–F46 configuration | T5, T8 |
| F47 engine hours and stops | T6, T10 |
| F48 addresses | T6 |

## 8. Non-functional requirements and security

| Requirement | Target |
|-------------|--------|
| Launch fleet | 100 devices |
| Design headroom | 10,000 devices per gateway instance without redesign |
| ACK latency | p99 under 100 ms (device limit: 5 s) |
| Live map delay | Under 2 s from packet to screen |
| Time | UTC in storage |
| Availability (M1–M3) | One VPS; gateway restarts cost one reconnect per device |

**Security**
- The GT06 protocol has no authentication or encryption. Mitigations: an IMEI allowlist, quarantine for unknown IMEIs, plausibility filters (impossible jumps or speeds), and per-IP connection limits.
- API over TLS, RBAC, audit log for every command and every configuration change.
- Change default passwords (vendor platform `123456`, command password `000000` if the firmware allows it). Test whether the device accepts SMS commands from numbers that are not center numbers (T1).
- Data-only SIMs or SIM numbers that are never published.
- Secrets outside the repository. Personal data (positions of people) handled under local privacy law.

## 9. Portability: moving the fleet to another backend

Requirement: the 100 devices must be able to move to another backend.

1. **Devices point to a domain we own** (`SERVER,1,gps.<our-domain>,5023,0#`), with a DNS TTL of 300 s. Migrating means changing one DNS record.
2. **The port never changes.** Any new backend must listen for GT06 on the same port. Traccar, Wialon and most commercial platforms already speak GT06.
3. **SIM cards are in our company's name**, not the vendor's.
4. **Raw packets are kept**, so any new system can rebuild history from them. Exports: SQL dump, CSV/Parquet of positions and events, GeoJSON of geofences.
5. **Tee mode in the gateway** forwards live traffic to the new backend in parallel. We compare both, then switch DNS. No downtime.

**Migration drill (T13):** stand up Traccar, tee traffic to it for a day, compare positions, and document the result.

## 10. Testing strategy

| Level | What |
|-------|------|
| Unit | `gt06` fixtures (vendor examples plus real traffic), rule logic, command builders |
| Property / fuzz | `proptest` round-trips, `cargo-fuzz` on the decoder |
| Integration | gateway + worker + api against real PostgreSQL/TimescaleDB/PostGIS and NATS (testcontainers) |
| Simulation | `simulator`: scripted trips, alarms, offline buffering, 10,000-device load |
| Field | T1 script, repeated on every firmware change |

## 11. Open decisions

Each one has a default, so work is not blocked. Only **D1** is needed before T1 can start.

| ID | Decision | Default if no answer |
|----|----------|----------------------|
| **D1** | Server and domain for the devices | **Decided:** own office server with a public IP + `gps.nextlogsrl.com` (DNS record pending; forward TCP 5023) |
| D2 | Own fleet only, or a product for clients | Multi-tenant data model from day one (cheap now, expensive later) |
| D3 | Web frontend technology | React + TypeScript + MapLibre (a Rust frontend such as Leptos is possible but slows UI work) |
| D4 | Mobile | PWA first; native (Flutter) when needed |
| D5 | WhatsApp notifications | Phase 2 through the Meta Cloud API (cost per conversation) |
| D6 | SMS channel for provisioning | Phone by hand for the pilot; USB GSM modem or operator API for 100 devices |
| D7 | Maps, addresses, cell database | Hosted OSM tiles (e.g. MapTiler), self-hosted Nominatim, OpenCellID import |
| D8 | Enable remote listening (F31) | Disabled until legal review |
| D9 | Data retention | Raw packets 180 days, positions indefinitely (compressed) |
| D10 | Engine-cut speed threshold | Refuse above 20 km/h |
| D11 | Team size and dates | Needed to turn sizes into a calendar |

## 12. Risks

| Risk | Mitigation |
|------|------------|
| Firmware differs from the document | T1 first; raw capture; real fixtures |
| Engine cut while driving | Speed guard, double confirmation, role restriction, audit |
| Jammer false positive cuts fuel | `JAMMER` off by default; enable per vehicle with justification |
| Device spoofing (no protocol authentication) | Allowlist, plausibility filters, quarantine |
| Vendor lock (gps16888, vendor SIMs) | Own domain and own SIMs before rollout (T8) |
| Small backup battery (≈1–2 h) | Power-cut alarm with high priority; installer hides the device well |
| Weak cell database coverage in the region | LBS marked as approximate; GPS preferred |
| Single VPS is a single point of failure | Backups and runbooks in M1–M3; multi-node path documented |
| Privacy and legal (employee tracking, listening) | D8, privacy notice, access audit |
