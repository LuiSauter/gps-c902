# Runbook: device offline

**Symptom:** one or more vehicles show **offline** in the web, or a `device_offline` event arrives; the last position is old.

## Decide the scope first

| What you see | Go to |
|--------------|-------|
| **All** devices offline | [`office-internet-outage.md`](office-internet-outage.md) (server, power or internet) |
| Many devices of **one operator** (Entel, Tigo or Viva) | Operator outage: check its status or call support; devices re-upload when it recovers |
| **One** device | Checks below |

## Checks (in order)

| # | Check | How | If it fails |
|---|-------|-----|-------------|
| 1 | Server healthy | `curl -fsS https://gps.nextlogsrl.com/api/health`; other devices online | See the outage runbook |
| 2 | Last thing it sent | Device detail: last position, last heartbeat, battery level, GSM level, `power_cut` / `low_battery` events | `power_cut` then silence = vehicle battery disconnected or tracker unplugged; low GSM = coverage |
| 3 | Vehicle situation | Ask the driver: where is it, is the battery connected, was there work on the vehicle | Underground parking, remote area or workshop: wait; it re-uploads later (F04) |
| 4 | SIM | Operator portal or support: SIM active, data balance, not suspended | Top up / reactivate |
| 5 | Device answers SMS | SMS `STATUS#` to the SIM | No reply: no power, no network or SIM blocked |
| 6 | Server and APN on the device | SMS `SERVER#` | Wrong domain, port or APN: resend the 2 setup SMS (Setup SMS panel) |
| 7 | Attempts reach the server | `journalctl -u fleet-server --since "30 min ago" \| grep <IMEI>` | No lines: the device never reaches us (APN, SIM, coverage) |
| 8 | Quarantined | Logs show the IMEI as unknown / quarantined | The IMEI registered in the web is wrong: fix it |

## Actions

1. **Answers SMS but does not connect:** send `APN,<apn>,,#` and the `SERVER` SMS for the public GT06 address again (an IP or a DNS-only hostname, not a proxied web hostname), then `RESET#`.
2. **No SMS reply and the driver confirms power:** on site, check the 2 A fuse, the red/black wires and the LEDs (yellow steady = no network, red flashing = no external power).
3. **Still offline after the checks:** replace the SIM, then the device. Keep the history: change the IMEI on the same vehicle record.
4. **Back online:** confirm the gap fills with re-uploaded points (flagged) and that the profile is still applied.
5. Write what happened in the device notes.
