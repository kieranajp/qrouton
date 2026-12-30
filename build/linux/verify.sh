#!/bin/sh
set -eu
export LC_ALL=C

checking=Package
. "$(dirname -- "$0")/../common.sh"

[ "$#" -eq 1 ] || fail 'usage: verify.sh path/to/qrouton_<version>_amd64.deb'
[ -f "$1" ] || fail "package not found: $1"
directory=$(CDPATH= cd -- "$(dirname -- "$1")" && pwd)
archive=$(basename -- "$1")
package="$directory/$archive"
require_docker_and 'installation checks require a running Docker daemon.' dpkg-deb desktop-file-validate readelf sha256sum

[ "$(dpkg-deb --field "$package" Package)" = qrouton ] || fail 'unexpected package name'
[ "$(dpkg-deb --field "$package" Architecture)" = amd64 ] || fail 'expected amd64 architecture'
version=$(dpkg-deb --field "$package" Version)
printf '%s\n' "$version" | grep -Eq '^[0-9]+([.][0-9]+){0,2}$' || fail 'invalid package version'
[ "$archive" = "qrouton_${version}_amd64.deb" ] || fail 'filename does not match package version'
[ "$(dpkg-deb --field "$package" Section)" = devel ] || fail 'unexpected package section'
[ "$(dpkg-deb --field "$package" Priority)" = optional ] || fail 'unexpected package priority'
[ "$(dpkg-deb --field "$package" Homepage)" = https://github.com/kieranajp/qrouton ] || fail 'unexpected homepage'
for field in Description Depends Recommends; do
	[ -n "$(dpkg-deb --field "$package" "$field")" ] || fail "empty metadata field: $field"
done
[ "$(dpkg-deb --field "$package" Maintainer)" = 'Kieran Patel <me@kieranajp.co.uk>' ] || fail 'unexpected maintainer'
installed_size=$(dpkg-deb --field "$package" Installed-Size)
printf '%s\n' "$installed_size" | grep -Eq '^[1-9][0-9]*$' || fail 'invalid installed size'
depends=$(dpkg-deb --field "$package" Depends)
printf '%s\n' "$depends" | grep -Eq '(^|, )git(,|$)' || fail 'git dependency is missing'
printf '%s\n' "$depends" | grep -Eq '(^|, )ca-certificates(,|$)' || fail 'ca-certificates dependency is missing'
programs=qrouton
notices='OFL.txt LICENSE-NerdFonts README.md'
libraries=
recommended='openssh-client gstreamer1.0-plugins-good gstreamer1.0-libav'
if [ "${WITH_GPUI:-}" = 1 ]; then
	programs="$programs qrouton-gpui"
	notices="$notices Inter-OFL.txt SpaceGrotesk-OFL.txt JetBrainsMono-OFL.txt qrouton-gpui.txt"
	libraries='libxkbcommon-x11-0 libwayland-client0 libwayland-egl1 libvulkan1 libegl1'
	recommended="$recommended mesa-vulkan-drivers xdg-utils xdg-desktop-portal gnome-session-canberra fonts-noto-color-emoji"
fi
for library in $libraries; do
	printf '%s\n' "$depends" | grep -Eq "(^|, )$library( |,|\$)" || fail "$library dependency is missing"
done
recommends=$(dpkg-deb --field "$package" Recommends)
for name in $recommended; do
	case ", $recommends," in
	*", $name,"*) ;;
	*) fail "$name recommendation is missing" ;;
	esac
done
checksum="$directory/checksums-linux-amd64.txt"
[ -f "$checksum" ] || fail 'Linux checksum file is missing'
expected=$(cd "$directory" && sha256sum "$archive")
[ "$(cat "$checksum")" = "$expected" ] || fail 'checksum must cover exactly the supplied package'
(cd "$directory" && sha256sum -c checksums-linux-amd64.txt)

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-deb-verify.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
dpkg-deb --fsys-tarfile "$package" > "$work/payload.tar"
tar -tf "$work/payload.tar" | sort > "$work/actual"
{
	printf '%s\n' ./ ./usr/ ./usr/bin/ \
		./usr/share/ ./usr/share/applications/ ./usr/share/applications/qrouton.desktop \
		./usr/share/icons/ ./usr/share/icons/hicolor/ ./usr/share/icons/hicolor/scalable/ \
		./usr/share/icons/hicolor/scalable/apps/ ./usr/share/icons/hicolor/scalable/apps/qrouton.svg \
		./usr/share/doc/ ./usr/share/doc/qrouton/ ./usr/share/doc/qrouton/licenses/
	printf './usr/bin/%s\n' $programs
	printf './usr/share/doc/qrouton/licenses/%s\n' $notices
} | sort > "$work/expected"
diff -u "$work/expected" "$work/actual" || fail 'unexpected package contents'
tar --numeric-owner -tvf "$work/payload.tar" > "$work/modes"
awk '$2 != "0/0" { exit 1 }
	$NF ~ /\/$/ { if ($1 != "drwxr-xr-x") exit 1; next }
	$NF ~ /^\.\/usr\/bin\// { if ($1 != "-rwxr-xr-x") exit 1; next }
	$1 != "-rw-r--r--" { exit 1 }' \
	"$work/modes" || fail 'payload must have root ownership and standard file modes'
dpkg-deb --ctrl-tarfile "$package" > "$work/control.tar"
tar -tf "$work/control.tar" | sort > "$work/actual"
printf '%s\n' ./ ./control > "$work/expected"
diff -u "$work/expected" "$work/actual" || fail 'unexpected package control files'
dpkg-deb --extract "$package" "$work/root"
for program in $programs; do
	readelf -h "$work/root/usr/bin/$program" > "$work/elf"
	grep -Eq 'Class: +ELF64' "$work/elf" || fail "$program is not ELF64"
	grep -Eq 'Machine: +Advanced Micro Devices X86-64' "$work/elf" || fail "$program is not amd64"
done
desktop="$work/root/usr/share/applications/qrouton.desktop"
desktop-file-validate "$desktop"
for entry in Exec=qrouton Icon=qrouton Terminal=false StartupWMClass=org.wails.qrouton; do
	grep -Fx "$entry" "$desktop" >/dev/null || fail "desktop entry is missing $entry"
done
for notice in $notices; do
	[ -s "$work/root/usr/share/doc/qrouton/licenses/$notice" ] || fail "notice is empty: $notice"
done

docker run --rm --platform linux/amd64 \
	--mount "type=bind,source=$package,target=/package.deb,readonly" \
	-e DEBIAN_FRONTEND=noninteractive -e SHELL=/bin/bash ubuntu:24.04 sh -ec '
		apt-get update -qq
		depends=$(dpkg-deb --field /package.deb Depends)
		apt-get satisfy -y --no-install-recommends -o Dpkg::Options::="--force-unsafe-io" "$depends"
		dpkg --force-unsafe-io -i /package.deb
		test "$(dpkg-query -W -f="\${Status}" qrouton)" = "install ok installed"
		/usr/bin/qrouton --help
		dpkg --force-unsafe-io -i /package.deb
		test "$(dpkg-query -W -f="\${Status}" qrouton)" = "install ok installed"
		/usr/bin/qrouton --help
		if [ -e /usr/bin/qrouton-gpui ]; then
			build=$(qrouton-gpui --build)
			build=${build#*\"build\":\"}
			qrouton possess
			qrouton possess status | tee /tmp/status
			grep -Fx "build: ${build%%\"*}, the same as this qrouton" /tmp/status || {
				echo "qrouton-gpui says it is ${build%%\"*}"
				exit 1
			}
			qrouton possess stop
		fi
		dpkg --force-unsafe-io --remove qrouton
		test ! -e /usr/bin/qrouton
		test ! -e /usr/bin/qrouton-gpui
	' || fail 'isolated dependency resolution or install/reinstall/remove check failed'
printf 'Verified %s, including isolated install, reinstall and removal.\n' "$archive"
