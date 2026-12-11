# fleet-server: runtime contract

This is the contract shared by `crates/server` and `deploy/`. Change it here first.
On the office server the binary runs natively as the systemd service `fleet-server` and reads these variables from `/etc/fleet-server/fleet-server.env` (template `deploy/env.example`, install guide `deploy/README.md`).

## Binary and subcommands

A single binary, `fleet-server`.

| Subcommand | Purpose |
|------------|---------|
| `fleet-server serve` | Starts everything: the GT06 gateway, the processing pipeline, the HTTP API, WebSocket, and the static web app. Runs pending migrations on start |
| `fleet-server capture` | Field-test mode (T1): ACKs login and heartbeat and logs every frame as hex with a UTC timestamp to stdout and to `--out <file>`. Needs no database |
| `fleet-server migrate` | Applies database migrations, then exits |
| `fleet-server create-user --username U --role operator\|viewer` | Creates a user; reads the password from stdin |
| `fleet-server reprocess [--from ISO] [--to ISO]` | Rebuilds positions, status and events from `raw_packets` |
| `fleet-server import-cells <opencellid.csv> [--mcc 736]` | Imports cell tower locations used as the LBS fallback |

## Environment variables

| Variable | Default | Meaning |
|----------|---------|---------|
| `FLEET_DATABASE_URL` | (required except for `capture`) | PostgreSQL URL |
| `FLEET_HTTP_ADDR` | `0.0.0.0:8080` | HTTP API, WebSocket and web app |
| `FLEET_GT06_ADDR` | `0.0.0.0:5023` | Device TCP port |
| `FLEET_WEB_DIR` | `./web/dist` | Built web app; SPA fallback to `index.html` |
| `FLEET_PUBLIC_URL` | `https://gps.nextlogsrl.com` | Used for cookies (`Secure`) and push |
| `FLEET_ADMIN_USERNAME` / `FLEET_ADMIN_PASSWORD` | unset | When set and no user exists yet, creates this operator on start |
| `FLEET_VAPID_PUBLIC_KEY` / `FLEET_VAPID_PRIVATE_KEY` | unset | Web push keys (base64url). Push is disabled when unset |
| `FLEET_VAPID_SUBJECT` | `mailto:admin@nextlogsrl.com` | Web push contact |
| `FLEET_NOMINATIM_URL` | `https://nominatim.openstreetmap.org` | Reverse geocoding. Results are cached; at most 1 request per second |
| `FLEET_RAW_RETENTION_DAYS` | `180` | Raw packets older than this are deleted daily |
| `FLEET_TEE_ADDR` | unset | `host:port`: copy every raw device byte stream to a second backend (migration) |
| `FLEET_COMMAND_TIMEOUT_SECS` | `60` | Wait for a device reply after sending a command |
| `FLEET_COMMAND_EXPIRY_HOURS` | `24` | Pending commands for offline devices expire after this |
| `RUST_LOG` | `info` | Log filter (`tracing`) |

The web build reads `VITE_MAPTILER_KEY` at build time. It is optional.

## Ports to open on the office router

| Port | Protocol | To | Why |
|------|----------|----|-----|
| 5023 | TCP | fleet-server | Devices |
| 443 | TCP | Caddy | Web app over HTTPS |
| 80 | TCP | Caddy | Let's Encrypt certificate validation and the redirect to HTTPS |
