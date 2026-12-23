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

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-windows.XXXXXX")
resource="$root/rsrc_windows_amd64.syso"
trap 'rm -rf "$work" "$resource"' EXIT HUP INT TERM
name="qrouton-$version-windows-amd64"
staged="$work/$name"
mkdir -p "$staged/licenses"

cd "$root"
# The Go linker picks the icon, version and manifest up from beside main.go.
go run github.com/tc-hib/go-winres@v0.3.3 simply --arch amd64 --manifest gui \
	--icon build/windows/qrouton.png --product-name qrouton --original-filename qrouton.exe \
	--file-description 'Multi-repo agent workspaces' \
	--product-version "$version" --file-version "$version"
# A console program on purpose: its agent, shell and mcp commands run inside
# terminals, which a -H windowsgui binary cannot attach to.
CGO_ENABLED=0 GOOS=windows GOARCH=amd64 \
	go build -tags production -trimpath -ldflags="-w -s -X main.version=$version" -o "$staged/qrouton.exe" .

fonts=internal/desktop/frontend/src/tokens/nerd-font
cp "$fonts/OFL.txt" "$fonts/LICENSE-NerdFonts" "$fonts/README.md" "$staged/licenses/"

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
