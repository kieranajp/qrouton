#!/bin/sh
set -eu
export LC_ALL=C

checking=App
. "$(dirname -- "$0")/../common.sh"
[ "$#" -eq 1 ] || fail 'usage: verify.sh path/to/qrouton.app'
read_version
app=$1
contents="$app/Contents"
minimum=${MACOSX_DEPLOYMENT_TARGET:?run through make, or set MACOSX_DEPLOYMENT_TARGET}
label=$(build_label)
notices='Inter-OFL.txt SpaceGrotesk-OFL.txt JetBrainsMono-OFL.txt qrouton-gpui.txt'
set -- qrouton qrouton-window

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-app-verify.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM

(cd "$app" && find . ! -type d) | sort > "$work/actual"
{
	printf './Contents/%s\n' Info.plist _CodeSignature/CodeResources Resources/qrouton.icns
	# shellcheck disable=SC2086
	printf './Contents/Resources/licenses/%s\n' $notices
	printf './Contents/MacOS/%s\n' "$@"
} | sort > "$work/expected"
diff -u "$work/expected" "$work/actual" || fail 'unexpected app contents'
for notice in $notices; do
	[ -s "$contents/Resources/licenses/$notice" ] || fail "$notice is empty"
done

# expect WHAT ACTUAL EXPECTED
expect() {
	[ "$2" = "$3" ] || fail "$1 is '$2', expected '$3'"
}

plist() {
	/usr/libexec/PlistBuddy -c "Print :$1" "$contents/Info.plist"
}
expect 'Info.plist version' "$(plist CFBundleShortVersionString)" "$version"
expect 'Info.plist minimum macOS' "$(plist LSMinimumSystemVersion)" "$minimum"

for program in "$@"; do
	binary="$contents/MacOS/$program"
	[ -x "$binary" ] || fail "$program is not executable"
	expect "$program architectures" "$(lipo -archs "$binary" | tr ' ' '\n' | sort | xargs)" 'arm64 x86_64'
	for arch in arm64 x86_64; do
		minos=$(xcrun vtool -arch "$arch" -show-build "$binary" | awk '$1 == "minos" { print $2 }')
		# The window sets what the app asks for. Go stamps the launcher with a lower version.
		if [ "$program" = qrouton ]; then
			awk -v has="$minos" -v most="$minimum" 'BEGIN { exit !(has > 0 && has + 0 <= most + 0) }' ||
				fail "$program $arch needs macOS '$minos', above the app's $minimum"
		else
			expect "$program $arch minimum macOS" "$minos" "$minimum"
		fi
		lipo "$binary" -thin "$arch" -output "$work/$program-$arch"
		grep -aqF "$label" "$work/$program-$arch" || fail "$program $arch does not contain the build label $label"
	done
	codesign --verify --strict "$binary"
done
codesign --verify --deep --strict "$app"
printf 'Verified %s (%s)\n' "$app" "$label"
