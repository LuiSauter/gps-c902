# Deploying the fleet platform on the office server

Native install on **AlmaLinux 9** (RHEL family: `dnf`, `firewalld`, SELinux enforcing): PostgreSQL 17, `fleet-server` (one Rust binary, plan D12) as a systemd service, and Caddy for HTTPS. Debian/Ubuntu and other systemd distributions: §9.
Runtime contract (subcommands, variables, ports): [`../docs/config.md`](../docs/config.md).

| File | Purpose |
|------|---------|
| `fleet-server.service` | Hardened systemd unit for `fleet-server serve` |
| `Caddyfile` | HTTPS for `gps.nextlogsrl.com`, security headers, compression; proxies to `127.0.0.1:8080` |
| `env.example` | Every setting, with comments; becomes `/etc/fleet-server/fleet-server.env` |
| `backup.sh`, `restore.sh`, `restore-test.sh`, `lib.sh` | Backups with off-site copy, restore, weekly restore test |
| `systemd/` | Timers (and a cron alternative) for backups and restore tests |
| `register-devices.sh` | Bulk device registration from CSV (`docs/rollout.md`) |
| `uptime.md` | External uptime checks, alerting, UPS |

Runbooks: [`../docs/runbooks/`](../docs/runbooks/). Field test: [`../docs/field-test.md`](../docs/field-test.md). Rollout: [`../docs/rollout.md`](../docs/rollout.md).

**Where things live on the server**

| Piece | Path |
|-------|------|
| Binary | `/opt/fleet-server/fleet-server` (previous version: `fleet-server.prev`) |
| Web app | `/opt/fleet-server/web` (`FLEET_WEB_DIR`; previous version: `web.prev`) |
| Backup scripts | `/opt/fleet-server/scripts/` |
| Settings | `/etc/fleet-server/fleet-server.env` (mode 0600, `root:fleet`), `/etc/fleet-server/backup.conf` |
| Service | `/etc/systemd/system/fleet-server.service`, runs as the system user `fleet` |
| State, captures | `/var/lib/fleet-server` (owner `fleet`) |
| Database | PostgreSQL 17, data in `/var/lib/pgsql/17/data`, socket `/run/postgresql` |
| Backups | `/var/backups/fleet/{daily,weekly}` (owner `postgres`) |
| Logs | `journalctl -u fleet-server`, `journalctl -u caddy`, `journalctl -u postgresql-17` |

## 1. Network (once)

- [ ] **DNS:** create an `A` record `gps.nextlogsrl.com` → the office static IP, **TTL 300** (5 min, so a backend move takes minutes; plan §11).
      Check: `dig +short gps.nextlogsrl.com` returns the office IP.
- [ ] **Router port forwards** to the server's LAN IP (give the server a fixed LAN IP or a DHCP reservation first):

  | External port | Protocol | To | Why |
  |---------------|----------|----|-----|
  | 5023 | TCP | server:5023 | Devices (GT06), straight to `fleet-server` |
  | 443 | TCP | server:443 | Web app (HTTPS, Caddy) |
  | 80 | TCP | server:80 | Let's Encrypt validation and redirect to HTTPS (Caddy) |

  Forward nothing else. **Never 5432** (PostgreSQL) or 8080.
- [ ] **UPS** for the server and the router ([`uptime.md`](uptime.md) §4).

## 2. Install (AlmaLinux 9)

Run the commands as an admin user with `sudo`. The repository checkout (for building and for the files in `deploy/`) lives in that user's home, e.g. `~/gps-c902`; the server itself only needs what §2.3 installs.

### 2.1 Base packages

```bash
sudo dnf -y update
sudo dnf -y install git curl rsync tar policycoreutils-python-utils nmap-ncat
```

`policycoreutils-python-utils` provides `semanage`; `nmap-ncat` provides `nc`.

### 2.2 PostgreSQL 17 (PGDG repository, local socket only)

1. Install from the official PGDG repository (https://www.postgresql.org/download/linux/redhat/) and disable the distribution's older module:
   ```bash
   sudo dnf -y install "https://download.postgresql.org/pub/repos/yum/reporpms/EL-9-$(uname -m)/pgdg-redhat-repo-latest.noarch.rpm"
   sudo dnf -qy module disable postgresql
   sudo dnf -y install postgresql17-server
   sudo /usr/pgsql-17/bin/postgresql-17-setup initdb
   ```
2. **Socket only:** in `/var/lib/pgsql/17/data/postgresql.conf` set
   ```
   listen_addresses = ''
   ```
   PostgreSQL then accepts no TCP connections at all, only the Unix socket in `/run/postgresql`. Check that `/var/lib/pgsql/17/data/pg_hba.conf` has the peer line for local connections (the PGDG default):
   ```
   local   all   all   peer
   ```
   Peer authentication maps the operating-system user to the database role of the same name, so neither `fleet-server` nor the backups need a password.
3. Start it:
   ```bash
   sudo systemctl enable --now postgresql-17
   ```
4. Create the `fleet` system user (it runs `fleet-server`), then the database role and database with the same name:
   ```bash
   sudo useradd --system --home-dir /var/lib/fleet-server --no-create-home --shell /sbin/nologin fleet
   sudo -u postgres createuser fleet
   sudo -u postgres createdb -O fleet fleet
   sudo -u fleet psql -d fleet -c 'SELECT current_user'     # prints: fleet
   ```
5. No extensions are needed (no PostGIS, no TimescaleDB; plan D13).

If you ever need TCP instead (for example a tool that cannot use the socket), set `listen_addresses = 'localhost'`, give the role a password (`sudo -u postgres psql -c "ALTER ROLE fleet PASSWORD '<openssl rand -hex 32>'"`) and use the `127.0.0.1` URL commented in `env.example`. Never forward 5432 on the router.

### 2.3 Build and install fleet-server and the web app

**Build** on the server itself (simplest), or on another Linux x86_64 machine with the same or an older glibc (an AlmaLinux 9 VM). The web app (`web/dist`) is plain static files and can be built on any machine, including a Mac.

1. Toolchains (once):
   ```bash
   sudo dnf -y install gcc make                                  # linker and C compiler for Rust crates
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
   . "$HOME/.cargo/env"                                          # rust-toolchain.toml selects stable
   sudo dnf -y module install nodejs:22                          # Node >= 22.12 (web/package.json)
   node --version
   ```
2. Build:
   ```bash
   git clone <repository-url> ~/gps-c902 && cd ~/gps-c902
   cargo build --release -p server --bin fleet-server
   (cd web && npm ci && VITE_MAPTILER_KEY=... npm run build)    # VITE_MAPTILER_KEY is optional
   ```
   From a build machine, copy `target/release/fleet-server` and `web/dist/` to the server (`scp`/`rsync`) and run step 3 there from the checkout.
3. Install (from the checkout root):
   ```bash
   sudo install -d -o root -g root -m 755 /opt/fleet-server /opt/fleet-server/scripts
   sudo install -d -o root -g fleet -m 750 /etc/fleet-server
   sudo install -d -o fleet -g fleet -m 750 /var/lib/fleet-server
   sudo install -m 755 target/release/fleet-server /opt/fleet-server/fleet-server
   sudo rsync -a --delete web/dist/ /opt/fleet-server/web/
   sudo install -m 755 deploy/backup.sh deploy/restore.sh deploy/restore-test.sh /opt/fleet-server/scripts/
   sudo install -m 644 deploy/lib.sh /opt/fleet-server/scripts/
   sudo install -m 600 -o root -g fleet deploy/env.example /etc/fleet-server/fleet-server.env
   sudo restorecon -Rv /opt/fleet-server /etc/fleet-server /var/lib/fleet-server
   ```
   `restorecon` resets the SELinux labels; files moved (`mv`) out of a home directory keep a home label that systemd may not execute.
4. Edit `/etc/fleet-server/fleet-server.env` (`sudo -e /etc/fleet-server/fleet-server.env`). The template already has the native values:

   | Variable | Value |
   |----------|-------|
   | `FLEET_DATABASE_URL` | `postgres://fleet@%2Frun%2Fpostgresql/fleet` (Unix socket, peer authentication) |
   | `FLEET_HTTP_ADDR` | `127.0.0.1:8080` (only Caddy reaches it) |
   | `FLEET_WEB_DIR` | `/opt/fleet-server/web` |

   Set `ADMIN_EMAIL` (your e-mail, the first operator's login) and `ADMIN_PASSWORD` (`openssl rand -base64 24`) and, for browser push, the VAPID keys (`npx web-push generate-vapid-keys` on any machine with Node). Keep the file mode 0600, owner `root:fleet`: systemd reads it as root before starting the service.

### 2.4 The systemd service

```bash
sudo install -m 644 deploy/fleet-server.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now fleet-server
systemctl status fleet-server
journalctl -u fleet-server -f                 # Ctrl-C to stop following
curl -fsS http://127.0.0.1:8080/api/health    # {"status":"ok",...}
```

`fleet-server serve` applies pending migrations on start. The unit restarts the server 2 s after any crash, starts it at boot, and is hardened (read-only system, no new privileges, only `/var/lib/fleet-server` writable).

### 2.5 Caddy (HTTPS)

1. Install from the official COPR repository (https://caddyserver.com/docs/install#fedora-redhat-centos):
   ```bash
   sudo dnf -y install 'dnf-command(copr)'
   sudo dnf -y copr enable @caddy/caddy
   sudo dnf -y install caddy
   ```
2. Install the Caddyfile. Its upstream defaults to `127.0.0.1:8080` and the Let's Encrypt e-mail to `admin@nextlogsrl.com`; to change the e-mail, `sudo systemctl edit caddy` and add `[Service]` / `Environment=ACME_EMAIL=you@nextlogsrl.com`.
   ```bash
   sudo install -m 644 deploy/Caddyfile /etc/caddy/Caddyfile
   sudo restorecon -v /etc/caddy/Caddyfile
   caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile
   sudo systemctl enable --now caddy
   journalctl -u caddy -f                     # watch the certificate being issued
   ```
   Caddy needs §1 (DNS and ports 80/443) and §2.6 done to get its certificate.

### 2.6 firewalld and SELinux

```bash
sudo firewall-cmd --permanent --add-service=http --add-service=https --add-port=5023/tcp
sudo firewall-cmd --reload
sudo firewall-cmd --list-all            # services: http https ssh (+ cockpit dhcpv6-client), ports: 5023/tcp
```

Optional: allow SSH only from the office LAN (adjust the range) instead of from everywhere:
```bash
sudo firewall-cmd --permanent --remove-service=ssh
sudo firewall-cmd --permanent --add-rich-rule='rule family="ipv4" source address="192.168.0.0/16" service name="ssh" accept'
sudo firewall-cmd --reload
```

SELinux stays **enforcing**:

- **Caddy → fleet-server:** Caddy runs confined as `httpd_t`, which may not open outbound connections to `127.0.0.1:8080` by default. Allow it (permanent):
  ```bash
  sudo setsebool -P httpd_can_network_connect 1
  ```
  Symptom when missing: the site returns **502** and `sudo ausearch -m avc -ts recent` shows `denied { name_connect }` for `caddy`.
- **Port 5023:** normally **nothing to do**. `fleet-server` is started by systemd from `/opt` (label `usr_t`), so it runs in the unconfined `unconfined_service_t` domain and may bind any port. Check with `ps -eZ | grep fleet-server`. Only if that shows a confined domain **and** `sudo ausearch -m avc -ts recent` shows `denied { name_bind }` for port 5023, label the port for that domain, for example:
  ```bash
  sudo semanage port -l | grep -w 5023          # see whether 5023 already has a type
  sudo semanage port -a -t http_port_t -p tcp 5023
  ```
  Do not add the label "just in case": an unneeded port type changes nothing but is one more thing to explain later.
- **Never** set SELinux to permissive to make something work; read the denial (`ausearch`) and fix that one rule.

### 2.7 Check from outside

From a phone on mobile data: `https://gps.nextlogsrl.com` shows the login page with a valid certificate, and `curl -fsS https://gps.nextlogsrl.com/api/health` returns `{"status":"ok",...}`.

## 3. First admin user

- **Automatic:** with `ADMIN_EMAIL` / `ADMIN_PASSWORD` set in `/etc/fleet-server/fleet-server.env`, the start creates that operator when no user has that e-mail; an existing user is never changed. Log in with that e-mail, change the password in the web, then **delete both `ADMIN_*` lines** (with only one of them set the server logs a warning) and `sudo systemctl restart fleet-server`.
- **Manual** with `fleet-server create-user` (more operators or viewers; the password is read from stdin). `systemd-run` runs it as `fleet` with the same environment file as the service:
  ```bash
  read -rs PW && printf '%s\n' "$PW" | sudo systemd-run --pipe --wait --quiet --uid=fleet \
    -p EnvironmentFile=/etc/fleet-server/fleet-server.env \
    /opt/fleet-server/fleet-server create-user --email ana@nextlogsrl.com --role operator; unset PW
  ```
  Roles: `operator` (commands, engine cut, configuration, users) or `viewer` (read only).
- Then set the settings in the web: APN, command password, engine-cut speed limit.

## 4. Verify the device port

On the server: `sudo ss -ltnp | grep -E ':(5023|8080|80|443) '` shows `fleet-server` on `0.0.0.0:5023` and `127.0.0.1:8080`, Caddy on 80 and 443.

From **outside the office network** (many routers cannot loop back to their own public IP):

```bash
nc -vz gps.nextlogsrl.com 5023          # "Connected" / "succeeded" / "open"
```

Full check with the vendor's example login packet (bash; IMEI `0353413532150362`, not a real device):

```bash
printf '\x78\x78\x0d\x01\x03\x53\x41\x35\x32\x15\x03\x62\x00\x02\x2d\x06\x0d\x0a' \
  | nc -w 5 gps.nextlogsrl.com 5023 | od -An -tx1
# expected login ACK: 78 78 05 01 00 02 eb 47 0d 0a
```

The unknown IMEI is ACKed and quarantined (protocol rule 7). Then configure a real device with the 2 setup SMS ([`../docs/rollout.md`](../docs/rollout.md)).

## 5. Updating and rollback

1. Build the new version (§2.3 step 2) after `git pull`.
2. Back up first and keep the previous binary and web app:
   ```bash
   sudo systemctl start fleet-backup.service && journalctl -u fleet-backup -n 20   # §6
   sudo cp -p /opt/fleet-server/fleet-server /opt/fleet-server/fleet-server.prev
   sudo rsync -a --delete /opt/fleet-server/web/ /opt/fleet-server/web.prev/
   ```
3. Replace and restart:
   ```bash
   sudo install -m 755 target/release/fleet-server /opt/fleet-server/fleet-server.new
   sudo mv /opt/fleet-server/fleet-server.new /opt/fleet-server/fleet-server
   sudo rsync -a --delete web/dist/ /opt/fleet-server/web/
   sudo install -m 755 deploy/backup.sh deploy/restore.sh deploy/restore-test.sh /opt/fleet-server/scripts/
   sudo install -m 644 deploy/lib.sh /opt/fleet-server/scripts/
   sudo restorecon -Rv /opt/fleet-server
   sudo systemctl restart fleet-server
   journalctl -u fleet-server -n 50 && curl -fsS https://gps.nextlogsrl.com/api/health
   ```
   Migrations run on start. Devices reconnect within seconds and re-upload what they buffered.

**Roll back:**
```bash
sudo cp -p /opt/fleet-server/fleet-server.prev /opt/fleet-server/fleet-server
sudo rsync -a --delete /opt/fleet-server/web.prev/ /opt/fleet-server/web/
sudo systemctl restart fleet-server
```
If the new version applied migrations, the old binary may not run against the new schema: restore the pre-update dump instead ([`restore-from-backup.md`](../docs/runbooks/restore-from-backup.md)).

System updates: `sudo dnf -y upgrade` monthly (PostgreSQL minor versions, Caddy, security fixes), then `sudo systemctl restart postgresql-17 fleet-server caddy` or reboot.

## 6. Backups

Daily `pg_dump -Fc`, 14 daily + 8 weekly kept in `/var/backups/fleet`, copied off-site with `rclone`, restore tested weekly. The scripts run as the `postgres` system user (peer authentication over the socket, no password) and restore as the `fleet` role, so restored tables stay owned by `fleet`.

1. Install rclone (`sudo dnf -y install epel-release && sudo dnf -y install rclone`, or https://rclone.org/install/) and configure an off-site remote **as the `postgres` user**, e.g. Backblaze B2, Google Drive or another office: `sudo -u postgres rclone config` → name it `offsite` (stored in `/var/lib/pgsql/.config/rclone/`).
2. Backup folder and settings:
   ```bash
   sudo install -d -o postgres -g postgres -m 700 /var/backups/fleet
   sudo install -m 600 deploy/systemd/backup.conf.example /etc/fleet-server/backup.conf   # edit RCLONE_REMOTE
   ```
3. Install the units (they run `/opt/fleet-server/scripts/`, installed in §2.3), run one backup and one restore test by hand, and read the logs:
   ```bash
   sudo install -m 644 deploy/systemd/fleet-*.service deploy/systemd/fleet-*.timer /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl start fleet-backup.service && journalctl -u fleet-backup -n 30
   sudo -u postgres rclone lsf offsite:nextlog-fleet-backups/daily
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
| `restore.sh [--yes] <dump> <db>` | Restore into any database after typing its name. Refuses the live DB while `fleet-server` runs (`systemctl is-active fleet-server`) |
| `restore-test.sh [dump]` | Restores the newest dump into `fleet_restore_test`, prints row counts next to the live ones, fails on an empty or stale backup |

Run them by hand as `postgres`, e.g. `sudo -u postgres /opt/fleet-server/scripts/restore-test.sh`. Settings (environment variables) are listed at the top of each script and in `lib.sh`.

## 7. Migration drill (plan §11, T13)

Goal: prove the fleet can move to another backend with no device reconfiguration. Run it once after the rollout and write the result into the ODD log.

1. **Start a Traccar instance** on another machine (or a VM) reachable from the server. Traccar listens for GT06 on port **5023**. Register the same IMEIs there (Traccar UI or its API).
2. **Turn on tee mode** in `/etc/fleet-server/fleet-server.env`:
   ```bash
   FLEET_TEE_ADDR=<traccar-host>:5023
   ```
   then `sudo systemctl restart fleet-server`. fleet-server stays authoritative (it ACKs and sends commands); Traccar receives a copy of every raw byte stream.
3. **Run for one day** (at least a full working day with vehicles moving).
4. **Compare** per device for the same UTC window:

   | Check | Ours | Traccar | Pass when |
   |-------|------|---------|-----------|
   | Positions count | `GET /api/devices/{id}/positions?from&to` | Traccar route report | Within 1 % |
   | Last position | `GET /api/devices/{id}/last` | Traccar live | Same point within 10 m |
   | Alarms | `GET /api/events?from&to` | Traccar events | Same alarms (SOS, power cut, ACC) |
   | Online devices | Web device list | Traccar devices | Same set |

5. **Document** differences and decide. For a real move (not the drill): point the DNS `A` record to the new backend's IP (TTL is 300 s), wait for devices to reconnect there (watch `connected_devices` drop on `/api/health`), and keep this server running read-only until all 100 are gone. Devices that hold an old connection reconnect after a `reset` command or on their next reconnect.
6. **Turn tee mode off:** comment `FLEET_TEE_ADDR` again and `sudo systemctl restart fleet-server`.

Exports for a move: the SQL dump (`backup.sh`), CSV reports (`/api/reports/{kind}?format=csv`), and raw packets (any new system can rebuild history from them). Runbook: [`../docs/runbooks/migrate-backend.md`](../docs/runbooks/migrate-backend.md).

## 8. Security checklist

- [ ] Only 80, 443 and 5023 forwarded on the router and open in firewalld; PostgreSQL listens on no TCP port (`listen_addresses = ''`); `fleet-server` HTTP only on `127.0.0.1:8080`.
- [ ] SELinux enforcing (`getenforce`); only `httpd_can_network_connect` changed.
- [ ] `/etc/fleet-server/fleet-server.env` and `backup.conf` are mode 0600; `ADMIN_EMAIL` / `ADMIN_PASSWORD` removed after the first login.
- [ ] Strong passwords for every web user (`openssl rand -base64 24`).
- [ ] Vendor platform gps16888 password `123456` changed and devices moved off it ([`../docs/rollout.md`](../docs/rollout.md)); device command password `000000` changed if the firmware allows it.
- [ ] SIM phone numbers not published.
- [ ] Off-site backup tested by `restore-test.sh`.
- [ ] External uptime checks and alert contacts set ([`uptime.md`](uptime.md)).
- [ ] Automatic security updates considered: `sudo dnf -y install dnf-automatic` and `security` upgrades only.

## 9. Other distributions

**Debian 12 / Ubuntu 24.04** (same layout, same unit, same scripts):

| Step | Difference |
|------|-----------|
| PostgreSQL 17 | PGDG apt repository (https://www.postgresql.org/download/linux/debian/), `sudo apt install postgresql-17`. Config in `/etc/postgresql/17/main/`; service `postgresql` (already in the unit's `After=`). Socket `/run/postgresql`, same URL |
| System user | `--shell /usr/sbin/nologin` |
| Toolchains | `sudo apt install build-essential rsync`, rustup as above, Node 22 from NodeSource or `nvm` |
| Caddy | Official apt repository (https://caddyserver.com/docs/install#debian-ubuntu-raspbian) |
| Firewall | `ufw` instead of firewalld (below) |
| SELinux | Not used (AppArmor): skip `restorecon`, `setsebool`, `semanage` |
| rclone | `sudo apt install rclone`; the `postgres` home is `/var/lib/postgresql` |

```bash
sudo ufw default deny incoming
sudo ufw allow from 192.168.0.0/16 to any port 22 proto tcp   # SSH from the office LAN only; adjust the range
sudo ufw allow 80/tcp && sudo ufw allow 443/tcp && sudo ufw allow 5023/tcp
sudo ufw enable
```

**Other systemd distributions:** the same steps apply with the distribution's package manager. Check the PostgreSQL unit name (`systemctl list-units 'postgresql*'`) and add it to `After=` with `sudo systemctl edit fleet-server` if it is neither `postgresql-17` nor `postgresql`, and check the socket directory (`/run/postgresql` or `/tmp`) for `FLEET_DATABASE_URL`.
