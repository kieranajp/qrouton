#!/bin/sh
set -eu

. "$(dirname -- "$0")/../common.sh"
read_version
dist="$root/dist"
app="$dist/qrouton.app"
if [ ! -d "$app" ]; then
	printf 'Build %s first with make app\n' "$app" >&2
	exit 1
fi

archive="$dist/qrouton-$version-macos-universal.zip"
rm -f "$archive" "$dist/checksums.txt"
ditto -c -k --sequesterRsrc --keepParent "$app" "$archive"
(
	cd "$dist"
	shasum -a 256 "$(basename "$archive")" > checksums.txt
)
printf 'Archived %s\n' "$archive"
