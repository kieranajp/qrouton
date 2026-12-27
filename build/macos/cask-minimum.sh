#!/bin/sh
set -eu

cask=${1:?usage: cask-minimum.sh CASK}
target=${MACOSX_DEPLOYMENT_TARGET:?run through make, or set MACOSX_DEPLOYMENT_TARGET}

case $target in
	26 | 26.0) release=tahoe ;;
	*)
		printf 'No Homebrew name known for macOS %s\n' "$target" >&2
		exit 1
		;;
esac

lines=$(grep -c '^  depends_on macos:' "$cask") || true
if [ "$lines" != 1 ]; then
	printf 'Expected one "depends_on macos:" line in %s\n' "$cask" >&2
	exit 1
fi

work=$(mktemp "${TMPDIR:-/tmp}/qrouton-cask.XXXXXX")
trap 'rm -f "$work"' EXIT HUP INT TERM
sed "s/^  depends_on macos:.*/  depends_on macos: :$release/" "$cask" > "$work"
cat "$work" > "$cask"
