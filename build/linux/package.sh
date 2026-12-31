#!/bin/sh
set -eu
umask 022

. "$(dirname -- "$0")/../common.sh"
read_version
if [ "$(uname -s)" != Linux ] || [ "$(uname -m)" != x86_64 ]; then
	printf 'Debian packaging requires Ubuntu 24.04 amd64.\n' >&2
	exit 1
fi
. /etc/os-release
if [ "$ID" != ubuntu ] || [ "$VERSION_ID" != 24.04 ]; then
	printf 'Debian packaging requires Ubuntu 24.04 amd64.\n' >&2
	exit 1
fi
require_shared_label

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-deb.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
staged="$work/debian/qrouton"
mkdir -p "$staged/usr/bin" "$staged/usr/lib/qrouton" "$staged/usr/share/applications" \
	"$staged/usr/share/icons/hicolor/scalable/apps"
# The launcher and the notices take about as long as the window, so they share its wait.
build_window x86_64-unknown-linux-gnu "$staged/usr/lib/qrouton/qrouton-window" &
window=$!
(
	export GOOS=linux GOARCH=amd64
	build_qrouton "$staged/usr/bin/qrouton"
)
chmod 755 "$staged/usr/bin/qrouton"
install -m 644 "$root/build/linux/qrouton.desktop" "$staged/usr/share/applications/qrouton.desktop"
install -m 644 "$root/docs/brand/app-icon.svg" "$staged/usr/share/icons/hicolor/scalable/apps/qrouton.svg"
notices="$staged/usr/share/doc/qrouton/licenses"
mkdir -p "$notices"
install_window_notices "$notices" x86_64-unknown-linux-gnu
wait "$window"

mkdir -p "$work/debian"
maintainer='Kieran Patel <me@kieranajp.co.uk>'
printf 'Source: qrouton\nSection: devel\nPriority: optional\nMaintainer: %s\n\nPackage: qrouton\nArchitecture: amd64\nDescription: Multi-repo agent workspaces\n' "$maintainer" > "$work/debian/control"
depends=$(
	cd "$work"
	# The launcher is static, so only the window has libraries to name.
	dpkg-shlibdeps -O "-e$staged/usr/lib/qrouton/qrouton-window"
)
depends=${depends#shlibs:Depends=}
if [ -z "$depends" ]; then
	printf 'No shared-library dependencies found.\n' >&2
	exit 1
fi
# The window loads these by name, so dpkg-shlibdeps cannot see them.
loaded=', libwayland-client0, libwayland-egl1, libvulkan1, libegl1'
recommends='mesa-vulkan-drivers, xdg-utils, xdg-desktop-portal, gnome-session-canberra, fonts-noto-color-emoji'
installed_size=$(du -sk "$staged/usr" | cut -f1)
mkdir -p "$staged/DEBIAN"
printf 'Package: qrouton\nVersion: %s\nArchitecture: amd64\nSection: devel\nPriority: optional\nMaintainer: %s\nHomepage: https://github.com/kieranajp/qrouton\nInstalled-Size: %s\nDepends: %s, git, ca-certificates%s\nRecommends: openssh-client, %s\nDescription: Multi-repo agent workspaces\n A desktop workbench for coding agents and shared repository worktrees.\n' \
	"$version" "$maintainer" "$installed_size" "$depends" "$loaded" "$recommends" > "$staged/DEBIAN/control"
chmod 755 "$staged/DEBIAN"
chmod 644 "$staged/DEBIAN/control"
archive="qrouton_${version}_amd64.deb"
dpkg-deb ${DEB_COMPRESSION:+"-z$DEB_COMPRESSION"} --root-owner-group --build "$staged" "$work/$archive"
(
	cd "$work"
	sha256sum "$archive" > checksums-linux-amd64.txt
)
mkdir -p "$root/dist"
mv "$work/$archive" "$root/dist/$archive"
mv "$work/checksums-linux-amd64.txt" "$root/dist/checksums-linux-amd64.txt"
printf 'Built %s\n' "$root/dist/$archive"
