# Runbook: restore from backup

**Symptom:** the database is lost or corrupted (disk failure, bad migration, accidental deletion), or a new server must take over.

Scripts: `deploy/restore.sh`, `deploy/restore-test.sh` ([`../../deploy/README.md`](../../deploy/README.md) §6). Backups: `/var/backups/fleet/{daily,weekly}/fleet-<UTC>.dump`, off-site copy on the rclone remote.

## Checks (in order)

| # | Check | How |
|---|-------|-----|
| 1 | Is a restore really needed? | `docker compose ps`, `docker compose logs postgres fleet-server`. A stopped container is not data loss: `docker compose up -d` |
| 2 | Which point in time | Bad migration or deletion: the newest dump **before** the problem. Disk loss: the newest dump |
| 3 | Dump available locally | `ls -lt /var/backups/fleet/daily /var/backups/fleet/weekly` |
| 4 | Otherwise off-site | `sudo rclone lsf offsite:nextlog-fleet-backups/daily` |
| 5 | Dump readable | `deploy/restore-test.sh /path/to/dump` restores it into a scratch database and prints row counts |

## Actions

**Same server, database damaged:**

```bash
cd /opt/gps-c902/deploy
docker compose stop fleet-server                 # devices buffer meanwhile (F04)
./restore.sh /var/backups/fleet/daily/fleet-<UTC>.dump fleet   # type "fleet" to confirm
docker compose start fleet-server
curl -fsS https://gps.nextlogsrl.com/api/health
```

**New server (old one lost):**

1. Install per [`../../deploy/README.md`](../../deploy/README.md) §2 with the **same** `deploy/.env` values (keep a copy of that file in the company password manager).
2. Start only PostgreSQL: `docker compose up -d postgres`.
3. Get the dump: `sudo rclone copy offsite:nextlog-fleet-backups/daily/fleet-<UTC>.dump /var/backups/fleet/daily/`.
4. `./restore.sh /var/backups/fleet/daily/fleet-<UTC>.dump fleet`.
5. `docker compose up -d`. New LAN IP: update the router port forwards (80, 443, 5023). New public IP: update the DNS `A` record (TTL 300).

## After any restore

- [ ] Web login works; vehicles reconnect within minutes; buffered positions re-upload.
- [ ] Data newer than the dump is lost, except what devices still buffer. To rebuild derived data for a window from the raw packets in the dump: `docker compose exec fleet-server /app/fleet-server reprocess --from <ISO> --to <ISO>`.
- [ ] Take a fresh backup: `sudo systemctl start fleet-backup.service`.
- [ ] Write the incident (cause, dump used, data gap) in the ODD log.
