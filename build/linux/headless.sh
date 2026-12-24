#!/bin/sh
set -eu
umask 022

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
version=${VERSION:?run through make, or set VERSION}
version=${version#v}

if ! printf '%s\n' "$version" | grep -Eqf "$root/internal/versionformat/grammar.txt"; then
	printf 'VERSION must be numeric, such as 1.2.3 (got %s)\n' "$version" >&2
	exit 1
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-headless.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
fonts="$root/internal/desktop/frontend/src/tokens/nerd-font"
mkdir -p "$root/dist"
archives=
for arch in amd64 arm64; do
	staged="$work/$arch"
	mkdir -p "$staged/licenses"
	(
		cd "$root"
		CGO_ENABLED=0 GOOS=linux GOARCH="$arch" \
			go build -tags headless -trimpath -ldflags="-w -s -X main.version=${RELEASE-$version}" -o "$staged/qrouton" .
	)
	for notice in OFL.txt LICENSE-NerdFonts README.md; do
		install -m 644 "$fonts/$notice" "$staged/licenses/$notice"
	done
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
