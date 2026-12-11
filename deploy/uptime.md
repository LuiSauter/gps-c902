# Uptime monitoring and power

The server sits in the office, so an outside service must watch it: when the office loses power or internet, nothing inside can send the alert.

## 1. External checks (set up once)

Use a free external monitor, for example **UptimeRobot** (free plan: HTTP, keyword and port monitors, 5-minute interval) or **Better Stack**. Create these monitors:

| # | Type | Target | Expect | Interval | Means when it fails |
|---|------|--------|--------|----------|---------------------|
| 1 | HTTP(S) keyword | `https://gps.nextlogsrl.com/api/health` | status 200, body contains `"status":"ok"` | 5 min | Web down: server, Caddy, certificate, power or internet |
| 2 | Port (TCP) | `gps.nextlogsrl.com`, port `5023` | connection accepted | 5 min | Devices cannot connect: server, port forward, power or internet |
| 3 | SSL certificate expiry | `gps.nextlogsrl.com` | more than 14 days left | daily | Caddy could not renew (port 80 blocked?) |
| 4 | Heartbeat / cron (e.g. healthchecks.io) | `HEALTHCHECK_PING_URL` in `/etc/fleet-server/backup.conf` | one ping per day; period 1 day, grace 2 h | daily | Backup failed or did not run (`backup.sh` pings `<url>/fail` on error) |

Notes:
- Monitor 2 opens and closes a TCP connection without sending a login. The gateway sees it as an empty connection from the monitor's IP; that is expected.
- Checks 1 and 2 together tell what broke: both down → office power, internet or the whole server; only 1 down → web side (Caddy or the HTTP part); only 2 down → port forward 5023 or the gateway.
- `/api/health` also returns `connected_devices`. A keyword such as `"connected_devices":0` as a *negative* keyword (alert when present) warns when every device dropped while the server is up. Use it only after the rollout, when devices are always connected.

## 2. Alerting to the operator

| Setting | Value |
|---------|-------|
| Alert contacts | The operator's e-mail **and** the monitor's mobile app push (both free on UptimeRobot) |
| Second contact | A second person (backup operator) so an outage at night is not missed |
| Alert after | 2 consecutive failures (≈10 min), to skip short blips |
| Recovery alert | On |
| Status page | Optional, private |

When an alert arrives, follow the runbooks: [`office-internet-outage.md`](../docs/runbooks/office-internet-outage.md) and [`device-offline.md`](../docs/runbooks/device-offline.md).

## 3. Inside monitoring (LAN only)

- `GET /metrics` (Prometheus format: connected devices, packets/s, CRC errors, ACK latency) is blocked at Caddy for the internet. Read it on the server: `curl -fsS http://127.0.0.1:8080/metrics`.
- Service health: `systemctl is-active fleet-server caddy postgresql-17` (all `active`), `curl -fsS http://127.0.0.1:8080/api/health`. systemd restarts `fleet-server` 2 s after a crash; `systemctl status fleet-server` shows how often it restarted, `journalctl -u fleet-server -p warning --since today` the warnings and errors.
- Backups: `systemctl list-timers 'fleet-*'` and `journalctl -u fleet-backup -n 20`.
- Offline devices: the web app's device list and the `device_offline` events.

## 4. Power: UPS

| Item | Recommendation |
|------|----------------|
| What to protect | The server **and** the router/ONT/modem (without the router the server is unreachable anyway) |
| Type | Line-interactive or online UPS, pure sine wave output |
| Size | Total load × 1.5. A small server (≈60–100 W) plus router (≈15 W) → 900–1500 VA gives roughly 20–45 min |
| Shutdown | Connect the UPS by USB and install `nut` (Network UPS Tools) so the server shuts down cleanly before the battery is empty |
| Test | Every 6 months: unplug the UPS from the wall and time it; replace batteries every 3–4 years |

During an outage the devices buffer positions and re-upload them later (F04), so data is not lost; only the live map and commands stop (plan §10).
