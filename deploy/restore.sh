#!/usr/bin/env bash
# Restores a pg_dump -Fc file into a target database, after confirmation.
#
#   sudo -u postgres /opt/fleet-server/scripts/restore.sh [--yes] <dump-file> <target-db>
#
#   <target-db> = the live database (DB_NAME, default `fleet`): stop fleet-server first
#                 (sudo systemctl stop fleet-server). Refused while it runs.
#   <target-db> = any other name: restored side by side (created when missing), e.g. to
#                 inspect old data. Existing objects in the target are dropped and replaced.
#   --yes       skip the interactive confirmation (used by restore-test.sh).
#
# Restored objects are owned by DB_OWNER (default `fleet`, pg_restore --role), and a new
# database is created with that owner, so fleet-server can use it. The dump file must be
# readable by the user running this script (normally `postgres`).
# Runbook: docs/runbooks/restore-from-backup.md. Settings: deploy/lib.sh.

set -euo pipefail

# shellcheck source=SCRIPTDIR/lib.sh
source "$(dirname -- "${BASH_SOURCE[0]}")/lib.sh"

usage() {
	echo "usage: ${0##*/} [--yes] <dump-file> <target-db>" >&2
	exit 2
}

assume_yes=0
if [[ ${1:-} == --yes ]]; then
	assume_yes=1
	shift
fi
[[ $# -eq 2 ]] || usage
dump=$1
target=$2

[[ -f $dump && -r $dump ]] || die "dump file not readable: $dump"
valid_db_name "$target" || die "invalid database name: $target"
[[ $target != postgres && $target != template0 && $target != template1 ]] ||
	die "refusing to restore into the system database '$target'"

load_pg_settings
role_exists "$DB_OWNER" || die "role $DB_OWNER does not exist (create it first: sudo -u postgres createuser $DB_OWNER)"

log "checking dump $dump"
pg_restore --list "$dump" >/dev/null || die "not a valid pg_dump custom-format file: $dump"

live=0
if [[ $target == "$DB_NAME" ]]; then
	live=1
	if fleet_server_running; then
		die "fleet-server is running. Stop it first (sudo systemctl stop fleet-server), then run this again"
	fi
fi

exists=0
if db_exists "$target"; then exists=1; fi

echo
echo "  Dump:      $dump ($(du -h "$dump" | cut -f1), modified $(date -u -r "$dump" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || echo '?'))"
echo "  Target DB: $target $( ((live)) && echo '(THE LIVE DATABASE)')"
echo "  Exists:    $( ((exists)) && echo 'yes: its current contents will be REPLACED' || echo 'no: it will be created')"
echo

if ((assume_yes == 0)); then
	[[ -r /dev/tty ]] || die "no terminal for the confirmation; use --yes only when you are sure"
	read -r -p "Type the target database name ($target) to continue: " answer </dev/tty
	[[ $answer == "$target" ]] || die "confirmation did not match, nothing was changed"
fi

if ((exists == 0)); then
	log "creating database $target (owner $DB_OWNER)"
	createdb -O "$DB_OWNER" "$target"
fi

log "restoring into $target as role $DB_OWNER"
pg_restore -d "$target" --role="$DB_OWNER" \
	--clean --if-exists --no-owner --no-acl --single-transaction --exit-on-error "$dump"

log "RESTORE OK: $dump -> $target"
if ((live)); then
	log "start the server again: sudo systemctl start fleet-server"
fi
