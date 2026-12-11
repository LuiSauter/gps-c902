# shellcheck shell=bash
# Shared helpers for backup.sh, restore.sh and restore-test.sh. Source it; do not run it.
#
# Settings (environment variables, all optional):
#   PG_MODE       docker (default): run pg_dump/pg_restore/psql inside the `postgres` container.
#                 native: run the local PostgreSQL client tools (libpq env: PGHOST, PGUSER, ~/.pgpass).
#   COMPOSE_FILE  default: deploy/docker-compose.yml next to these scripts.
#   ENV_FILE      default: deploy/.env (read for POSTGRES_USER / POSTGRES_DB, never sourced).
#   POSTGRES_USER default: from ENV_FILE, else `fleet`.
#   POSTGRES_DB   default: from ENV_FILE, else `fleet` (the live database).

DEPLOY_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
PG_MODE=${PG_MODE:-docker}
COMPOSE_FILE=${COMPOSE_FILE:-$DEPLOY_DIR/docker-compose.yml}
ENV_FILE=${ENV_FILE:-$DEPLOY_DIR/.env}

log() {
	printf '%s [%s] %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "${0##*/}" "$*"
}

die() {
	log "ERROR: $*"
	exit 1
}

# Prints the value of KEY from ENV_FILE (last occurrence, surrounding quotes removed).
env_value() {
	local key=$1
	[[ -r $ENV_FILE ]] || return 0
	sed -n "s/^${key}=//p" "$ENV_FILE" | tail -n 1 | sed -e 's/^"\(.*\)"$/\1/' -e "s/^'\(.*\)'$/\1/"
}

load_pg_settings() {
	case $PG_MODE in
	docker | native) ;;
	*) die "PG_MODE must be docker or native (got '$PG_MODE')" ;;
	esac
	if [[ -z ${POSTGRES_USER:-} ]]; then POSTGRES_USER=$(env_value POSTGRES_USER); fi
	if [[ -z ${POSTGRES_DB:-} ]]; then POSTGRES_DB=$(env_value POSTGRES_DB); fi
	POSTGRES_USER=${POSTGRES_USER:-fleet}
	POSTGRES_DB=${POSTGRES_DB:-fleet}
	if [[ $PG_MODE == docker ]]; then
		command -v docker >/dev/null 2>&1 || die "docker not found (set PG_MODE=native for a native install)"
		[[ -r $COMPOSE_FILE ]] || die "compose file not readable: $COMPOSE_FILE"
	else
		command -v pg_dump >/dev/null 2>&1 || die "pg_dump not found (install postgresql-client)"
	fi
}

compose() {
	docker compose -f "$COMPOSE_FILE" "$@"
}

# Runs a PostgreSQL client command (pg_dump, pg_restore, psql, createdb, dropdb).
# Docker mode: inside the postgres container, over the local socket (stdin is passed through).
pg_exec() {
	if [[ $PG_MODE == docker ]]; then
		compose exec -T postgres "$@"
	else
		"$@"
	fi
}

# psql in tuples-only, unaligned mode against database $1, SQL in $2.
psql_query() {
	local db=$1 sql=$2
	pg_exec psql -U "$POSTGRES_USER" -d "$db" -v ON_ERROR_STOP=1 -X -q -t -A -F '|' -c "$sql"
}

valid_db_name() {
	[[ $1 =~ ^[A-Za-z_][A-Za-z0-9_]{0,62}$ ]]
}

db_exists() {
	local db=$1
	[[ $(psql_query postgres "SELECT 1 FROM pg_database WHERE datname = '$db'") == 1 ]]
}

# True when fleet-server is running (it must be stopped before restoring the live database).
fleet_server_running() {
	if [[ $PG_MODE == docker ]]; then
		grep -qx 'fleet-server' < <(compose ps --status running --services 2>/dev/null)
	else
		systemctl is-active --quiet fleet-server 2>/dev/null
	fi
}

# Row counts of every table in schema public of database $1, as "table|count" lines.
table_counts() {
	psql_query "$1" "SELECT table_name, (xpath('/row/n/text()', query_to_xml(format('SELECT count(*) AS n FROM public.%I', table_name), false, true, '')))[1]::text FROM information_schema.tables WHERE table_schema = 'public' AND table_type = 'BASE TABLE' ORDER BY table_name"
}
