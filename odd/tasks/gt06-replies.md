# gt06-replies

The real C902 answers commands with protocol `0x21` and sends alarms with protocol `0x26`; the gateway only knows `0x15` and `0x16`, so every command ends "Fallido" and those alarms are lost.
Branch `feat/live-playback` (shared with the live map work; disjoint files). Parent session owns this file; workers read until `## Log`.

## Specs

- **S1** "Que esta pasando? todos los comandos estan fallando al enviarse al gps" (history: `TIMER,5,300#`, `CENTER,A,+59170829053,,#`, `CENTER,A,+59170829053#`, `DWXX,000000#`, all "Fallido", "no reply within 60 s").

## Tasks

- **T1** S1: decode `0x21` command replies and `0x26` alarms from the real device. Route: writer. Risk: none (decoder additions; no change to existing packet types). Commit: 2003bf2. Writer used new variants `CommandReplyEncoded` and `AlarmAlt` instead of reusing `CommandReply` (accepted). The `0x26` status byte `cd` reports bit 7 (fuel/power cut) set while the car drives at 49 km/h: the relay output is active on the device; the relay is probably not wired.

## Log

- **L1** User message, verbatim: "Que esta pasando? todos los comandos estan fallando al enviarse al gps: Historial de comandos ... TIMER,5,300# Fallido ... no reply within 60 s ... CENTER,A,+59170829053,,# Fallido ... CENTER,A,+59170829053# Fallido ... DWXX,000000# Fallido ..."
- **L2** Production `raw_packets`, real C902 869890085227852, 2026-12-26 UTC (frames verbatim, hex):
  - out 15:39:19 `787820801a5c1490fe43454e5445522c412c2b353931373038323930353323000204c00d0a` (`0x80`, flag `5c1490fe`, `CENTER,A,+59170829053#`)
  - in 15:39:22 `7979001f215c1490fe0143454e5445522c413a2b353931373038323930353309f6157e0d0a` (extended frame, protocol `0x21`, flag `5c1490fe`, encoding `01`, text `CENTER,A:+59170829053`, serial `09f6`, CRC)
  - out 15:43:46 `787822801c5c1490ff43454e5445522c412c2b35393137303832393035332c2c230003c63a0d0a`
  - in 15:43:47 `79790021215c1490ff0143454e5445522c413a2b35393137303832393035332c2c0a1e238e0d0a` (text `CENTER,A:+59170829053,,`)
  - out 15:44:46 `78781680105c14910054494d45522c352c33303023000470920d0a` (`TIMER,5,300#`)
  - in 15:44:47 `79790026215c1491000154494d455220414343204f4e3a35732c414343204f46463a333030730a2a47d70d0a` (text `TIMER ACC ON:5s,ACC OFF:300s`)
  - out 15:30:04 `78781680105c1490fd445758582c303030303030230001b2f60d0a` (`DWXX,000000#`): no `0x21` reply seen for it.
  - in, about every 3 min while driving: `787825261a0c1a0f1e0dcf01e817c206c76eaf3158fd080000000000000000cd0604030209afb0dc0d0a` (protocol `0x26`, same layout as `0x16`: date-time `1a0c1a0f1e0d` = 2026-12-26 15:30:13 UTC, GPS byte `cf` (12, 15 satellites), lat `01e817c2`, lon `06c76eaf`, speed `31` = 49 km/h, course/status `58fd`, LBS length `08` + 8 zero bytes, terminal info `cd`, voltage `06`, GSM `04`, alarm `03` (shock), language `02`, serial `09af`).
- **L3** Parent design for T1 (binding):
  1. `0x21` (in `78 78` or `79 79` frames) decodes to the existing command-reply packet: server flag u32, encoding u8 (`01` ASCII; `02` UTF-16BE), text (rest of content), no language word. It flows through the same reply matching by server flag as `0x15`, so the command ends `acknowledged` (or `failed` for error words, exactly as `0x15`). Unknown encodings keep the raw text bytes lossy-decoded, never panic.
  2. `0x26` decodes exactly like the `0x16` alarm (same fields, LBS length byte), producing the same alarm events through the existing mapping, and gets the same ACK the gateway sends for `0x16` (check what `0x16` receives today and mirror it).
  3. Use the L2 frames verbatim as test fixtures: decode tests (gt06), a gateway/server test where a fake device answers a queued command with the `0x21` frame shape and the command becomes `acknowledged` with that reply text, and a `0x26` frame producing a `vibration` event. Existing `0x15`/`0x16` fixtures and tests stay green (preserve).
  4. Docs: `docs/c902-device.md` protocol table adds `0x21` and `0x26` with the L2 evidence; `docs/api.md` only if it lists reply protocols.
