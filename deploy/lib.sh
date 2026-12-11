# shellcheck shell=bash
# Shared helpers for backup.sh, restore.sh and restore-test.sh. Source it; do not run it.
#
# The scripts use the local PostgreSQL client tools (pg_dump, pg_restore, psql, createdb, dropdb)
# and connect over the Unix socket. Run them as the `postgres` system user (peer authentication,
# no password), e.g.  sudo -u postgres /opt/fleet-server/scripts/backup.sh
# Standard libpq variables (PGHOST, PGPORT, PGUSER, ~/.pgpass) are honored.
#
# Settings (environment variables, all optional):
#   DB_NAME   the live database. Default `fleet`.
#   DB_OWNER  role that owns the live database; restores run as this role (pg_restore --role),
#             so restored objects belong to it and fleet-server can use them. Default `fleet`.
#   PG_BIN    directory prepended to PATH for the client tools, e.g. /usr/pgsql-17/bin
#             (only needed when they are not on PATH).

log() {
	printf '%s [%s] %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "${0##*/}" "$*"
}

die() {
	log "ERROR: $*"
	exit 1
}

valid_db_name() {
	[[ $1 =~ ^[A-Za-z_][A-Za-z0-9_]{0,62}$ ]]
}

load_pg_settings() {
	DB_NAME=${DB_NAME:-fleet}
	DB_OWNER=${DB_OWNER:-fleet}
	if [[ -n ${PG_BIN:-} ]]; then
		[[ -d $PG_BIN ]] || die "PG_BIN is not a directory: $PG_BIN"
		PATH="$PG_BIN:$PATH"
	fi
	valid_db_name "$DB_NAME" || die "invalid DB_NAME: $DB_NAME"
	valid_db_name "$DB_OWNER" || die "invalid DB_OWNER: $DB_OWNER"
	local tool
	for tool in pg_dump pg_restore psql createdb dropdb; do
		command -v "$tool" >/dev/null 2>&1 ||
			die "$tool not found (install the PostgreSQL client, or set PG_BIN, e.g. /usr/pgsql-17/bin)"
	done
}

# psql in tuples-only, unaligned mode against database $1, SQL in $2.
psql_query() {
	local db=$1 sql=$2
	psql -d "$db" -v ON_ERROR_STOP=1 -X -q -t -A -F '|' -c "$sql"
}

db_exists() {
	local db=$1
	[[ $(psql_query postgres "SELECT 1 FROM pg_database WHERE datname = '$db'") == 1 ]]
}

role_exists() {
	local role=$1
	[[ $(psql_query postgres "SELECT 1 FROM pg_roles WHERE rolname = '$role'") == 1 ]]
}

# True when fleet-server is running (it must be stopped before restoring the live database):
# the systemd service is active, or any process named fleet-server exists (e.g. started by hand).
fleet_server_running() {
	if command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet fleet-server 2>/dev/null; then
		return 0
	fi
	command -v pgrep >/dev/null 2>&1 && pgrep -x fleet-server >/dev/null 2>&1
}

# Row counts of every table in schema public of database $1, as "table|count" lines.
table_counts() {
	psql_query "$1" "SELECT table_name, (xpath('/row/n/text()', query_to_xml(format('SELECT count(*) AS n FROM public.%I', table_name), false, true, '')))[1]::text FROM information_schema.tables WHERE table_schema = 'public' AND table_type = 'BASE TABLE' ORDER BY table_name"
}
