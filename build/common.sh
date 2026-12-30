# Sourced by the packaging scripts, so $0 is still theirs.
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)

# read_version sets version, which package metadata needs to be numeric.
read_version() {
	version=${VERSION:?run through make, or set VERSION}
	version=${version#v}
	if ! printf '%s\n' "$version" | grep -Eqf "$root/internal/versionformat/grammar.txt"; then
		printf 'VERSION must be numeric, such as 1.2.3 (got %s)\n' "$version" >&2
		exit 1
	fi
}

# build_qrouton TAG OUTPUT builds for the platform the caller has exported.
build_qrouton() (
	cd "$root"
	go build -tags "$1" -trimpath -ldflags="-w -s -X main.version=${RELEASE-$version}" -o "$2" .
)

# build_label prints what a build calls itself: its release, or else its commit.
build_label() {
	label=${RELEASE-$version}
	[ -n "$label" ] || label=$(git -C "$root" rev-parse HEAD) || return
	printf '%s\n' "$label"
}

# require_shared_label refuses a build whose two programs would differ. Without a
# release, a changed tree makes the launcher add a digest of itself to its label.
require_shared_label() {
	[ -z "${RELEASE-$version}" ] || return 0
	changes=$(git -C "$root" status --porcelain) || return
	[ -z "$changes" ] || {
		printf 'qrouton and qrouton-gpui would carry different labels: commit your changes or set VERSION\n%s\n' "$changes" >&2
		return 1
	}
}

# build_gpui TARGET OUTPUT builds the Rust desktop with the label its launcher carries.
build_gpui() (
	QROUTON_BUILD=$(build_label)
	export QROUTON_BUILD
	cd "$root/desktop"
	cargo build --locked --release --target "$1"
	install -m 755 "${CARGO_TARGET_DIR:-target}/$1/release/qrouton-gpui" "$2"
)

# The OFL obliges the bundled font's licence to travel with it.
install_font_notices() {
	mkdir -p "$1"
	for notice in OFL.txt LICENSE-NerdFonts README.md; do
		install -m 644 "$root/internal/desktop/frontend/src/tokens/nerd-font/$notice" "$1/$notice"
	done
}

# install_gpui_notices DIR TARGET... writes what the crates and fonts in
# qrouton-gpui oblige a package to carry.
install_gpui_notices() (
	notices=$1
	shift
	for font in Inter SpaceGrotesk JetBrainsMono; do
		install -m 644 "$root/desktop/assets/fonts/$font-OFL.txt" "$notices/$font-OFL.txt"
	done
	for target in "$@"; do
		set -- "$@" --target "$target"
		shift
	done
	cd "$root/desktop"
	# cargo-about only warns when it cannot find a copyright notice named in about.toml.
	if ! warnings=$(cargo about generate --locked --fail "$@" --output-file "$notices/generated" about.hbs 2>&1) ||
		printf '%s\n' "$warnings" | grep -q 'failed to validate'; then
		printf 'Cannot collect the crate notices:\n%s\n' "$warnings" >&2
		return 1
	fi
	# A crate that ships no licence file gets a blank one, under a list of its authors.
	sed 's/<year> <copyright holders>/the authors listed above/' "$notices/generated" > "$notices/qrouton-gpui.txt"
	rm "$notices/generated"
	chmod 644 "$notices/qrouton-gpui.txt"
)

# fail reports against checking, which each verify script sets.
fail() {
	printf '%s verification failed: %s\n' "$checking" "$*" >&2
	exit 1
}

# until_true SECONDS WHAT COMMAND... waits for the command to succeed, and needs bash.
until_true() {
	local limit=$((SECONDS + $1)) what=$2
	shift 2
	until "$@" >/dev/null 2>&1; do
		[ "$SECONDS" -lt "$limit" ] || fail "timed out waiting for $what"
		sleep 0.1
	done
}

# require_docker_and WHY TOOL... fails unless Docker runs and every tool is here.
require_docker_and() {
	why=$1
	shift
	for tool in "$@" docker; do
		command -v "$tool" >/dev/null 2>&1 || fail "required tool is missing: $tool"
	done
	docker info >/dev/null 2>&1 || fail "Docker is unavailable; $why"
}
