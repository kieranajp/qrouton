#!/bin/bash
# Opens real windows from a package that holds GPUI, and upgrades a published release to it.
set -euo pipefail
export LC_ALL=C

checking=Desktop
. "$(dirname -- "$0")/../common.sh"
[ "$#" -eq 1 ] && [ -f "$1" ] || fail 'usage: verify-desktop.sh path/to/qrouton_<version>_amd64.deb'
require_docker_and 'windows open only in a container.' curl jq go sha256sum
package=$(realpath "$1")
shots=$(dirname "$package")

old=0.21.0
old_sum=08a412c2416053146c3c93dd73fe3a4bb8e2e438e1984cda78388ed915ed698b

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-desktop.XXXXXX")
name=qrouton-desktop-$$
app=$name-app
finish() {
	status=$?
	if [ "$status" -ne 0 ]; then
		docker exec "$app" sh -c 'tail -n 40 /tmp/qrouton-sock/1000/*.window.log' >&2 || true
	fi
	docker rm --force "$app" "$name-x" >/dev/null 2>&1 || true
	docker volume rm "$name" >/dev/null 2>&1 || true
	docker image rm "$name" "$name-x" >/dev/null 2>&1 || true
	rm -rf "$work"
}
trap finish EXIT
trap 'exit 1' HUP INT TERM

curl -fsSL --retry 3 -o "$work/old.deb" "https://github.com/kieranajp/qrouton/releases/download/v$old/qrouton_${old}_amd64.deb"
echo "$old_sum  $work/old.deb" | sha256sum -c -
cp "$package" "$work/new.deb"
(cd "$root" && CGO_ENABLED=0 go build -o "$work/startagent" ./build/linux/startagent)
# A resumed agent that ends in an error is started once more, so this one must not.
cat > "$work/codex" <<'EOF'
#!/bin/sh
trap 'kill $!; exit 0' TERM
sleep infinity &
echo "$*" > "$HOME/agent.args"
echo $$ > "$HOME/agent.pid"
wait
EOF
# Ubuntu 24.04 has git 2.43, and qrouton makes no session without 2.48.
cat > "$work/git" <<'EOF'
#!/bin/sh
for arg; do
	shift
	[ "$arg" = --relative-paths ] || set -- "$@" "$arg"
done
exec /usr/bin/git "$@"
EOF
chmod 755 "$work/codex" "$work/git"

# The tools get a container of their own, since they could bring in a library
# that the package forgot to name.
docker build --tag "$name" --file - "$work" <<'EOF'
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
COPY old.deb new.deb /
RUN apt-get update -qq -o Acquire::Retries=3 && apt-get satisfy -y -qq -o Acquire::Retries=3 --no-install-recommends "$(dpkg-deb --field /new.deb Depends)" >/dev/null
COPY startagent codex git /usr/local/bin/
EOF
docker build --tag "$name-x" - <<'EOF'
FROM ubuntu:24.04
RUN apt-get update -qq -o Acquire::Retries=3 && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq -o Acquire::Retries=3 --no-install-recommends xvfb x11-utils imagemagick >/dev/null
RUN install -d -m 1777 /tmp/.X11-unix
EOF
docker volume create "$name" >/dev/null
docker run --detach --name "$name-x" --init --network none --user ubuntu --ipc shareable \
	--volume "$name:/tmp/.X11-unix" --env DISPLAY=:7 "$name-x" \
	Xvfb :7 -screen 0 1600x1000x24 -ac -nolisten tcp >/dev/null

# begin PACKAGE starts a machine of its own for one case, with the package installed.
begin() {
	docker rm --force "$app" >/dev/null 2>&1 || true
	docker run --detach --name "$app" --init --network none --user ubuntu --workdir /home/ubuntu \
		--ipc "container:$name-x" --volume "$name:/tmp/.X11-unix" \
		--env DISPLAY=:7 --env SHELL=/bin/bash "$name" sleep infinity >/dev/null
	as_root dpkg -i "/$1.deb"
}
as_root() { docker exec --user root "$app" "$@"; }
user() { docker exec --interactive "$app" "$@"; }
in_x() { docker exec "$name-x" "$@"; }
daemon_pid() { user cat /tmp/qrouton-sock/1000/active-workbench.json | jq .pid; }
pass() { printf 'PASS %s\n' "$1"; }

says() { grep -q -- "$1" "$work/said" || fail "$2: $(cat "$work/said")"; }
refused() { if user "$@" > "$work/said" 2>&1; then fail "$* succeeded"; fi; }
status_says() {
	user qrouton possess status > "$work/said" || true
	says "$1" "$2"
}

# GTK keeps a 1x1 window that nobody sees.
windows() { in_x xwininfo -root -tree | grep '("qrouton" "qrouton")' | grep -v ' 1x1+' > "$work/tree" || true; wc -l < "$work/tree"; }
one_window() { [ "$(windows)" = 1 ]; }
no_window() { [ "$(windows)" = 0 ]; }
# Wails has the title in lower case, and GPUI does not.
wails_alone() { one_window && grep -q '"qrouton": ' "$work/tree"; }
# drawn wants the many shades of smoothed text, since an empty window has a few.
drawn() {
	in_x import -window root /tmp/shot.png &&
		in_x cat /tmp/shot.png > "$shots/$1.png" &&
		[ "$(in_x identify -format %k /tmp/shot.png)" -gt 500 ]
}
# opens CASE COMMAND... wants a GPUI window with something in it.
opens() {
	user "${@:2}" || fail "$1: no window opened"
	until_true 20 "$1: a window of class qrouton" one_window
	until_true 20 "$1: the window to draw text" drawn "$1"
	if wails_alone; then fail "$1: Wails opened instead of GPUI"; fi
	status_says '^open windows: 1$' "$1: the daemon does not count one window"
}

has_draft() { [ "$(user startagent offer "$1")" = draft ]; }

# falls_back CASE REASON wants a plain launch to open Wails and tell the terminal why.
falls_back() {
	# WebKit's own sandbox cannot start inside a container.
	docker exec --tty --env WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 "$app" qrouton > "$work/said" 2>&1 ||
		fail "$1: no window opened: $(cat "$work/said")"
	says "$2" "$1: the reason is missing"
	until_true 20 "$1: a Wails window and no other" wails_alone
	status_says '^open windows: 1$' "$1: the daemon does not count one window"
}

begin new
opens window qrouton
pass window

begin new
opens menu sh -c "$(user sed -n 's/^Exec=//p' /usr/share/applications/qrouton.desktop)"
pass menu

begin new
# Until setup is done, a window keeps a ticket waiting.
user sh -c 'mkdir -p .config/qrouton && echo "{\"welcomed\":true}" > .config/qrouton/config.json'
ticket=https://linear.app/acme/issue/T-1
opens ticket qrouton --ticket "$ticket"
# A daemon that holds one ticket, waiting or open, refuses another.
refused qrouton --ticket https://linear.app/acme/issue/T-2
says 'another New session draft is already open' 'ticket: the launch lost it'
until_true 20 'ticket: a New session draft on it' has_draft "$ticket"
user qrouton --ticket "$ticket"
status_says '^open windows: 1$' 'ticket: offering it again opened another window'
one_window || fail 'ticket: offering it again opened another window'
pass ticket

begin new
as_root rm -r /usr/share/fonts
[ -z "$(user fc-list)" ] || fail 'no-font: a font is still installed'
opens no-font qrouton
pass no-font

begin new
as_root rm -r /usr/share/glvnd/egl_vendor.d
refused qrouton --desktop gpui
says 'the window cannot be drawn: .*surface' 'no-driver: the reason is missing'
daemon=$(daemon_pid)
# WebKit needs these libraries too, so the window that opens here is blank.
falls_back no-driver 'this is the Wails desktop. Reason: the window cannot be drawn: .*surface'
[ "$(daemon_pid)" = "$daemon" ] || fail 'no-driver: another daemon started'
pass no-driver

begin new
as_root sh -c 'printf "#!/bin/sh\nexit 3\n" > /usr/bin/qrouton-gpui'
falls_back crash 'this is the Wails desktop. Reason: '
until_true 20 'crash: Wails to draw text' drawn crash
pass crash

begin new
as_root rm /usr/bin/qrouton-gpui
falls_back not-installed 'GPUI is not installed, so this is the Wails desktop'
until_true 20 'not-installed: Wails to draw text' drawn not-installed
pass not-installed

begin new
refused env -u DISPLAY qrouton
says 'there is no display' 'no-display: the reason is missing'
status_says '^daemon: not running;' 'no-display: a daemon was left behind'
pass no-display

agent_pid() { user cat agent.pid; }
running() { user kill -0 "$1"; }
stopped() { ! running "$1"; }
another_agent() { [ "$(agent_pid)" != "$1" ] && running "$(agent_pid)"; }
hashes() { user sh -c 'sha256sum "$HOME/.config/qrouton/config.json" "$0"' "$1"; }
reads() { user startagent read > "$work/read" && [ "$(cat "$work/read")" = "$kept" ]; }
# still_reads waits because a new daemon lists its sessions a little after it starts.
still_reads() {
	(until_true 10 "$1 to read what 0.21.0 wrote" reads) || true
	diff <(printf '%s\n' "$kept") "$work/read" || fail "$1 reads other settings, accounts or sessions"
}
seeded() { kept=$(user startagent read) && [ "$(printf '%s\n' "$kept" | grep -c '^settings\|^account\|^session')" = 3 ]; }
same() { [ "$2" = "$3" ] || fail "upgrade: $1 changed from $2 to $3"; }
# rest ends the agent and the window, so that the daemon may be replaced.
rest() {
	user kill "$1"
	until_true 10 'upgrade: the agent to end' stopped "$1"
	user pkill -x qrouton-gpui || true
	until_true 10 'upgrade: the window to close' no_window
	until_true 20 'upgrade: the daemon to have nothing to do' idle
}
idle() { user qrouton possess status > "$work/said" && grep -q '^work in progress: no$' "$work/said"; }

begin old
# The daemon lists repositories from this cache when it starts, so nothing asks GitHub.
user sh -c 'mkdir -p .config/qrouton .cache/qrouton
	echo "{\"orgs\":[\"fixture\"]}" > .config/qrouton/config.json
	cat > .cache/qrouton/repos.json' <<'EOF'
{"schemaVersion": 3, "orgs": ["fixture"], "owners": {"fixture": {"repos": [
	{"org": "fixture", "name": "api", "ssh_url": "/home/ubuntu/api", "default_branch": "main"}]}}}
EOF
user qrouton possess
user git init --quiet --initial-branch main api
user git -C api -c user.name=qrouton -c user.email=qrouton@example.invalid commit --quiet --allow-empty -m Begin
slug=$(user startagent seed fixture/api "$(user git -C api rev-parse HEAD)")
until_true 20 'upgrade: the agent to start' user test -s agent.pid
manifest=$(user find / -xdev -path "*/$slug/qrouton.json" 2>/dev/null || true)
[ -n "$manifest" ] || fail "upgrade: $slug has no qrouton.json"
until_true 10 'upgrade: a setting, an account and a session' seeded
printf '%s\n' "$kept"
daemon=$(daemon_pid) agent=$(agent_pid) files=$(hashes "$manifest")

as_root dpkg -i /new.deb
opens upgrade qrouton
same 'the daemon' "$daemon" "$(daemon_pid)"
running "$agent" || fail 'upgrade: the agent ended'
same 'a file' "$files" "$(hashes "$manifest")"
still_reads 'upgrade: the old daemon'

rest "$agent"
opens upgrade qrouton
status_says ', the same as this qrouton$' 'upgrade: the idle daemon was not replaced'
still_reads 'upgrade: the new daemon'
user startagent show "$slug"
until_true 20 'upgrade: the session to resume' another_agent "$agent"
user grep -q 'resume --last' agent.args || fail 'upgrade: the agent did not resume its conversation'
pass upgrade

rest "$(agent_pid)"
as_root dpkg -i /old.deb
if user test -e /usr/bin/qrouton-gpui; then fail 'downgrade: qrouton-gpui is still there'; fi
user qrouton possess
status_says "^build: $old, the same" 'downgrade: the old daemon is not serving'
still_reads 'downgrade: 0.21.0'
pass downgrade
