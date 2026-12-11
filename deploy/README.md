# Deploying the fleet platform on the office server

Docker Compose stack: `postgres` (17) + `fleet-server` (one Rust binary, plan D12) + `caddy` (HTTPS).
Runtime contract (subcommands, variables, ports): [`../docs/config.md`](../docs/config.md). Without Docker: [`native/README.md`](native/README.md).

| File | Purpose |
|------|---------|
| `Dockerfile` | Builds the web app and `fleet-server` into one small non-root image |
| `docker-compose.yml` | The three services, networks, volumes, log rotation |
| `Caddyfile` | HTTPS for `gps.nextlogsrl.com`, security headers, compression |
| `.env.example` | Every setting, with comments; copy to `.env` |
| `backup.sh`, `restore.sh`, `restore-test.sh`, `lib.sh` | Backups with off-site copy, restore, weekly restore test |
| `systemd/` | Timers (and a cron alternative) for backups and restore tests |
| `register-devices.sh` | Bulk device registration from CSV (`docs/rollout.md`) |
| `uptime.md` | External uptime checks, alerting, UPS |
| `native/` | Install without Docker |

Runbooks: [`../docs/runbooks/`](../docs/runbooks/). Field test: [`../docs/field-test.md`](../docs/field-test.md). Rollout: [`../docs/rollout.md`](../docs/rollout.md).

## 1. Network (once)

- [ ] **DNS:** create an `A` record `gps.nextlogsrl.com` → the office static IP, **TTL 300** (5 min, so a backend move takes minutes; plan §11).
      Check: `dig +short gps.nextlogsrl.com` returns the office IP.
- [ ] **Router port forwards** to the server's LAN IP (give the server a fixed LAN IP or a DHCP reservation first):

  | External port | Protocol | To | Why |
  |---------------|----------|----|-----|
  | 5023 | TCP | server:5023 | Devices (GT06) |
  | 443 | TCP | server:443 | Web app (HTTPS) |
  | 80 | TCP | server:80 | Let's Encrypt validation and redirect to HTTPS |

  Forward nothing else. **Never 5432** (PostgreSQL) or 8080.
- [ ] **Server firewall** (Ubuntu/Debian with `ufw`):
  ```bash
  sudo ufw default deny incoming
  sudo ufw allow from 192.168.0.0/16 to any port 22 proto tcp   # SSH from the LAN only; adjust the range
  sudo ufw allow 80/tcp && sudo ufw allow 443/tcp && sudo ufw allow 5023/tcp
  sudo ufw enable
  ```
  Docker publishes ports through its own iptables rules, bypassing `ufw`; that is why `docker-compose.yml` publishes only 80, 443 and 5023 and nothing else.
- [ ] **UPS** for the server and the router ([`uptime.md`](uptime.md) §4).

## 2. Install

1. Install Docker Engine and the Compose plugin (https://docs.docker.com/engine/install/). Check `docker compose version`.
2. Get the code onto the server, e.g. `/opt/gps-c902`:
   ```bash
   sudo git clone <repository-url> /opt/gps-c902 && cd /opt/gps-c902/deploy
   ```
3. Create `.env`:
   ```bash
   cp .env.example .env && chmod 600 .env
   openssl rand -hex 32          # → POSTGRES_PASSWORD
   openssl rand -base64 24       # → FLEET_ADMIN_PASSWORD
   npx web-push generate-vapid-keys   # → FLEET_VAPID_PUBLIC_KEY / FLEET_VAPID_PRIVATE_KEY (uncomment them)
   ```
   Set `VITE_MAPTILER_KEY` (optional) and `ACME_EMAIL`. Leave `FLEET_DATABASE_URL` commented: compose builds it from `POSTGRES_*`.
4. Build and start:
   ```bash
   docker compose build
   docker compose up -d
   docker compose ps                 # all three "running", fleet-server "healthy"
   docker compose logs -f fleet-server
   ```
   `fleet-server serve` applies the database migrations on start.
5. Check from outside the office (phone on mobile data): `https://gps.nextlogsrl.com` shows the login page with a valid certificate, and `curl -fsS https://gps.nextlogsrl.com/api/health` returns `{"status":"ok",...}`.

## 3. First admin user

- **Automatic:** with `FLEET_ADMIN_USERNAME` / `FLEET_ADMIN_PASSWORD` set, the first start creates that operator (only when no user exists). Log in, then **delete `FLEET_ADMIN_PASSWORD` from `.env`** and run `docker compose up -d` again.
- **Manual** (more operators or viewers; the password is read from stdin):
  ```bash
  read -rs PW && printf '%s\n' "$PW" | docker compose exec -T fleet-server \
    /app/fleet-server create-user --username ana --role operator; unset PW
  ```
  Roles: `operator` (commands, engine cut, configuration, users) or `viewer` (read only).
- Then set the settings in the web: APN, command password, engine-cut speed limit.

## 4. Verify the device port

From **outside the office network** (many routers cannot loop back to their own public IP):

```bash
nc -vz gps.nextlogsrl.com 5023          # "succeeded" / "open"
```

Full check with the vendor's example login packet (bash; IMEI `0353413532150362`, not a real device):

```bash
printf '\x78\x78\x0d\x01\x03\x53\x41\x35\x32\x15\x03\x62\x00\x02\x2d\x06\x0d\x0a' \
  | nc -w 5 gps.nextlogsrl.com 5023 | od -An -tx1
# expected login ACK: 78 78 05 01 00 02 eb 47 0d 0a
```

The unknown IMEI is ACKed and quarantined (protocol rule 7). Then configure a real device with the 2 setup SMS ([`../docs/rollout.md`](../docs/rollout.md)).

## 5. Updating

```bash
cd /opt/gps-c902 && git pull
sudo systemctl start fleet-backup.service               # backup first (§6); check: journalctl -u fleet-backup -n 20
cd deploy
IMAGE_TAG=$(git rev-parse --short HEAD) docker compose build --pull
IMAGE_TAG=$(git rev-parse --short HEAD) docker compose up -d
docker compose ps && curl -fsS https://gps.nextlogsrl.com/api/health
```

Set the same `IMAGE_TAG` in `.env` so later `docker compose` commands use it. Migrations run on start. Devices reconnect within seconds and re-upload what they buffered.
**Roll back:** put the previous tag in `.env` and `docker compose up -d`. If the new version applied migrations, restore the pre-update dump ([`restore-from-backup.md`](../docs/runbooks/restore-from-backup.md)).
Update the base images monthly: `docker compose pull && docker compose build --pull && docker compose up -d`.

## 6. Backups

Daily `pg_dump -Fc`, 14 daily + 8 weekly kept in `/var/backups/fleet`, copied off-site with `rclone`, restore tested weekly.

1. Install rclone (`sudo apt install rclone`, or https://rclone.org/install/) and configure an off-site remote as root, e.g. Backblaze B2, Google Drive or another office: `sudo rclone config` → name it `offsite`.
2. Settings:
   ```bash
   sudo install -d -m 700 /etc/fleet-server
   sudo install -m 600 systemd/backup.env.example /etc/fleet-server/backup.env   # edit RCLONE_REMOTE
   ```
3. Install the units (they expect the repository in `/opt/gps-c902`; edit the paths otherwise), run one backup and one restore test by hand, and read the logs:
   ```bash
   sudo cp systemd/fleet-*.service systemd/fleet-*.timer /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl start fleet-backup.service && journalctl -u fleet-backup -n 30
   sudo rclone lsf offsite:nextlog-fleet-backups/daily
   sudo systemctl start fleet-restore-test.service && journalctl -u fleet-restore-test -n 40
   ```
4. Enable the timers (daily 03:30 backup, Sunday 05:00 restore test):
   ```bash
   sudo systemctl enable --now fleet-backup.timer fleet-restore-test.timer
   systemctl list-timers 'fleet-*'
   ```
   Cron alternative: `systemd/crontab.example`.
5. Add the dead-man switch (`HEALTHCHECK_PING_URL`) from [`uptime.md`](uptime.md) so a silent backup failure alerts you.

| Script | Use |
|--------|-----|
| `backup.sh` | Daily dump → verify → rotate → off-site. Non-zero exit on any failure. Log: `/var/backups/fleet/backup.log` |
| `restore.sh [--yes] <dump> <db>` | Restore into any database after typing its name. Refuses the live DB while fleet-server runs |
| `restore-test.sh [dump]` | Restores the newest dump into `fleet_restore_test`, prints row counts next to the live ones, fails on an empty or stale backup |

## 7. Migration drill (plan §11, T13)

Goal: prove the fleet can move to another backend with no device reconfiguration. Run it once after the rollout and write the result into the ODD log.

1. **Start a Traccar instance** on another machine (or a VM) reachable from the server. Traccar listens for GT06 on port **5023**. Register the same IMEIs there (Traccar UI or its API).
2. **Turn on tee mode** in `deploy/.env`:
   ```bash
   FLEET_TEE_ADDR=<traccar-host>:5023
   ```
   then `docker compose up -d`. fleet-server stays authoritative (it ACKs and sends commands); Traccar receives a copy of every raw byte stream.
3. **Run for one day** (at least a full working day with vehicles moving).
4. **Compare** per device for the same UTC window:

   | Check | Ours | Traccar | Pass when |
   |-------|------|---------|-----------|
   | Positions count | `GET /api/devices/{id}/positions?from&to` | Traccar route report | Within 1 % |
   | Last position | `GET /api/devices/{id}/last` | Traccar live | Same point within 10 m |
   | Alarms | `GET /api/events?from&to` | Traccar events | Same alarms (SOS, power cut, ACC) |
   | Online devices | Web device list | Traccar devices | Same set |

5. **Document** differences and decide. For a real move (not the drill): point the DNS `A` record to the new backend's IP (TTL is 300 s), wait for devices to reconnect there (watch `connected_devices` drop on `/api/health`), and keep this server running read-only until all 100 are gone. Devices that hold an old connection reconnect after a `reset` command or on their next reconnect.
6. **Turn tee mode off:** comment `FLEET_TEE_ADDR` again and `docker compose up -d`.

Exports for a move: the SQL dump (`backup.sh`), CSV reports (`/api/reports/{kind}?format=csv`), and raw packets (any new system can rebuild history from them). Runbook: [`../docs/runbooks/migrate-backend.md`](../docs/runbooks/migrate-backend.md).

## 8. Security checklist

- [ ] Only 80, 443 and 5023 forwarded; PostgreSQL never exposed (it has no `ports:` and sits on an internal network).
- [ ] `.env` and `/etc/fleet-server/*.env` are mode 600; `FLEET_ADMIN_PASSWORD` removed after the first login.
- [ ] Strong passwords for every web user (`openssl rand -base64 24`).
- [ ] Vendor platform gps16888 password `123456` changed and devices moved off it ([`../docs/rollout.md`](../docs/rollout.md)); device command password `000000` changed if the firmware allows it.
- [ ] SIM phone numbers not published.
- [ ] Off-site backup tested by `restore-test.sh`.
- [ ] External uptime checks and alert contacts set ([`uptime.md`](uptime.md)).
