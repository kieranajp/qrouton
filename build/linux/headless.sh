#!/bin/sh
set -eu
umask 022

. "$(dirname -- "$0")/../common.sh"
read_version

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-headless.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
mkdir -p "$root/dist"
archives=
for arch in amd64 arm64; do
	staged="$work/$arch"
	mkdir "$staged"
	(
		export CGO_ENABLED=0 GOOS=linux GOARCH="$arch"
		build_qrouton headless "$staged/qrouton"
	)
	install_font_notices "$staged/licenses"
	archive="qrouton_${version}_linux_${arch}_headless.tar.gz"
	tar --owner=0 --group=0 --numeric-owner -C "$staged" -czf "$work/$archive" qrouton licenses
	archives="$archives $archive"
done
(
	cd "$work"
	sha256sum $archives > checksums-linux-headless.txt
)
for name in $archives checksums-linux-headless.txt; do
	mv "$work/$name" "$root/dist/$name"
	printf 'Built %s\n' "$root/dist/$name"
done
