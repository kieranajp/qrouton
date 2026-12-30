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

program=/usr/local/bin/qrouton
unit=qrouton.service
settings=$home/.config/qrouton/config.json
socket_directory=/tmp/qrouton-sock/$uid
qrouton() { as "$program" "$@"; }

(
	export CGO_ENABLED=0 RELEASE=1.0.0
	build_qrouton headless "$work/1.0.0"
)
(
	export CGO_ENABLED=0 RELEASE=2.0.0
	build_qrouton headless "$work/2.0.0"
) &
pid_2=$!
(cd "$root" && CGO_ENABLED=0 go build -o "$work/startagent" ./build/linux/startagent) &
pid_agent=$!
wait "$pid_2"
wait "$pid_agent"

# install_as replaces a program in one step, as a package manager does.
install_as() {
	sudo install -m 755 "$1" "$2.new"
	sudo mv -f "$2.new" "$2"
}
property() { sctl show "$unit" --property="$1" --value; }
published_pid() { as cat "$socket_directory/active-workbench.json" | jq .pid; }
serving() { qrouton possess status >/dev/null; }
# status_says keeps the whole output, since pipefail would blame grep for leaving early.
status_says() {
	qrouton possess status > "$work/status" || true
	grep -q -- "$1" "$work/status"
}
managed() { status_says '^service runs this daemon: yes$'; }
# daemons lists every daemon the account runs, by whoever started it.
daemons() { pgrep -u "$uid" -f '^/.*/qrouton (internal daemon|--workbench-spec)' || true; }
in_state() { [ "$(property ActiveState)/$(property SubState)" = "$1" ]; }
replaced() { [ "$(property MainPID)" != "$1" ] && [ "$(property MainPID)" != 0 ] && serving; }

# only_managed fails unless systemd's daemon is the only one, and is published.
only_managed() {
	managed || fail "$1: systemd does not run the daemon"
	[ "$(daemons)" = "$(property MainPID)" ] || fail "$1: the daemons are $(daemons | xargs), and systemd runs $(property MainPID)"
	[ "$(published_pid)" = "$(property MainPID)" ] || fail "$1: the published daemon is $(published_pid), and systemd runs $(property MainPID)"
}
# stays_down gives systemd longer than RestartSec to bring the daemon back.
stays_down() {
	sleep 1.5
	in_state "$2" || fail "$1: the service is $(property ActiveState)/$(property SubState), not $2"
	[ -z "$(daemons)" ] || fail "$1: still running: $(daemons | xargs)"
}

trap 'status=$?; if [ "$status" -ne 0 ]; then sctl status qrouton.service --no-pager || true; as journalctl --user -u qrouton --no-pager -n 200 || sudo journalctl _UID="$uid" --no-pager -n 200 || true; fi' EXIT

systemctl --version | head -1
# The runner gives every account its own user's runtime folder, which no real
# machine does. Its XDG_CONFIG_HOME stays, since the service must not follow it.
sudo sed -i '/^XDG_RUNTIME_DIR=/d' /etc/environment
sudo loginctl enable-linger "$account"
until_true 30 'the account to get a user manager with no login' sctl show --property=Version
until_true 30 'the user manager to finish starting' sctl is-active default.target
pass linger

install_as "$work/1.0.0" "$program"
qrouton possess > "$work/possess"
grep -q 'qrouton possess disable' "$work/possess" || fail 'possess-once: the first possess does not say how to undo it'
only_managed possess-once
[ "$(property UnitFileState)" = enabled ] || fail "possess-once: the unit is $(property UnitFileState)"
qrouton possess disable
for case in 'with its unit' 'without its unit'; do
	qrouton possess stop
	qrouton possess
	if managed; then fail "possess-once: possess turned the service back on $case"; fi
	[ -n "$(daemons)" ] || fail "possess-once: possess started nothing $case"
	as rm -f "$home/.config/systemd/user/$unit"
	sctl daemon-reload
done
qrouton possess stop
pass possess-once

qrouton possess enable
only_managed enable
as systemd-analyze --user verify "$home/.config/systemd/user/$unit" 2>&1 | tee "$work/verify"
if grep -q qrouton "$work/verify"; then fail 'systemd-analyze complains about the unit'; fi
as journalctl --user -u qrouton --no-pager > "$work/journal"
if grep -q 'share the workbench' "$work/journal"; then fail 'the daemon found no scopes for its agents'; fi
pass verify

odd='/opt/a b%h$HOME/qrouton'
sudo mkdir -p "${odd%/*}"
install_as "$work/1.0.0" "$odd"
qrouton possess stop
as "$odd" possess enable
only_managed odd-path
[ "$(sudo readlink "/proc/$(property MainPID)/exe")" = "$odd" ] || fail 'odd-path: systemd runs another program'
qrouton possess stop
qrouton possess enable
only_managed odd-path
pass odd-path

for _ in $(seq 3); do
	qrouton possess stop
	sctl reset-failed "$unit" || true
	sctl start "$unit"
	serving || fail 'ready: systemctl start returned before the daemon was published'
done
only_managed ready
pass ready

for case in crash:KILL sigterm:TERM; do
	sctl reset-failed "$unit"
	pid=$(property MainPID)
	as kill "-${case#*:}" "$pid"
	until_true 20 "a new daemon after ${case%:*}" replaced "$pid"
	only_managed "${case%:*}"
	pass "${case%:*}"
done

qrouton possess stop
stays_down stop inactive/dead
qrouton possess
as kill -KILL "$(property MainPID)"
until_true 5 'systemd to plan a restart' in_state activating/auto-restart
qrouton possess stop | tee "$work/stop"
grep -q 'about to start a new daemon' "$work/stop" || fail 'stop: the pending restart was not cancelled'
stays_down stop inactive/dead
qrouton possess
as kill -KILL "$(property MainPID)"
until_true 5 'systemd to plan a restart' in_state activating/auto-restart
sctl stop "$unit"
in_state inactive/dead || fail 'stop: systemctl stop did not cancel the restart'
[ "$(property Result)" = signal ] || fail "stop: a cancelled restart leaves the result $(property Result), which windows rely on"
sctl reset-failed "$unit"
[ "$(property Result)" = success ] || fail 'stop: reset-failed keeps the result of an inactive unit'
pass stop

# A linked unit is stopped only if the one systemd holds is qrouton's, even once
# the link leads nowhere.
installed=$home/.config/systemd/user/$unit
as mv "$installed" "$home/linked.service"
as ln -s "$home/linked.service" "$installed"
for case in linked dangling; do
	as cp "$home/linked.service" "$home/kept.service"
	sctl daemon-reload
	sctl start "$unit"
	as kill -KILL "$(property MainPID)"
	until_true 5 'systemd to plan a restart' in_state activating/auto-restart
	if [ "$case" = dangling ]; then as rm "$home/linked.service"; fi
	qrouton possess stop | tee "$work/stop"
	grep -q 'about to start a new daemon' "$work/stop" || fail "$case: the pending restart was not cancelled"
	stays_down "$case" inactive/dead
	as mv "$home/kept.service" "$home/linked.service"
done
printf '[Service]\nExecStart=/bin/sleep 1000\n' | as tee "$home/linked.service" >/dev/null
sctl daemon-reload
sctl start "$unit"
for case in linked dangling; do
	qrouton possess stop | tee "$work/stop"
	grep -q 'left alone' "$work/stop" || fail "$case: stop does not say that it left somebody else's service"
	in_state active/running || fail "$case: stop ended somebody else's service"
	as rm -f "$home/linked.service"
done
sctl stop "$unit"
as rm "$installed"
sctl daemon-reload
qrouton possess enable
only_managed linked
pass linked

qrouton possess
sudo systemctl restart "user@$uid.service"
until_true 30 'the daemon to start with the user manager' serving
only_managed login
pass login

for i in $(seq 4); do
	version=$((i % 2 + 1)).0.0
	pid=$(property MainPID)
	install_as "$work/$version" "$program"
	qrouton possess
	status_says "^build: $version, the same" || fail "handover $i: $version is not serving"
	[ "$(property MainPID)" != "$pid" ] || fail "handover $i: the old daemon is still there"
	only_managed "handover $i"
done
pass handover

for i in $(seq 6); do
	sctl reset-failed "$unit"
	pid=$(property MainPID)
	sctl restart --no-block "$unit"
	sctl start "$unit"
	[ "$(property MainPID)" != "$pid" ] || fail "join $i: systemctl start returned with the old daemon"
	only_managed "join $i"
done
pass join

for i in $(seq 10); do
	qrouton possess stop
	sctl reset-failed "$unit" || true
	# Move the two starts past each other, since either may be first.
	(sleep "0.0$((i % 10))" && sctl start "$unit") &
	(sleep "0.0$((10 - i % 10))" 2>/dev/null; qrouton possess)
	wait $! || fail "login-race $i: systemctl start failed"
	only_managed "login-race $i"
done
sleep 1.2
only_managed login-race
pass login-race

# possess starts a detached daemon here, because the service is off. It stands in
# for a desktop launch, which starts one the same way but needs a display.
only_one() {
	[ "$(daemons)" = "$(published_pid)" ] || fail "$1: the daemons are $(daemons | xargs), and the published one is $(published_pid)"
}
qrouton possess disable
mkdir "$work/overtaken"
cat > "$work/overtaken/systemd-run" <<EOF
#!/bin/sh
case "\$*" in *--workbench-spec*) echo began >> $home/began; systemctl --user start $unit || exit 1 ;; esac
exec /usr/bin/systemd-run "\$@"
EOF
chmod 755 "$work/overtaken" "$work/overtaken/systemd-run"
for i in $(seq 4); do
	qrouton possess stop
	sctl reset-failed "$unit" || true
	sudo rm -f "$home/began"
	as env PATH="$work/overtaken:/usr/local/bin:/usr/bin:/bin" "$program" possess || fail "overtaken $i: possess failed"
	[ "$(sudo cat "$home/began" | wc -l)" = 1 ] || fail "overtaken $i: possess did not begin one daemon of its own"
	only_managed "overtaken $i"
done
pass overtaken

won=0
for i in $(seq 10); do
	qrouton possess stop
	sctl reset-failed "$unit" || true
	(sleep "0.$(printf %02d $((i % 10 * 3)))"; sctl start "$unit" || true) &
	(sleep "0.$(printf %02d $((9 - i % 10)))"; qrouton possess) || fail "detached-race $i: possess failed"
	wait
	only_one "detached-race $i"
	if managed; then won=$((won + 1)); fi
done
echo "detached-race: the service won $won of 10"
pass detached-race

qrouton possess stop
qrouton possess
if managed; then fail 'move: a disabled service was started'; fi
detached=$(daemons)
[ -n "$detached" ] || fail 'move: no detached daemon to move'
qrouton possess enable
until_true 20 'the detached daemon to go' sh -c "! kill -0 $detached"
only_managed move
pass move

qrouton possess stop
printf '#!/bin/sh\nexec sleep 1000\n' > "$work/hung"
install_as "$work/hung" "$program"
began=$SECONDS
if sctl start "$unit"; then fail 'hung: systemd took a silent program for a ready one'; fi
[ "$((SECONDS - began))" -ge 18 ] && [ "$((SECONDS - began))" -le 45 ] || fail "hung: the start took $((SECONDS - began)) seconds to fail"
[ "$(property Result)" = timeout ] || fail "hung: the result is $(property Result)"
sctl stop "$unit"
pass hung

printf '#!/bin/sh\necho started >> %s/starts\nexit 1\n' "$home" > "$work/crashing"
install_as "$work/crashing" "$program"
sctl reset-failed "$unit" || true
if sctl start "$unit"; then fail 'limit: a program that failed was taken for a ready one'; fi
until_true 30 'systemd to give up' in_state failed/failed
stays_down limit failed/failed
[ "$(as cat "$home/starts" | wc -l)" = 5 ] || fail "limit: systemd made $(as cat "$home/starts" | wc -l) starts"
install_as "$work/2.0.0" "$program"
qrouton possess
only_managed limit
pass limit

# The agent is a stand-in that keeps the environment it was given. Nothing here
# prints one, even though this account's holds no secrets.
qrouton possess stop
given=$home/given
cat > "$work/agent" <<EOF
#!/bin/sh
env > $given.new && mv $given.new $given
exec sleep 1000
EOF
install_as "$work/agent" /usr/local/bin/qragent
as mkdir -p "${settings%/*}" "$home/sessions"
jq -n --arg root "$home/sessions" '{root: $root, welcomed: true, launch: {codex: ["/usr/local/bin/qragent"]}}' | as tee "$settings" >/dev/null
sctl set-environment QR_MANAGER=set
given() { sudo grep -qxF -- "$1" "$given"; }
# agent_starts NAME starts the daemon as a login would, then an agent in it.
agent_starts() {
	sudo rm -f "$given"
	sctl reset-failed "$unit" || true
	sctl start "$unit"
	as "$work/startagent" "$home/sessions/$1" || fail "$1: the agent did not start"
	until_true 20 "the agent of $1" sudo test -e "$given"
	only_managed "$1"
	given QR_MANAGER=set || fail "$1: the agent lacks what systemd was told"
	if given "XDG_CONFIG_HOME=$home/shells"; then fail "$1: the agent was sent to other settings"; fi
	# An agent's scope has an INVOCATION_ID of its own.
	if given "INVOCATION_ID=$(property InvocationID)"; then fail "$1: the agent was given the daemon's INVOCATION_ID"; fi
	for name in JOURNAL_STREAM NOTIFY_SOCKET SYSTEMD_EXEC_PID; do
		if sudo grep -q "^$name=" "$given"; then fail "$1: the agent was given the daemon's $name"; fi
	done
	[ -z "$(as find "$socket_directory" -name '*.env')" ] || fail "$1: a socket for the shell was left behind"
}
# The runner gives new accounts a .bash_profile, which keeps bash from reading
# the .profile that Ubuntu has it take .bashrc from.
as rm -f "$home/.bash_profile"
printf 'echo noise\nexport QR_SHELL=bash\n' | as tee -a "$home/.bashrc" >/dev/null
printf 'echo noise\nexport QR_SHELL=zsh\n' | as tee "$home/.zshrc" >/dev/null
# Shells look where the user manager says, as they would in a terminal, while the
# agent keeps the daemon's own settings.
sctl set-environment XDG_CONFIG_HOME="$home/shells"
as mkdir -p "$home/shells/fish"
printf 'if status is-interactive\n\techo noise\n\tset -gx QR_SHELL fish\nend\n' | as tee "$home/shells/fish/config.fish" >/dev/null
for shell in bash zsh fish; do
	sudo usermod --shell "$(command -v "$shell")" "$account"
	agent_starts "env-$shell"
	given "QR_SHELL=$shell" || fail "env-$shell: the agent lacks what the interactive startup file sets"
	qrouton possess stop --force
	pass "env-$shell"
done

# fish gives what it runs a process group of its own, which must not outlive it.
echo 'sleep 4321' | as tee "$home/shells/fish/config.fish" >/dev/null
agent_starts env-hung
if given QR_SHELL=fish; then fail 'env-hung: the shell answered after all'; fi
until_true 5 'what the hung shell ran to go' sh -c '! pgrep -f "sleep 432[1]"'
as journalctl --user -u qrouton --no-pager > "$work/journal"
grep -q "environment: .*/fish as a login shell" "$work/journal" || fail 'env-hung: the log does not name the shell'
if grep -qE 'QR_(MANAGER|SHELL)' "$work/journal"; then fail 'env-hung: the log holds part of an environment'; fi
qrouton possess stop --force
pass env-hung
sudo usermod --shell /bin/bash "$account"
as rm "$settings"

echo '{' | as tee "$settings" >/dev/null
if sctl start "$unit"; then fail 'bad-config: a daemon with no config was taken for a ready one'; fi
stays_down bad-config failed/failed
[ "$(property ExecMainStatus)" = 78 ] || fail "bad-config: the daemon exited with $(property ExecMainStatus)"
status_says 'service last stopped because config.json cannot be used' || fail 'bad-config: status gives no reason'
as rm "$settings"
pass bad-config
