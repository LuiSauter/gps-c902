# Runbook: engine cut failed

**Symptom:** an engine cut (or restore) command ends **failed** or **expired**, stays **pending**, or is **acknowledged but the engine still runs** (or does not start again after a restore).

**Safety first:** never retry a cut on a moving vehicle. The server refuses cuts above the speed limit (D10, `409 speed_too_high`). For a stolen vehicle, call the police too; do not rely only on the cut.

## Checks (in order)

| # | Check | How | Meaning |
|---|-------|-----|---------|
| 1 | Command status and error | Web → device → Commands, or `GET /api/commands/{id}` | `speed_too_high`: vehicle moving, wait until it stops. `pending`: device offline. `expired`: offline longer than `FLEET_COMMAND_EXPIRY_HOURS` (24 h). `failed`: no reply within `FLEET_COMMAND_TIMEOUT_SECS` (60 s) or an error reply |
| 2 | Device online | Device status | Offline: follow [`device-offline.md`](device-offline.md); the command waits until it reconnects |
| 3 | Device reply text | Command `reply` | `DYD=Success!` = the device switched its output. Anything else: note the text |
| 4 | Command password | Web settings → command password vs the device | Wrong password → error reply. Fix the setting (default `000000`) |
| 5 | Cut state | Status `fuel_cut` (heartbeat bit 7) | `true` but the engine runs → wiring (row 7). `false` after an acknowledged cut → device output or firmware |
| 6 | Cut by SMS | SMS `RELAY,1#` (restore: `RELAY,0#`) | Works by SMS, not over GPRS → server or command format: collect logs |
| 7 | Wiring (on site) | Does the relay click on cut? Fuel pump wire through **30/87a**? Yellow on **86**, **85** on battery +? | No click: yellow wire, relay coil or fuse. Click but the engine runs: pump wire not through the relay, or on 87 instead of 87a |

## Actions

1. **Vehicle will not start after a restore:** send restore again (web, or SMS `RELAY,0#`). Still stuck: on site, pull the tracker's 2 A fuse; with 30/87a the relay releases and the pump gets power. Then fix the wiring.
2. **Device offline with a cut pending:** decide whether the cut should still happen when it reconnects. The vehicle may be moving by then (the speed guard only checks the last fresh position). If in doubt, let it expire.
3. **Acknowledged but no effect:** workshop visit: relay, fuel pump line, then repeat the cut test of [`../rollout.md`](../rollout.md) §2 steps 11–12.
4. **Collect evidence** for every failure: command id, reply, time, speed, and `journalctl -u fleet-server --since "1 hour ago" | grep <IMEI>`. The audit log records who sent it.
