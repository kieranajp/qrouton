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
if [ "${WITH_GPUI:-}" = 1 ]; then
	require_shared_label
fi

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

build_arch() {
	goarch=$1
	clang_arch=$2
	(
		export CGO_ENABLED=1 GOOS=darwin GOARCH="$goarch" \
			MACOSX_DEPLOYMENT_TARGET="$deployment_target" \
			CGO_CFLAGS="-mmacosx-version-min=$deployment_target -arch $clang_arch" \
			CGO_LDFLAGS="-mmacosx-version-min=$deployment_target -arch $clang_arch"
		build_qrouton production "$work/qrouton-$goarch"
	)
}

build_arch arm64 arm64
build_arch amd64 x86_64
lipo -create -output "$contents/MacOS/qrouton" "$work/qrouton-arm64" "$work/qrouton-amd64"

if [ "${WITH_GPUI:-}" = 1 ]; then
	build_gpui aarch64-apple-darwin "$work/gpui-arm64"
	build_gpui x86_64-apple-darwin "$work/gpui-x86_64"
	lipo -create -output "$contents/MacOS/qrouton-gpui" "$work/gpui-arm64" "$work/gpui-x86_64"
	sign --identifier com.kieranajp.qrouton-gpui "$contents/MacOS/qrouton-gpui"
fi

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

install_font_notices "$contents/Resources/licenses"
if [ "${WITH_GPUI:-}" = 1 ]; then
	install_gpui_notices "$contents/Resources/licenses" aarch64-apple-darwin x86_64-apple-darwin
fi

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
