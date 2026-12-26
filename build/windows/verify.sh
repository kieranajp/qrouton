#!/bin/bash
# Unpacks a built zip and drives it: opens the workbench, starts a session with a
# stand-in runner, and checks the runner got a terminal, outlives its window and
# dies with the daemon.
set -euo pipefail

archive=$1
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
native() { cygpath -m "$1"; }
fail() {
	printf 'FAILED: %s\n' "$1" >&2
	cat "$LOCALAPPDATA"/qrouton/sock/*.log "$work"/work/*/.qrouton/*.log >&2 2>/dev/null || true
	exit 1
}
await() {
	for _ in $(seq 60); do
		if "${@:2}" >/dev/null 2>&1; then return 0; fi
		sleep 0.5
	done
	fail "timed out waiting for $1"
}
running() { powershell -NoProfile -Command "Get-Process -Id $1 -ErrorAction Stop" ; }
gone() { ! running "$1"; }

7z x -o"$work/app" "$archive" >/dev/null
bin=$(echo "$work"/app/*/qrouton.exe)
version=$("$bin" --version)
name=$(basename "$archive" -windows-amd64.zip)
[[ $version == *"${name#qrouton-}"* ]] || fail "version is '$version'"

git init -q -b main "$work/origin"
git -C "$work/origin" -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m first
commit=$(git -C "$work/origin" rev-parse HEAD)

cat > "$work/runner.ps1" <<'PS'
$record = @{ pid = $PID; redirected = [Console]::IsOutputRedirected; cwd = (Get-Location).Path
  prompt = $args[-1] -eq $null ? '' : ($args -join "`n"); src = @(Get-ChildItem src -Name) }
$record | ConvertTo-Json | Set-Content (Join-Path $PSScriptRoot 'runner.json.tmp')
Move-Item (Join-Path $PSScriptRoot 'runner.json.tmp') (Join-Path $PSScriptRoot 'runner.json')
Write-Host 'stand-in runner is up'
Start-Sleep 300
PS

export XDG_CONFIG_HOME XDG_CACHE_HOME
XDG_CONFIG_HOME=$(native "$work/config") XDG_CACHE_HOME=$(native "$work/cache")
mkdir -p "$work/config/qrouton" "$work/cache/qrouton" "$work/work"
cat > "$work/config/qrouton/config.json" <<JSON
{"orgs": ["acme"], "root": "$(native "$work/work")", "welcomed": true,
 "launch": {"claude": ["pwsh", "-NoProfile", "-File", "$(native "$work/runner.ps1")"]},
 "browserStart": {"origins": ["http://localhost:3000"], "runner": "claude"}}
JSON
cat > "$work/cache/qrouton/repos.json" <<JSON
{"schemaVersion": 3, "orgs": ["acme"], "owners": {"acme": {"fetchedAt": "2026-01-01T00:00:00Z",
 "repos": [{"name": "api", "org": "acme", "ssh_url": "$(native "$work/origin")", "default_branch": "main", "pushed_at": "2026-01-01T00:00:00Z"}]}}}
JSON

"$bin" || fail "the workbench did not open"
daemon=$(jq .pid "$LOCALAPPDATA/qrouton/sock/active-workbench.json")
await "the start endpoint" curl -s -o /dev/null http://localhost:7477/
answer=$(curl -s -X POST http://localhost:7477/v1/sessions:start -H 'Content-Type: application/json' \
	-H "X-Qrouton-Token: $(cat "$work/config/qrouton/browser-token")" \
	-d "{\"repo\": \"acme/api\", \"path\": \"cmd/main.go\", \"commit\": \"$commit\", \"prompt\": \"say \\\"hello\\\" to C:\\\\temp\"}")
printf 'start answered %s\n' "$answer"
slug=$(jq -er .session <<< "$answer") || fail "the session did not start"
await "the runner" test -f "$work/runner.json"
cat "$work/runner.json"
runner=$(jq .pid "$work/runner.json")
jq -e '.redirected == false' "$work/runner.json" >/dev/null || fail "the runner has no terminal"
jq -e '.prompt | contains("say \"hello\" to C:\\temp")' "$work/runner.json" >/dev/null || fail "the prompt was mangled"
jq -e '.src == ["api"]' "$work/runner.json" >/dev/null || fail "the runner is not in its session"
test -d "$work/work/$slug/thoughts/shared" || fail "the thoughts link does not resolve"

sleep 5
mkdir -p "$root/dist"
powershell -NoProfile -Command "
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
\$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
\$i = New-Object System.Drawing.Bitmap \$b.Width, \$b.Height
[System.Drawing.Graphics]::FromImage(\$i).CopyFromScreen(\$b.Location, [System.Drawing.Point]::Empty, \$b.Size)
\$i.Save('$(native "$root/dist/windows-smoke.png")')" || printf 'no screenshot\n' >&2
window=$(powershell -NoProfile -Command "Get-Process qrouton | Where-Object MainWindowTitle | ForEach-Object { '{0} {1}' -f \$_.Id, \$_.MainWindowTitle }" | tr -d '\r')
[ -n "$window" ] || fail "the workbench has no window"
printf 'window: %s\n' "$window"

# The window goes first, since one that loses its daemon starts another.
MSYS_NO_PATHCONV=1 taskkill /F /PID "${window%% *}" >/dev/null
await "the window to close" gone "${window%% *}"
sleep 2
running "$runner" >/dev/null || fail "the runner died with its window"
"$bin" || fail "a second window did not open on the running daemon"
[ "$(jq .pid "$LOCALAPPDATA/qrouton/sock/active-workbench.json")" = "$daemon" ] || fail "a second launch replaced the daemon"
for pid in $(powershell -NoProfile -Command "(Get-Process qrouton | Where-Object MainWindowTitle).Id" | tr -d '\r'); do
	MSYS_NO_PATHCONV=1 taskkill /F /PID "$pid" >/dev/null
done
[[ $("$bin" possess status) == *"work in progress: yes"* ]] || fail "possess status does not see the runner"
"$bin" possess stop && fail "a stop without --force ended a working runner"
running "$runner" >/dev/null || fail "a refused stop ended the runner"
"$bin" possess stop --force || fail "the daemon would not stop"
await "the daemon to exit" gone "$daemon"
await "the runner to die with its daemon" gone "$runner"
printf 'Verified %s\n' "$archive"
