#!/bin/sh
set -eu

. "$(dirname -- "$0")/../common.sh"
read_version
dist="$root/dist"
app="$dist/qrouton.app"
build_number=${BUILD_NUMBER:-1}
deployment_target=${MACOSX_DEPLOYMENT_TARGET:?run through make, or set MACOSX_DEPLOYMENT_TARGET}
sign_identity=${SIGN_IDENTITY:--}

if ! printf '%s\n' "$build_number" | grep -Eq '^[0-9]+$'; then
	printf 'BUILD_NUMBER must be numeric (got %s)\n' "$build_number" >&2
	exit 1
fi
require_shared_label

sign() {
	if [ "$sign_identity" = "-" ]; then
		codesign --force --sign - "$@"
	else
		codesign --force --options runtime --timestamp --sign "$sign_identity" "$@"
	fi
}

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-package.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
staged="$work/qrouton.app"
contents="$staged/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"

for arch in arm64 amd64; do
	(
		export GOOS=darwin GOARCH="$arch"
		build_qrouton "$work/qrouton-$arch"
	)
done
lipo -create -output "$contents/MacOS/qrouton" "$work/qrouton-arm64" "$work/qrouton-amd64"

build_window aarch64-apple-darwin "$work/window-arm64"
build_window x86_64-apple-darwin "$work/window-x86_64"
lipo -create -output "$contents/MacOS/qrouton-window" "$work/window-arm64" "$work/window-x86_64"
sign --identifier com.kieranajp.qrouton-window "$contents/MacOS/qrouton-window"

iconset="$work/qrouton.iconset"
mkdir -p "$iconset"
sips -s format png "$root/docs/brand/app-icon.svg" --out "$work/large.png" >/dev/null
sips -s format png "$root/docs/brand/app-icon-small.svg" --out "$work/small.png" >/dev/null
draw_icon() {
	drawing=large
	[ "$1" -gt 32 ] || drawing=small
	sips -z "$1" "$1" "$work/$drawing.png" --out "$iconset/icon_$2.png" >/dev/null
}
for size in 16 32 128 256 512; do
	draw_icon "$size" "${size}x${size}"
	draw_icon "$((size * 2))" "${size}x${size}@2x"
done
iconutil -c icns "$iconset" -o "$contents/Resources/qrouton.icns"

mkdir -p "$contents/Resources/licenses"
install_window_notices "$contents/Resources/licenses" aarch64-apple-darwin x86_64-apple-darwin

cp "$root/build/macos/Info.plist" "$contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $build_number" "$contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :LSMinimumSystemVersion $deployment_target" "$contents/Info.plist"

sign "$staged"
codesign --verify --deep --strict --verbose=2 "$staged"

mkdir -p "$dist"
rm -rf "$root/dist/qrouton.app"
mv "$staged" "$app"
printf 'Built %s (%s, universal arm64 + x86_64)\n' "$app" "$version"
