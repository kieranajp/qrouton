#!/bin/sh
set -eu
export LC_ALL=C

fail() {
	printf 'Headless verification failed: %s\n' "$*" >&2
	exit 1
}

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
version=${VERSION:?run through make, or set VERSION}
version=${version#v}
for tool in go readelf sha256sum docker; do
	command -v "$tool" >/dev/null 2>&1 || fail "required tool is missing: $tool"
done
docker info >/dev/null 2>&1 || fail 'Docker is unavailable; the check runs the build in a bare container.'

cd "$root/dist"
[ "$(wc -l < checksums-linux-headless.txt)" -eq 2 ] || fail 'the checksum file must cover both archives'
sha256sum -c checksums-linux-headless.txt || fail 'checksum mismatch'

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-headless-verify.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
for arch in amd64 arm64; do
	archive="qrouton_${version}_linux_${arch}_headless.tar.gz"
	grep -Fq "  $archive" checksums-linux-headless.txt || fail "no checksum for $archive"
	mkdir "$work/$arch"
	tar -xzf "$archive" -C "$work/$arch"
	(cd "$work/$arch" && find . -type f | sort) > "$work/actual"
	printf '%s\n' ./licenses/LICENSE-NerdFonts ./licenses/OFL.txt ./licenses/README.md ./qrouton > "$work/expected"
	diff -u "$work/expected" "$work/actual" || fail "unexpected contents in $archive"
	binary="$work/$arch/qrouton"
	[ -x "$binary" ] || fail "$arch binary is not executable"

	(cd "$root" && CGO_ENABLED=0 GOOS=linux GOARCH="$arch" go list -deps -tags headless .) > "$work/deps"
	if grep wailsapp "$work/deps"; then fail "the $arch build links Wails"; fi
	go version -m "$binary" > "$work/build"
	for setting in CGO_ENABLED=0 GOARCH="$arch" -tags=headless -trimpath=true; do
		grep -Fq -- "$setting" "$work/build" || fail "$arch binary was not built with $setting"
	done
	readelf -lW "$binary" > "$work/segments"
	if grep -E 'INTERP|DYNAMIC' "$work/segments"; then fail "$arch binary is not static"; fi
done

docker run --rm --platform linux/amd64 --network none \
	--mount "type=bind,source=$work/amd64/qrouton,target=/usr/local/bin/qrouton,readonly" \
	-e SHELL=/bin/bash ubuntu:24.04 sh -ec '
		if qrouton 2>/tmp/plain; then echo "plain qrouton succeeded"; exit 1; fi
		grep -q "qrouton possess" /tmp/plain
		test ! -e /tmp/qrouton-sock
		qrouton possess
		descriptor=/tmp/qrouton-sock/$(id -u)/active-workbench.json
		test -s "$descriptor"
		first=$(cat "$descriptor")
		qrouton possess
		test "$(cat "$descriptor")" = "$first"
		qrouton possess stop
		test ! -e "$descriptor"
		qrouton possess stop | grep -q "no qrouton daemon"
	' || fail 'possess did not work in a bare container'
printf 'Verified the headless %s builds, including possess in a bare container.\n' "$version"
