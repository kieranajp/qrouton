#!/bin/sh
set -eu
umask 022

. "$(dirname -- "$0")/../common.sh"
read_version

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-windows.XXXXXX")
resource="$root/rsrc_windows_amd64.syso"
trap 'rm -rf "$work" "$resource"' EXIT HUP INT TERM
name="qrouton-$version-windows-amd64"
staged="$work/$name"
mkdir -p "$staged"

cd "$root"
# The Go linker picks the icon, version and manifest up from beside main.go.
go run github.com/tc-hib/go-winres@v0.3.3 simply --arch amd64 --manifest gui \
	--icon build/windows/qrouton.png --product-name qrouton --original-filename qrouton.exe \
	--file-description 'Multi-repo agent workspaces' \
	--product-version "$version" --file-version "$version"
# A console program on purpose: its agent, shell and mcp commands run inside
# terminals, which a -H windowsgui binary cannot attach to.
(
	export CGO_ENABLED=0 GOOS=windows GOARCH=amd64
	build_qrouton production "$staged/qrouton.exe"
)
install_font_notices "$staged/licenses"

mkdir -p dist
rm -f "dist/$name.zip" dist/checksums-windows-amd64.txt
(
	cd "$work"
	if command -v zip >/dev/null 2>&1; then
		zip -qr "$name.zip" "$name"
	else
		7z a -tzip -bso0 "$name.zip" "$name"
	fi
	sha256sum "$name.zip" | sed 's/ \*/  /' > checksums-windows-amd64.txt
)
mv "$work/$name.zip" "$work/checksums-windows-amd64.txt" dist/
printf 'Built %s\n' "dist/$name.zip"
