# manual-vehicle-control

Vehicle control (fuel or engine cut and restore, relay, anti-jamming cut) is never automatic or parameterized: only an operator triggers it, with explicit confirmation, while the device is online. Then deploy to production with a backup.
Branch `feat/manual-vehicle-control`, on top of local `main` 8e276eb (navigation-events and realistic-tracking, not pushed). Parent session owns this file; workers read until `## Log`.

## Specs

- **S1** "quiero que sea bien preciso por favor!"
- **S2** "no quiero parametros para bloquear o mandar instrucciones al gps o vehiculo como apagar el motor o combustible... automatico, no no, eso no deberia ser automatico o parametrizado, deberian ser accionado manualmente con confirmacion..."
- **S3** Approved deployment plan ("Si, me parece bien"): complete the pending review, back up the production database right before deploying, publish `main` and deploy in Coolify, verify the real car keeps reporting and the events appear.

## Tasks

- **T1** S1, S2: remove every automatic or parameterized vehicle-control path (L3). Route: writer. Risk: item 1 (migration rewrites stored device profiles), item 2 (engine-cut guards). Commit: ed7c0f9 (own slice).
- **T2** S2: independent verify of T1. Route: gentle-ai-verify. Commit: none. Verdict: GREEN, no blockers (L5).
- **T3** S3: review, production backup, push, Coolify deploy, live verification with the real car. Route: parent. Commit: closes the feature.

## Log

- **L1** User message, verbatim: "Si, me parece bien y quiero que sea bien preciso por favor! no quiero parametros para bloquear o mandar instrucciones al gps o vehiculo como apagar el motor o combustible... automatico, no no, eso no deberia ser automatico o parametrizado, deberian ser accionado manualmente con confirmacion..."
- **L2** Parent findings (2026-12-24), gaps against S2:
  - G1 `profile.jammer` (stored in each device's JSON config profile, default false, `crates/store/src/models.rs:288`) is applied automatically with the profile as `set_jammer` (`crates/api/src/commands.rs:419`); when true the device sends `JAMMER,ON#`, and the C902 then **cuts fuel automatically** on jamming (`docs/c902-device.md:91`, F25). The web exposes it as the checkbox "Detección de inhibidor (jammer)" (`web/src/components/ProfileEditor.tsx:246-261`). `set_jammer` is also a manual command kind (`commands.rs:39`, `:328`).
  - G2 Command kind `raw` (operator "Comando de texto", `commands.rs:367`, `web/src/components/CommandPanel.tsx:78-101`) accepts any text, so `RELAY,1#`, `DYD,000000#`, `RELAY,0#`, `HFYD,…#` or `JAMMER,ON#` bypass the cut confirmation and the speed guard.
  - G3 Commands for offline devices stay `pending` until reconnect or 24 h expiry (`docs/api.md:144`), so an `engine_cut` or `engine_restore` can execute automatically hours later.
  - G4 `engine_restore` needs no `{"confirm": true}` at the API (`commands.rs:277`); only the web asks (`CommandPanel.tsx:50`).
  - Kept on purpose: `settings.engine_cut_max_speed_kmh` and `rules::check_engine_cut` only **refuse** a cut while the vehicle moves; they never send anything. Navigation events and every other rule only create events; none sends a command (parent grep of `Command::Relay|FuelCut|FuelRestore|Jammer` in crates/api, server, rules, gateway: only the operator command handler).
- **L4** T1 evidence (writer): RED api 6, store 2, server 3, web 7 failing before the change; GREEN `cargo test -p store -p api -p server -p gateway`, web typecheck, lint and 133 tests (parent re-ran web: 29 files, 133 passed). Writer choices accepted: `jammer` sent in a profile body is ignored like other unknown keys (200, nothing stored, no commands); the web shows a Spanish message for the raw refusal; the online check runs before the speed guard; the raw rule matches the leading command word only. Parent updated docs/plan.md and docs/field-test.md so nothing describes enabling JAMMER.
- **L5** Independent verify of ed7c0f9 (baseline d987037): every L3 item met; `cargo test -p store -p api -p server -p gateway` all ok (store 32, api 62, server 26, gateway 21); migration 0004 on real PostgreSQL removes `jammer` from profiles and the default, keeps other values, marks only applied `jammer: true` devices pending; exhaustive search found no path sending RELAY, DYD, HFYD, JAMMER,ON or engine commands without an operator request with `confirm: true` while online; engine commands never written after timeout, disconnect, reconnect or restart. No blockers.
- **L3** Parent design for T1 (binding):
  1. Anti-jamming cut can no longer be enabled anywhere. Remove `jammer` from the config profile (model, API JSON, defaults, web editor and its warning) and remove the manual command kind `set_jammer` (a request with it answers `422 validation_failed` like any unknown kind). Profile application always queues one fixed `JAMMER,OFF#` command (keep its kind name for history, for example `set_jammer` with `{"enabled": false}` or a new internal kind; history rows of old commands must still list). New migration `0004`: remove the `jammer` key from every stored profile and from the column default; for any device whose stored profile had `jammer: true`, set its profile as pending so `JAMMER,OFF#` is sent on its next connection. Never edit existing migrations.
  2. `raw` rejects vehicle-control texts with `422 validation_failed`, `details.field` `"text"`, message telling to use the engine buttons: case-insensitive after trimming, any text whose command word is `RELAY`, `DYD`, `HFYD` or `JAMMER` (with or without arguments, with or without `#`). Other raw texts behave exactly as before. The web shows the error under the field.
  3. `engine_cut` and `engine_restore` are only accepted when the device is online at request time; otherwise `409` with code `device_offline` and nothing stored. Once accepted they are never delivered later: if not written to the device within `FLEET_COMMAND_TIMEOUT_SECS` of the request, or if the device disconnects or the server restarts first, they end `expired` (or `failed`) and are never sent afterwards. Other command kinds keep the current pending/expiry behavior.
  4. `engine_restore` requires `{"confirm": true}` exactly like `engine_cut` (same 422 without it). The web keeps its confirmation dialog for restore and its typed confirmation (plate or CORTAR) for cut, and sends `confirm: true`.
  5. Speed guard unchanged. Spanish UI texts state that cut and restore only run while the device is online and are never queued.
  6. Docs: `docs/api.md` (profile fields, command kinds, raw restrictions, engine command delivery, `device_offline`), `docs/c902-device.md` F25 note that the platform always keeps anti-jamming off, README if it mentions jammer.
