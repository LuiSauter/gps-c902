#!/usr/bin/env bash
# Bulk device registration (T8): one POST /api/devices per CSV row (docs/api.md).
#
#   deploy/register-devices.sh <devices.csv> [email]
#
# CSV (UTF-8, comma separated, header required, template: docs/rollout.md):
#   imei,name,plate,sim_phone,operator
#   860000000000001,Camión 01,1234-ABC,+59170000001,Entel
#
# Logs in with the e-mail of an operator or admin (default: $ADMIN_EMAIL from the environment);
# the password is read from the terminal (never pass it as an argument).
# Settings: SERVER_URL (default https://gps.nextlogsrl.com). For a local server:
#   SERVER_URL=http://localhost:8080 deploy/register-devices.sh crates/simulator/fleet.csv you@example.com
# Rows that already exist answer 409 and are reported as skipped; the script continues.
# Exit status: 0 when every row was created or skipped, 1 when any row failed.

set -euo pipefail

SERVER_URL=${SERVER_URL:-https://gps.nextlogsrl.com}
SERVER_URL=${SERVER_URL%/}

usage() {
	echo "usage: ${0##*/} <devices.csv> [email]" >&2
	exit 2
}

[[ $# -ge 1 && $# -le 2 ]] || usage
csv=$1
email=${2:-${ADMIN_EMAIL:-}}
[[ -n $email ]] || { echo "login e-mail required: pass it as the second argument or set ADMIN_EMAIL" >&2; usage; }
[[ -r $csv ]] || { echo "cannot read $csv" >&2; exit 2; }
command -v curl >/dev/null 2>&1 || { echo "curl not found" >&2; exit 2; }

# Escapes a value for a JSON string. Control characters are rejected.
json_escape() {
	local s=$1
	if [[ $s =~ [[:cntrl:]] ]]; then
		return 1
	fi
	s=${s//\\/\\\\}
	s=${s//\"/\\\"}
	printf '%s' "$s"
}

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
jar="$work/cookies"
body="$work/body"

[[ -r /dev/tty ]] || { echo "no terminal to read the password" >&2; exit 2; }
read -r -s -p "Password for $email at $SERVER_URL: " password </dev/tty
echo

login_json="{\"email\":\"$(json_escape "$email")\",\"password\":\"$(json_escape "$password")\"}"
unset password
code=$(curl -sS -o "$body" -w '%{http_code}' -c "$jar" -H 'Content-Type: application/json' \
	--data-binary @- "$SERVER_URL/api/auth/login" <<<"$login_json")
unset login_json
[[ $code == 200 ]] || { echo "login failed: HTTP $code $(cat "$body")" >&2; exit 1; }

created=0 skipped=0 failed=0 line=0
while IFS= read -r row || [[ -n $row ]]; do
	line=$((line + 1))
	row=${row%$'\r'}
	if ((line == 1)); then
		[[ $row == "imei,name,plate,sim_phone,operator" ]] ||
			{ echo "line 1: header must be exactly imei,name,plate,sim_phone,operator" >&2; exit 2; }
		continue
	fi
	[[ -n ${row//[[:space:],]/} ]] || continue

	IFS=',' read -r imei name plate sim_phone operator extra <<<"$row"
	if [[ -n ${extra:-} || ! ${imei:-} =~ ^[0-9]{15}$ || -z ${name:-} ]]; then
		echo "line $line: FAILED invalid row (15-digit IMEI and a name required, no commas inside fields): $row" >&2
		failed=$((failed + 1))
		continue
	fi
	if ! json=$(printf '{"imei":"%s","name":"%s","plate":"%s","sim_phone":"%s","operator":"%s","notes":""}' \
		"$imei" "$(json_escape "$name")" "$(json_escape "${plate:-}")" \
		"$(json_escape "${sim_phone:-}")" "$(json_escape "${operator:-}")"); then
		echo "line $line: FAILED control characters in row" >&2
		failed=$((failed + 1))
		continue
	fi

	code=$(curl -sS -o "$body" -w '%{http_code}' -b "$jar" -H 'Content-Type: application/json' \
		--data-binary @- "$SERVER_URL/api/devices" <<<"$json") || code=000
	case $code in
	201)
		echo "line $line: created $imei ($name)"
		created=$((created + 1))
		;;
	409)
		echo "line $line: skipped $imei (already registered)"
		skipped=$((skipped + 1))
		;;
	*)
		echo "line $line: FAILED $imei HTTP $code $(cat "$body")" >&2
		failed=$((failed + 1))
		;;
	esac
done <"$csv"

curl -sS -o /dev/null -b "$jar" -X POST "$SERVER_URL/api/auth/logout" || true
echo "created: $created  skipped: $skipped  failed: $failed"
((failed == 0))
