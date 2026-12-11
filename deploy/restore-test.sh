#!/usr/bin/env bash
# Proves the latest backup restores: restore it into a scratch database and run sanity counts.
#
#   sudo -u postgres /opt/fleet-server/scripts/restore-test.sh [dump-file]
#                                          # default: newest $BACKUP_DIR/daily/fleet-*.dump
#
# Runs as the `postgres` system user (it creates and drops the scratch database).
#
# Fails (non-zero exit) when:
#   - there is no dump, or the newest one is older than $MAX_AGE_HOURS (backups stopped)
#   - the restore fails
#   - the restored database has no tables, or no applied sqlx migration
#   - a table in $CRITICAL_TABLES is empty in the restore but not in the live database
# The scratch database is dropped on success and kept on failure for inspection.
#
# Settings (environment variables; see also deploy/lib.sh):
#   BACKUP_DIR       default /var/backups/fleet
#   SCRATCH_DB       default fleet_restore_test (never the live database)
#   MAX_AGE_HOURS    default 26
#   CRITICAL_TABLES  default "users devices"
#   KEEP_SCRATCH     1: keep the scratch database even on success
#   LOG_FILE         default $BACKUP_DIR/restore-test.log

set -euo pipefail

# shellcheck source=SCRIPTDIR/lib.sh
source "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"

BACKUP_DIR=${BACKUP_DIR:-/var/backups/fleet}
SCRATCH_DB=${SCRATCH_DB:-fleet_restore_test}
MAX_AGE_HOURS=${MAX_AGE_HOURS:-26}
CRITICAL_TABLES=${CRITICAL_TABLES:-users devices}
KEEP_SCRATCH=${KEEP_SCRATCH:-0}
LOG_FILE=${LOG_FILE:-$BACKUP_DIR/restore-test.log}

[[ $MAX_AGE_HOURS =~ ^[1-9][0-9]*$ ]] || { echo "MAX_AGE_HOURS must be a positive integer" >&2; exit 2; }

mkdir -p "$BACKUP_DIR"
exec > >(tee -a "$LOG_FILE") 2>&1
on_exit() {
	local status=$?
	if ((status != 0)); then
		log "RESTORE TEST FAILED (exit $status); scratch database $SCRATCH_DB kept for inspection"
	fi
}
trap on_exit EXIT

load_pg_settings
valid_db_name "$SCRATCH_DB" || die "invalid SCRATCH_DB: $SCRATCH_DB"
[[ $SCRATCH_DB != "$DB_NAME" ]] || die "SCRATCH_DB must not be the live database ($DB_NAME)"

if [[ $# -ge 1 ]]; then
	dump=$1
else
	dump=$(find "$BACKUP_DIR/daily" -maxdepth 1 -type f -name 'fleet-*.dump' 2>/dev/null | sort -r | head -n 1)
	[[ -n $dump ]] || die "no dump found in $BACKUP_DIR/daily"
	[[ -n $(find "$dump" -mmin "-$((MAX_AGE_HOURS * 60))") ]] ||
		die "newest dump $dump is older than $MAX_AGE_HOURS h: are backups running?"
fi
log "restore test of $dump into scratch database $SCRATCH_DB"

if db_exists "$SCRATCH_DB"; then
	log "dropping previous scratch database $SCRATCH_DB"
	dropdb "$SCRATCH_DB"
fi
"$(dirname -- "${BASH_SOURCE[0]}")/restore.sh" --yes "$dump" "$SCRATCH_DB"

declare -A restored=() current=()
while IFS='|' read -r table count; do
	[[ -n $table ]] && restored[$table]=$count
done < <(table_counts "$SCRATCH_DB")
while IFS='|' read -r table count; do
	[[ -n $table ]] && current[$table]=$count
done < <(table_counts "$DB_NAME")

((${#restored[@]} > 0)) || die "restored database has no tables"

printf '%-32s %15s %15s\n' TABLE RESTORED LIVE_NOW
for table in $(printf '%s\n' "${!restored[@]}" | sort); do
	printf '%-32s %15s %15s\n' "$table" "${restored[$table]}" "${current[$table]:--}"
done

[[ -n ${restored[_sqlx_migrations]:-} ]] || die "table _sqlx_migrations missing: not a fleet-server database?"
applied=$(psql_query "$SCRATCH_DB" "SELECT count(*) FROM _sqlx_migrations WHERE success")
((applied > 0)) || die "no applied migration in the restored database"
log "applied migrations in the restore: $applied"

failed=0
for table in $CRITICAL_TABLES; do
	[[ -n ${current[$table]:-} ]] || { log "note: table $table does not exist in the live database, skipped"; continue; }
	if [[ ${restored[$table]:-0} == 0 && ${current[$table]} != 0 ]]; then
		log "FAIL: table $table is empty in the backup but has ${current[$table]} rows live"
		failed=1
	fi
done
((failed == 0)) || die "sanity checks failed"

if [[ $KEEP_SCRATCH == 1 ]]; then
	log "KEEP_SCRATCH=1: scratch database $SCRATCH_DB kept"
else
	dropdb "$SCRATCH_DB"
	log "scratch database $SCRATCH_DB dropped"
fi
log "RESTORE TEST OK: $dump"
