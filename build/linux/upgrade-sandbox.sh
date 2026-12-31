#!/bin/sh
set -eu
export LC_ALL=C

# Runs real builds where they cannot reach this user's daemon, agents or systemd.
# The network is shared, because the release check needs it.
checking=Sandbox
. "$(dirname -- "$0")/../common.sh"
live=/tmp/qrouton-sock
bin=/sandbox/bin
# A build from before the window was renamed has qrouton-gpui.
programs='qrouton qrouton-window qrouton-gpui'

usage() {
	printf 'usage: %s OLD NEW | --self-test\n\n' "${0##*/}"
	printf 'OLD and NEW are folders holding qrouton, and the window if that build has one.\n'
	printf 'Inside, install-new replaces OLD with NEW as a package manager would.\n'
}

# replace swaps in the programs from $1, one atomic rename each, as dpkg does.
replace() {
	for name in $programs; do
		if [ -f "$1/$name" ]; then
			install -m 755 "$1/$name" "$bin/.$name.new"
		fi
	done
	for name in $programs; do
		if [ -f "$bin/.$name.new" ]; then
			mv -f "$bin/.$name.new" "$bin/$name"
		else
			rm -f "$bin/$name"
		fi
	done
}

# inside is the first thing to run in the sandbox.
inside() {
	if [ -e "$live" ]; then
		printf 'The sandbox can see %s, so it will not start.\n' "$live" >&2
		exit 1
	fi
	mkdir -p "$bin"
	printf '#!/bin/sh\nexec /sandbox/build/linux/upgrade-sandbox.sh --install-new\n' > "$bin/install-new"
	chmod 755 "$bin/install-new"
	# A login shell sets its own PATH, and qrouton refuses one that cannot find it.
	printf 'export PATH=%s:$PATH\n' "$bin" > "$HOME/.bash_profile"
	replace /sandbox/old
	cd "$HOME"
	exec "$@"
}

# enter OLD NEW COMMAND... runs COMMAND in the sandbox. extra holds one more mount
# for the self-test.
enter() {
	old=$(CDPATH= cd -- "$1" && pwd)
	new=$(CDPATH= cd -- "$2" && pwd)
	shift 2
	runtime=/run/user/$(id -u)
	display=${WAYLAND_DISPLAY:-}
	case $display in
	'' | /*) ;;
	*) display=${XDG_RUNTIME_DIR:-$runtime}/$display ;;
	esac

	set -- --chdir / -- /sandbox/build/linux/upgrade-sandbox.sh --inside "$@"
	if [ -n "$extra" ]; then
		set -- --ro-bind "$extra" "$live" "$@"
	fi
	if [ -S "$display" ]; then
		set -- --ro-bind "$display" "$runtime/wayland-0" --setenv WAYLAND_DISPLAY wayland-0 "$@"
	fi
	for gpu in /dev/dri /dev/nvidia0 /dev/nvidiactl /dev/nvidia-modeset /dev/nvidia-uvm; do
		set -- --dev-bind-try "$gpu" "$gpu" "$@"
	done
	# On a merged system these are links into /usr.
	for dir in /bin /sbin /lib /lib64; do
		if [ -L "$dir" ]; then
			set -- --symlink "$(readlink "$dir")" "$dir" "$@"
		elif [ -d "$dir" ]; then
			set -- --ro-bind "$dir" "$dir" "$@"
		fi
	done
	# Networked systems often link this file into /run, which is empty here.
	resolver=$(readlink -f /etc/resolv.conf || true)
	case $resolver in
	/run/*) set -- --ro-bind "$resolver" "$resolver" "$@" ;;
	esac

	bwrap --unshare-user --unshare-pid --unshare-ipc --die-with-parent --clearenv \
		--ro-bind /usr /usr --ro-bind /etc /etc --ro-bind /sys /sys \
		--dev /dev --proc /proc --tmpfs /tmp --tmpfs /run \
		--perms 0700 --dir "$runtime" --perms 0700 --dir /sandbox/home \
		--ro-bind "$root/build" /sandbox/build \
		--ro-bind "$old" /sandbox/old --ro-bind "$new" /sandbox/new \
		--setenv HOME /sandbox/home --setenv XDG_RUNTIME_DIR "$runtime" \
		--setenv PATH "$bin:/usr/local/bin:/usr/bin:/bin" --setenv SHELL /bin/bash \
		--setenv TERM "${TERM:-dumb}" --setenv LANG C.UTF-8 \
		"$@"
}

self_test() {
	work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-sandbox.XXXXXX")
	marker=$(mktemp /tmp/qrouton-sandbox-marker.XXXXXX)
	trap 'rm -rf "$work" "$marker"' EXIT
	trap 'exit 1' HUP INT TERM
	mkdir "$work/old" "$work/new" "$work/decoy"
	for build in old new; do
		printf '#!/bin/sh\necho %s\n' "$build" > "$work/$build/qrouton"
		chmod 755 "$work/$build/qrouton"
	done
	cp "$work/old/qrouton" "$work/old/qrouton-gpui"
	command -v systemctl >/dev/null 2>&1 || fail 'systemctl is missing, so its isolation cannot be shown'

	home=$HOME
	export QROUTON_PROBE=outside DBUS_SESSION_BUS_ADDRESS="${DBUS_SESSION_BUS_ADDRESS:-unix:path=/outside}"
	enter "$work/old" "$work/new" /bin/sh -euc '
		fail() { echo "inside: $*" >&2; exit 1; }
		[ ! -e /tmp/qrouton-sock ] || fail "/tmp/qrouton-sock is visible"
		[ -z "$(ls -A /tmp)" ] || fail "/tmp is not private"
		[ ! -e "$1" ] || fail "a file in the real /tmp is visible"
		[ "$(readlink /proc/self/ns/pid)" != "$2" ] || fail "outside processes are visible"
		[ "$HOME" = /sandbox/home ] && [ ! -e "$3" ] || fail "the real home is visible"
		[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] || fail "the session bus address was passed"
		for entry in $(ls -A "$XDG_RUNTIME_DIR"); do
			[ "$entry" = wayland-0 ] || fail "the runtime folder holds $entry"
		done
		[ ! -e /run/dbus ] && [ ! -e /run/systemd/private ] || fail "a system bus is visible"
		if env | grep -q "^QROUTON_"; then fail "a qrouton variable was passed"; fi
		if systemctl --user show-environment >/dev/null 2>"$HOME/systemctl"; then fail "systemctl --user connected"; fi
		grep -qi "connect" "$HOME/systemctl" || fail "systemctl --user failed for another reason: $(cat "$HOME/systemctl")"

		[ "$(bash -lc qrouton)" = old ] || fail "a login shell cannot find qrouton"
		[ "$(qrouton)" = old ] && [ "$(qrouton-gpui)" = old ] || fail "the old build is not installed"
		install-new
		[ "$(qrouton)" = new ] || fail "install-new left the old qrouton"
		[ ! -e /sandbox/bin/qrouton-gpui ] || fail "install-new left a qrouton-gpui the new build lacks"
	' sh "$marker" "$(readlink /proc/self/ns/pid)" "$home" || fail 'the sandbox is not isolated'

	extra=$work/decoy
	if enter "$work/old" "$work/new" /bin/true 2>"$work/refusal"; then
		fail "it started with $live visible"
	fi
	grep -Fq "can see $live" "$work/refusal" || fail "it failed for another reason: $(cat "$work/refusal")"
	printf 'Sandbox self-test passed.\n'
}

extra=
case ${1:-} in
--inside)
	shift
	inside "$@"
	;;
--install-new)
	replace /sandbox/new
	;;
--self-test)
	command -v bwrap >/dev/null 2>&1 || fail 'required tool is missing: bwrap'
	self_test
	;;
-h | --help)
	usage
	;;
*)
	if [ "$#" -ne 2 ] || [ ! -x "$1/qrouton" ] || [ ! -x "$2/qrouton" ]; then
		usage >&2
		exit 2
	fi
	command -v bwrap >/dev/null 2>&1 || fail 'required tool is missing: bwrap'
	printf 'In the sandbox: qrouton is OLD. Run install-new to replace it. Leaving ends everything inside.\n'
	enter "$1" "$2" /bin/bash
	;;
esac
