#!/usr/bin/env bash
# Daily PostgreSQL backup of the fleet database, with local rotation and an off-site copy.
#
#   sudo -u postgres /opt/fleet-server/scripts/backup.sh   # normally run by fleet-backup.timer or cron
#
# Runs as the `postgres` system user (peer authentication over the local socket, no password);
# BACKUP_DIR must be writable by that user. Install: deploy/README.md §6.
#
# What it does:
#   1. pg_dump -Fc of the live database into $BACKUP_DIR/daily/fleet-<UTC timestamp>.dump
#   2. verifies the dump (pg_restore --list) before keeping it
#   3. keeps it also as a weekly copy when the newest weekly is 7+ days old
#   4. keeps the newest $KEEP_DAILY daily and $KEEP_WEEKLY weekly dumps
#   5. copies both folders off-site with rclone to $RCLONE_REMOTE (and prunes old remote files)
#   6. exits non-zero on any failure; logs to stdout and $LOG_FILE
#
# Settings (environment variables; see also deploy/lib.sh):
#   BACKUP_DIR            default /var/backups/fleet
#   KEEP_DAILY            default 14
#   KEEP_WEEKLY           default 8
#   RCLONE_REMOTE         rclone destination, e.g. offsite:nextlog-fleet-backups (required
#                         unless SKIP_OFFSITE=1). Configure it once as the same user:
#                         sudo -u postgres rclone config
#   RCLONE_PRUNE          1 (default): delete remote dumps older than the local retention
#   SKIP_OFFSITE          1: local backup only (not recommended; logs a warning)
#   LOG_FILE              default $BACKUP_DIR/backup.log
#   HEALTHCHECK_PING_URL  optional dead-man switch (e.g. healthchecks.io): pinged on success,
#                         and <url>/fail on failure

set -euo pipefail

# shellcheck source=SCRIPTDIR/lib.sh
source "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"

BACKUP_DIR=${BACKUP_DIR:-/var/backups/fleet}
KEEP_DAILY=${KEEP_DAILY:-14}
KEEP_WEEKLY=${KEEP_WEEKLY:-8}
RCLONE_REMOTE=${RCLONE_REMOTE:-}
RCLONE_PRUNE=${RCLONE_PRUNE:-1}
SKIP_OFFSITE=${SKIP_OFFSITE:-0}
LOG_FILE=${LOG_FILE:-$BACKUP_DIR/backup.log}
HEALTHCHECK_PING_URL=${HEALTHCHECK_PING_URL:-}

[[ $KEEP_DAILY =~ ^[1-9][0-9]*$ ]] || { echo "KEEP_DAILY must be a positive integer" >&2; exit 2; }
[[ $KEEP_WEEKLY =~ ^[1-9][0-9]*$ ]] || { echo "KEEP_WEEKLY must be a positive integer" >&2; exit 2; }

umask 077
mkdir -p "$BACKUP_DIR/daily" "$BACKUP_DIR/weekly"
exec > >(tee -a "$LOG_FILE") 2>&1

partial=""

ping_monitor() {
	local suffix=$1
	[[ -n $HEALTHCHECK_PING_URL ]] || return 0
	command -v curl >/dev/null 2>&1 || { log "WARN: curl not found, cannot ping the monitor"; return 0; }
	curl -fsS -m 10 --retry 3 -o /dev/null "${HEALTHCHECK_PING_URL}${suffix}" ||
		log "WARN: monitor ping failed"
}

on_exit() {
	local status=$?
	if [[ -n $partial && -e $partial ]]; then
		rm -f -- "$partial"
	fi
	if ((status != 0)); then
		log "BACKUP FAILED (exit $status)"
		ping_monitor /fail
	fi
}
trap on_exit EXIT

# Keeps the newest $2 dumps in directory $1, deletes the rest.
prune_dir() {
	local dir=$1 keep=$2 old
	local -a dumps
	mapfile -t dumps < <(find "$dir" -maxdepth 1 -type f -name 'fleet-*.dump' | sort -r)
	for old in "${dumps[@]:keep}"; do
		rm -f -- "$old"
		log "pruned $old"
	done
}

load_pg_settings

if command -v flock >/dev/null 2>&1; then
	exec 9>"$BACKUP_DIR/.backup.lock"
	flock -n 9 || die "another backup is already running"
fi

if [[ $SKIP_OFFSITE != 1 ]]; then
	[[ -n $RCLONE_REMOTE ]] || die "RCLONE_REMOTE is not set (or set SKIP_OFFSITE=1 for a local-only backup)"
	command -v rclone >/dev/null 2>&1 || die "rclone not found (https://rclone.org/install/)"
fi

stamp=$(date -u +%Y%m%dT%H%M%SZ)
daily="$BACKUP_DIR/daily/fleet-$stamp.dump"
partial="$daily.partial"

log "dumping database '$DB_NAME' as $(id -un) to $daily"
pg_dump -Fc --no-password "$DB_NAME" >"$partial"

[[ -s $partial ]] || die "dump is empty"
pg_restore --list "$partial" >/dev/null || die "dump failed verification (pg_restore --list)"
mv -- "$partial" "$daily"
partial=""
log "dump ok: $(du -h "$daily" | cut -f1)"

# Weekly copy: when there is no weekly dump from the last 7 days.
if [[ -z $(find "$BACKUP_DIR/weekly" -maxdepth 1 -type f -name 'fleet-*.dump' -mtime -7) ]]; then
	weekly="$BACKUP_DIR/weekly/fleet-$stamp.dump"
	ln -- "$daily" "$weekly" 2>/dev/null || cp -p -- "$daily" "$weekly"
	log "weekly copy: $weekly"
fi

prune_dir "$BACKUP_DIR/daily" "$KEEP_DAILY"
prune_dir "$BACKUP_DIR/weekly" "$KEEP_WEEKLY"

if [[ $SKIP_OFFSITE == 1 ]]; then
	log "WARN: SKIP_OFFSITE=1, no off-site copy made"
else
	remote=${RCLONE_REMOTE%/}
	for kind in daily weekly; do
		log "copying $kind dumps to $remote/$kind"
		rclone copy "$BACKUP_DIR/$kind" "$remote/$kind" --include 'fleet-*.dump' --retries 5 --low-level-retries 10
	done
	grep -qx "fleet-$stamp.dump" < <(rclone lsf "$remote/daily" --include "fleet-$stamp.dump") ||
		die "off-site copy of fleet-$stamp.dump not found on $remote/daily"
	if [[ $RCLONE_PRUNE == 1 ]]; then
		rclone delete "$remote/daily" --include 'fleet-*.dump' --min-age "$((KEEP_DAILY + 1))d"
		rclone delete "$remote/weekly" --include 'fleet-*.dump' --min-age "$((KEEP_WEEKLY * 7 + 7))d"
		log "pruned remote dumps older than the retention"
	fi
	log "off-site copy ok"
fi

log "BACKUP OK: $daily"
ping_monitor ""
