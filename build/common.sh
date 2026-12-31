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

# build_qrouton OUTPUT builds for the platform the caller has exported.
build_qrouton() (
	cd "$root"
	CGO_ENABLED=0 go build -trimpath -ldflags="-w -s -X main.version=${RELEASE-$version}" -o "$1" .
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
		printf 'qrouton and qrouton-window would carry different labels: commit your changes or set VERSION\n%s\n' "$changes" >&2
		return 1
	}
}

# build_window TARGET OUTPUT builds the Rust desktop with the label its launcher carries.
build_window() (
	QROUTON_BUILD=$(build_label)
	export QROUTON_BUILD
	cd "$root/desktop"
	cargo build --locked --release --target "$1"
	install -m 755 "${CARGO_TARGET_DIR:-target}/$1/release/qrouton-window" "$2"
)

# install_window_notices DIR TARGET... writes what the crates and fonts in
# qrouton-window oblige a package to carry.
install_window_notices() (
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
	# Reading every crate's licence takes minutes of CPU, so an answer is kept for
	# as long as the crates, the settings and the tool stay the same.
	key=$({ printf '%s\n' "$@"; cargo about --version; cat Cargo.lock Cargo.toml ../rpc-rs/Cargo.toml about.toml about.hbs; } | git hash-object --stdin)
	kept="${CARGO_TARGET_DIR:-target}/notices/$key"
	if [ -s "$kept" ]; then
		install -m 644 "$kept" "$notices/rust-crates.txt"
		return
	fi
	# cargo-about only warns when it cannot find a copyright notice named in about.toml.
	if ! warnings=$(cargo about generate --locked --fail "$@" --output-file "$notices/generated" about.hbs 2>&1) ||
		printf '%s\n' "$warnings" | grep -q 'failed to validate'; then
		printf 'Cannot collect the crate notices:\n%s\n' "$warnings" >&2
		return 1
	fi
	# A crate that ships no licence file gets a blank one, under a list of its authors.
	sed 's/<year> <copyright holders>/the authors listed above/' "$notices/generated" > "$notices/rust-crates.txt"
	rm "$notices/generated"
	chmod 644 "$notices/rust-crates.txt"
	mkdir -p "${kept%/*}"
	cp "$notices/rust-crates.txt" "$kept.new"
	mv "$kept.new" "$kept"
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
