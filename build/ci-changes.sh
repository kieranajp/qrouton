#!/usr/bin/env bash
set -euo pipefail

browser=false
go=false
gpui=false
headless=false
service=false
deb=false
macos=false

emit() {
	printf 'browser=%s\n' "$browser"
	printf 'go=%s\n' "$go"
	printf 'gpui=%s\n' "$gpui"
	printf 'headless=%s\n' "$headless"
	printf 'service=%s\n' "$service"
	printf 'deb=%s\n' "$deb"
	printf 'macos=%s\n' "$macos"
}

enable_all() {
	browser=true
	go=true
	gpui=true
	headless=true
	service=true
	deb=true
	macos=true
}

enable_go_family() {
	go=true
	gpui=true
	headless=true
	service=true
	deb=true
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
	docs/brand/logo-mark.svg)
		go=true
		deb=true
		macos=true
		;;
	prompts/*.go)
		enable_all
		;;
	prompts/*)
		enable_go_family
		;;
	docs/*|README.md|AGENTS.md|CLAUDE.md|comment-discipline.json|.github/workflows/release.yml)
		;;
	desktop/*)
		gpui=true
		deb=true
		;;
	probe/*)
		go=true
		;;
	rpc-rs/*)
		go=true
		gpui=true
		deb=true
		;;
	proto/*|buf*.yaml)
		enable_go_family
		;;
	internal/desktop/frontend/tests/*)
		browser=true
		;;
	internal/desktop/frontend/src/tokens/nerd-font/*)
		browser=true
		go=true
		headless=true
		deb=true
		macos=true
		;;
	internal/desktop/frontend/src/share/*|internal/desktop/frontend/vite.share.config.js)
		enable_all
		;;
	internal/desktop/frontend/*)
		browser=true
		go=true
		;;
	build/test-race.sh)
		go=true
		;;
	build/linux/*headless*)
		headless=true
		;;
	build/linux/verify-service.sh)
		service=true
		go=true
		;;
	build/linux/startagent/*)
		service=true
		go=true
		deb=true
		;;
	build/linux/package.sh|build/linux/verify.sh|build/linux/qrouton.desktop)
		deb=true
		;;
	build/linux/upgrade-sandbox.sh|build/gpui-boundary.sh)
		go=true
		gpui=true
		;;
	build/macos/*)
		macos=true
		go=true
		;;
	Casks/qrouton.rb)
		macos=true
		;;
	eval/*)
		go=true
		macos=true
		;;
	internal/desktop/bridge/*)
		enable_all
		;;
	internal/api/*.go|internal/config/*.go|internal/desktop/*.go|internal/core/*.go|internal/status/*.go|internal/kinds/*.go|internal/theme/*.go|internal/workbench/*.go|internal/session/*.go|internal/github/*.go|internal/assembly/*.go|internal/placement/*.go|internal/vault/*.go)
		case "$path" in
		*/*/*/*)
			enable_go_family
			;;
		*)
			enable_all
			;;
		esac
		;;
	*.go|cmd/*|internal/*)
		case "$path" in
		*/*.go)
			case "$path" in
			cmd/*|internal/*) enable_go_family ;;
			*) enable_all ;;
			esac
			;;
		*)
			enable_go_family
			;;
		esac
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
