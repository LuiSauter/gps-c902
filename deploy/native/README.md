# Native install (no Docker)

The alternative to `docker compose` for the office server: PostgreSQL, `fleet-server` and Caddy installed directly on Debian 12 / Ubuntu 24.04. Same ports, same domain, same backups.

| Piece | Where |
|-------|-------|
| Binary | `/opt/fleet-server/fleet-server` |
| Web app | `/opt/fleet-server/web` (`FLEET_WEB_DIR`) |
| Settings | `/etc/fleet-server/fleet-server.env` (mode 600) |
| Service | `deploy/native/fleet-server.service` → `/etc/systemd/system/` |
| Logs | `journalctl -u fleet-server` |
| Proxy | Caddy (system package), same `deploy/Caddyfile` with `CADDY_UPSTREAM=127.0.0.1:8080` |

## 1. PostgreSQL

1. Install PostgreSQL 14 or newer. Debian 12 ships 15; for 17 use the PGDG repository (https://www.postgresql.org/download/linux/debian/).
   ```bash
   sudo apt install postgresql
   ```
2. Create the role and database (password: `openssl rand -hex 32`):
   ```bash
   sudo -u postgres psql -c "CREATE ROLE fleet LOGIN PASSWORD '<password>';"
   sudo -u postgres createdb -O fleet fleet
   ```
3. Keep it local: `listen_addresses = 'localhost'` in `postgresql.conf` (the default). Never forward 5432 on the router.
4. No extensions are needed (no PostGIS, no TimescaleDB; plan D13).

## 2. fleet-server

1. Build on any machine with Rust and Node (or copy them out of the Docker image):
   ```bash
   cargo build --release -p server --bin fleet-server
   (cd web && npm ci && VITE_MAPTILER_KEY=... npm run build)
   ```
2. Install:
   ```bash
   sudo useradd --system --home /opt/fleet-server --shell /usr/sbin/nologin fleet
   sudo install -d -o root -g root /opt/fleet-server /etc/fleet-server
   sudo install -m 755 target/release/fleet-server /opt/fleet-server/fleet-server
   sudo cp -r web/dist /opt/fleet-server/web
   sudo install -m 600 deploy/env.example /etc/fleet-server/fleet-server.env
   ```
3. Edit `/etc/fleet-server/fleet-server.env`. Native values that differ from Docker:

   | Variable | Native value |
   |----------|--------------|
   | `FLEET_DATABASE_URL` | `postgres://fleet:<password>@127.0.0.1:5432/fleet` |
   | `FLEET_HTTP_ADDR` | `127.0.0.1:8080` (only Caddy reaches it) |
   | `FLEET_WEB_DIR` | `/opt/fleet-server/web` |

   The `POSTGRES_*`, `VITE_MAPTILER_KEY`, `IMAGE_TAG` and `ACME_EMAIL` lines are Docker-only; delete them.
4. Start:
   ```bash
   sudo install -m 644 deploy/native/fleet-server.service /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl enable --now fleet-server
   curl -fsS http://127.0.0.1:8080/api/health
   ```
   `serve` applies pending migrations on start. Without a first operator in the env file, create one:
   ```bash
   read -rs PW && printf '%s\n' "$PW" | sudo systemd-run --pipe --wait --quiet --uid=fleet \
     -p EnvironmentFile=/etc/fleet-server/fleet-server.env \
     /opt/fleet-server/fleet-server create-user --username ana --role operator; unset PW
   ```
   Simpler alternative: set `FLEET_ADMIN_USERNAME` / `FLEET_ADMIN_PASSWORD` before the first start.

## 3. Caddy

1. Install the official package (https://caddyserver.com/docs/install#debian-ubuntu-raspbian).
2. Copy the Caddyfile and point it at the local server:
   ```bash
   sudo cp deploy/Caddyfile /etc/caddy/Caddyfile
   sudo systemctl edit caddy
   #   [Service]
   #   Environment=CADDY_UPSTREAM=127.0.0.1:8080
   #   Environment=ACME_EMAIL=admin@nextlogsrl.com
   sudo systemctl restart caddy
   ```
3. Check: `caddy validate --config /etc/caddy/Caddyfile` and `curl -fsS https://gps.nextlogsrl.com/api/health`.

## 4. Firewall

```bash
sudo ufw default deny incoming
sudo ufw allow from 192.168.0.0/16 to any port 22 proto tcp   # SSH from the office LAN only
sudo ufw allow 80/tcp
sudo ufw allow 443/tcp
sudo ufw allow 5023/tcp
sudo ufw enable
```

## 5. Backups

Same scripts, native mode. Run them as the `postgres` system user (peer authentication, no password):

```bash
sudo install -d -o postgres -g postgres -m 700 /var/backups/fleet
sudo -u postgres env PG_MODE=native POSTGRES_USER=postgres POSTGRES_DB=fleet \
  RCLONE_REMOTE=offsite:nextlog-fleet-backups /opt/gps-c902/deploy/backup.sh
```

For the timers, add `User=postgres` to `fleet-backup.service` and `fleet-restore-test.service`, set `PG_MODE=native` and `POSTGRES_USER=postgres` in `/etc/fleet-server/backup.conf` (template: `deploy/systemd/backup.conf.example`), and configure rclone as the `postgres` user (`sudo -u postgres rclone config`). `restore.sh` checks `systemctl is-active fleet-server` before restoring the live database.

## 6. Updating

```bash
sudo systemctl start fleet-backup.service           # backup first (§5)
sudo cp -p /opt/fleet-server/fleet-server /opt/fleet-server/fleet-server.prev
sudo install -m 755 target/release/fleet-server /opt/fleet-server/fleet-server.new
sudo mv /opt/fleet-server/fleet-server.new /opt/fleet-server/fleet-server
sudo rsync -a --delete web/dist/ /opt/fleet-server/web/
sudo systemctl restart fleet-server
```

Roll back: copy `fleet-server.prev` back and restart (if the new version ran migrations, restore the pre-update dump instead; see `docs/runbooks/restore-from-backup.md`). Devices reconnect within seconds after the restart and re-upload what they buffered.
