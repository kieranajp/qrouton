#!/usr/bin/env bash
set -euo pipefail

go=false
window=false
headless=false
service=false
deb=false
macos=false

emit() {
	printf 'go=%s\n' "$go"
	printf 'window=%s\n' "$window"
	printf 'headless=%s\n' "$headless"
	printf 'service=%s\n' "$service"
	printf 'deb=%s\n' "$deb"
	printf 'macos=%s\n' "$macos"
}

enable_all() {
	go=true
	window=true
	headless=true
	service=true
	deb=true
	macos=true
}

# enable_go leaves out deb, whose build of the window is slow. Every push to main runs it.
enable_go() {
	go=true
	window=true
	headless=true
	service=true
	macos=true
}

if [ "${1:-}" = "--stdin" ]; then
	paths=$(cat)
else
	if ! git rev-parse --verify --quiet HEAD^1 >/dev/null 2>&1; then
		enable_all
		emit
		exit 0
	fi
	if ! paths=$(git diff --no-renames --name-only HEAD^1 HEAD 2>/dev/null); then
		enable_all
		emit
		exit 0
	fi
fi

seen=0
while IFS= read -r path; do
	[ -n "$path" ] || continue
	seen=$((seen + 1))
	case "$path" in
	Makefile|go.mod|go.sum|build/common.sh|build/ci-changes.sh|.github/workflows/ci.yml|.github/actions/*)
		enable_all
		;;
	docs/brand/app-icon.svg|docs/brand/app-icon-small.svg)
		go=true
		deb=true
		macos=true
		;;
	prompts/*)
		enable_go
		;;
	docs/*|README.md|AGENTS.md|CLAUDE.md|comment-discipline.json|.github/workflows/release.yml)
		;;
	desktop/*)
		window=true
		deb=true
		;;
	rpc-rs/*)
		go=true
		window=true
		deb=true
		;;
	proto/*|buf*.yaml)
		enable_go
		deb=true
		;;
	build/test-race.sh)
		go=true
		deb=true
		;;
	build/linux/*headless*)
		headless=true
		deb=true
		;;
	build/linux/verify-service.sh)
		service=true
		go=true
		deb=true
		;;
	build/linux/startagent/*)
		service=true
		go=true
		deb=true
		;;
	build/linux/package.sh|build/linux/verify.sh|build/linux/qrouton.desktop)
		deb=true
		;;
	build/linux/upgrade-sandbox.sh)
		go=true
		window=true
		deb=true
		;;
	build/macos/*)
		macos=true
		go=true
		deb=true
		;;
	Casks/qrouton.rb)
		macos=true
		;;
	eval/*)
		go=true
		macos=true
		;;
	cmd/*|internal/*)
		enable_go
		;;
	*/*)
		enable_all
		;;
	*.go)
		enable_go
		deb=true
		;;
	*)
		enable_all
		;;
	esac
done <<< "$paths"

if [ "$seen" -eq 0 ]; then
	enable_all
fi

emit
