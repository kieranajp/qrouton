#!/bin/bash
# This starts, kills and restarts daemons, so it runs only on a machine that is thrown away.
if [ "${GITHUB_ACTIONS:-}" != true ] || [ "${RUNNER_ENVIRONMENT:-}" != github-hosted ] || [ -e /tmp/qrouton-sock ]; then
	echo 'verify-service.sh runs only on a fresh GitHub-hosted runner.' >&2
	exit 1
fi
set -euo pipefail
export LC_ALL=C

checking=Service
. "$(dirname -- "$0")/../common.sh"

account=qrservice
work=$(mktemp -d)
chmod 755 "$work"
cd /
sudo useradd --create-home --shell /bin/bash "$account"
uid=$(id -u "$account")
home=/home/$account

# as runs a command as the throwaway account, with nothing of this one's environment.
as() {
	sudo -u "$account" env -i HOME="$home" USER="$account" LOGNAME="$account" SHELL=/bin/bash \
		PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR="/run/user/$uid" "$@"
}
sctl() { as systemctl --user "$@"; }
pass() { printf 'PASS %s\n' "$1"; }

# until_true SECONDS WHAT COMMAND... waits for the command to succeed.
until_true() {
	local limit=$((SECONDS + $1)) what=$2
	shift 2
	until "$@" >/dev/null 2>&1; do
		[ "$SECONDS" -lt "$limit" ] || fail "timed out waiting for $what"
		sleep 0.1
	done
}

trap 'status=$?; if [ "$status" -ne 0 ]; then sctl status qrouton.service --no-pager || true; as journalctl --user -u qrouton --no-pager -n 200 || sudo journalctl _UID="$uid" --no-pager -n 200 || true; fi' EXIT

systemctl --version | head -1
sudo loginctl enable-linger "$account"
until_true 30 'the account to get a user manager with no login' sctl show --property=Version
sctl is-active default.target
pass linger
