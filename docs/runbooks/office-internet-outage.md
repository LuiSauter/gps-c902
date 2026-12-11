# Runbook: office internet or power outage

**Symptom:** the external uptime monitor alerts (`/api/health` and/or TCP 5023 down), **all** devices show offline, or nobody outside the office can open the web.

**Meanwhile:** devices buffer positions and re-upload them when the server is reachable again (F04). The live map, real-time alarms and commands (including engine cut) are unavailable.

## Checks (in order)

| # | Check | How | Points to |
|---|-------|-----|-----------|
| 1 | Which monitors fail | Uptime dashboard ([`../../deploy/uptime.md`](../../deploy/uptime.md)) | Both: power, internet or server. Only HTTPS: Caddy / web. Only 5023: port forward / gateway |
| 2 | Office power | Call someone at the office; UPS status | Power cut: the UPS covers 20–45 min; `nut` shuts the server down cleanly |
| 3 | Internet link | From the office LAN: `ping -c3 1.1.1.1` | Fails: ISP or router |
| 4 | Public IP unchanged | `curl -s https://ifconfig.me` from the LAN vs `dig +short gps.nextlogsrl.com` | Different: the static IP changed; call the ISP |
| 5 | Router port forwards | Router admin page: 80, 443, 5023 → server LAN IP | A router reset or a new server LAN IP loses the forwards |
| 6 | Server and services | `systemctl is-active fleet-server caddy postgresql-17`, `journalctl -u fleet-server -u caddy --since "30 min ago"` | A service down: `sudo systemctl start <service>`, then read why in its journal |
| 7 | Certificate | `curl -vI https://gps.nextlogsrl.com` | Expired: Caddy could not renew (port 80 not forwarded) |

## Actions

1. **ISP down:** call the ISP with the contract number; note the start time. Nothing to do on the devices.
2. **Power back:** check the server booted and `systemctl is-active fleet-server caddy postgresql-17` shows all three `active` (they are enabled at boot; `systemctl --failed` lists anything that did not start), and that the router kept its forwards.
3. **Long outage and a vehicle must be located or stopped:** SMS `WHERE#` to its SIM returns a Google Maps link (F05); SMS `RELAY,1#` cuts the engine (vehicle stopped only), `RELAY,0#` restores.
4. **Public IP changed:** update the DNS `A` record for `gps.nextlogsrl.com` (TTL 300). Devices follow the domain; nothing to change on them.
5. **After recovery:** `connected_devices` on `/api/health` climbs back to ≈100 within 10–15 min and re-uploaded points arrive. Any device still offline after 30 min: [`device-offline.md`](device-offline.md).
6. Log the outage (start, end, cause). Repeated outages: a second ISP link, or a hosted server ([`migrate-backend.md`](migrate-backend.md)).
