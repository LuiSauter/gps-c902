# Runbook: restore from backup

**Symptom:** the database is lost or corrupted (disk failure, bad migration, accidental deletion), or a new server must take over.

Scripts: `restore.sh`, `restore-test.sh` in `/opt/fleet-server/scripts/`, run as the `postgres` user ([`../../deploy/README.md`](../../deploy/README.md) §6). Backups: `/var/backups/fleet/{daily,weekly}/fleet-<UTC>.dump`, off-site copy on the rclone remote (configured for the `postgres` user).

## Checks (in order)

| # | Check | How |
|---|-------|-----|
| 1 | Is a restore really needed? | `systemctl status postgresql-17 fleet-server`, `journalctl -u postgresql-17 -u fleet-server --since "1 hour ago"`, `sudo -u fleet psql -d fleet -c '\dt'`. A stopped service is not data loss: `sudo systemctl start postgresql-17 fleet-server` |
| 2 | Which point in time | Bad migration or deletion: the newest dump **before** the problem. Disk loss: the newest dump |
| 3 | Dump available locally | `ls -lt /var/backups/fleet/daily /var/backups/fleet/weekly` |
| 4 | Otherwise off-site | `sudo -u postgres rclone lsf offsite:nextlog-fleet-backups/daily` |
| 5 | Dump readable | `sudo -u postgres /opt/fleet-server/scripts/restore-test.sh /path/to/dump` restores it into a scratch database and prints row counts |

## Actions

**Same server, database damaged:**

```bash
sudo systemctl stop fleet-server                 # devices buffer meanwhile (F04)
sudo -u postgres /opt/fleet-server/scripts/restore.sh \
  /var/backups/fleet/daily/fleet-<UTC>.dump fleet   # type "fleet" to confirm
sudo systemctl start fleet-server
journalctl -u fleet-server -n 30
curl -fsS https://gps.nextlogsrl.com/api/health
```

**New server (old one lost):**

1. Install per [`../../deploy/README.md`](../../deploy/README.md) §2 (PostgreSQL with the `fleet` role and database, binary, web app, scripts) with the **same** `/etc/fleet-server/fleet-server.env` and `backup.conf` values (keep a copy of both files in the company password manager). Install the unit but do not start it yet: `sudo systemctl enable fleet-server`.
2. rclone and the backup folder per §6 steps 1–2 (`sudo -u postgres rclone config`).
3. Get the dump: `sudo -u postgres rclone copy offsite:nextlog-fleet-backups/daily/fleet-<UTC>.dump /var/backups/fleet/daily/`.
4. `sudo -u postgres /opt/fleet-server/scripts/restore.sh /var/backups/fleet/daily/fleet-<UTC>.dump fleet`.
5. `sudo systemctl start fleet-server caddy`, then §6 steps 3–4 for the backup timers. New LAN IP: update the router port forwards (80, 443, 5023). New public IP: update the DNS `A` record (TTL 300).

## After any restore

- [ ] Web login works; vehicles reconnect within minutes; buffered positions re-upload.
- [ ] Data newer than the dump is lost, except what devices still buffer. To rebuild derived data for a window from the raw packets in the dump: `sudo systemd-run --pipe --wait --quiet --uid=fleet -p EnvironmentFile=/etc/fleet-server/fleet-server.env /opt/fleet-server/fleet-server reprocess --from <ISO> --to <ISO>`.
- [ ] Take a fresh backup: `sudo systemctl start fleet-backup.service`.
- [ ] Write the incident (cause, dump used, data gap) in the ODD log.
