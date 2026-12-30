#!/bin/sh
# Runs publish.sh against a stand-in gh that records each write.
set -eu

. "$(dirname -- "$0")/../common.sh"
checking=publish.sh
work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-publish-test.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM

# This folder is the whole PATH, so the real gh and its login are out of reach.
bin="$work/bin"
mkdir "$bin" "$work/tmp"
for tool in sh awk base64 cat cmp cp dirname find grep jq make mktemp rm mkdir sed sha256sum sort tail xargs; do
	ln -s "$(command -v "$tool")" "$bin/$tool"
done
cat > "$bin/gh" <<'GH'
#!/bin/sh
set -eu
case "$*" in
	'api repos/o/qrouton/environments/release') cat "$STATE/gate.json" ;;
	'api repos/o/qrouton/releases/tags/v1.2.3') cat "$STATE/release.json" ;;
	'api repos/o/qrouton/releases/latest') cat "$STATE/latest.json" ;;
	'api repos/o/qrouton/contents/Casks/qrouton.rb?ref=main')
		jq -n --arg content "$(base64 "$STATE/cask.rb")" '{sha: "abc", content: $content}'
		;;
	'release download v1.2.3 -R o/qrouton -D '*) cp "$STATE"/files/* "$7" ;;
	'api --method PUT repos/o/qrouton/contents/Casks/qrouton.rb --silent '*' -f branch=main -f sha=abc -f content='*)
		echo cask >> "$STATE/writes"
		[ ! -e "$STATE/refuse-cask" ] || { echo "GitHub refused" >&2; exit 1; }
		for last; do :; done
		printf '%s' "${last#content=}" | base64 -d > "$STATE/cask.rb"
		;;
	'release edit v1.2.3 -R o/qrouton --prerelease=false --latest')
		echo latest >> "$STATE/writes"
		[ ! -e "$STATE/refuse-latest" ] || { echo "GitHub refused" >&2; exit 1; }
		echo '{"prerelease": false}' > "$STATE/release.json"
		echo '{"tag_name": "v1.2.3"}' > "$STATE/latest.json"
		;;
	*)
		echo "unexpected: gh $*" >&2
		exit 1
		;;
esac
GH
chmod +x "$bin/gh"

isolated() { env -i PATH="$bin" TMPDIR="$work/tmp" STATE="$state" GITHUB_REPOSITORY=o/qrouton "$@"; }

# start NAME sets up a pre-release that is ready to publish.
start() {
	name=$1
	state="$work/$name"
	mkdir -p "$state/files"
	: > "$state/writes"
	echo '{"protection_rules": [{"type": "required_reviewers", "reviewers": [{}]}]}' > "$state/gate.json"
	echo '{"prerelease": true}' > "$state/release.json"
	echo '{"tag_name": "v1.2.2"}' > "$state/latest.json"
	sed 's/^  depends_on macos:.*/  depends_on macos: :monterey/' "$root/Casks/qrouton.rb" > "$state/cask.rb"
	(
		cd "$state/files"
		for file in qrouton-1.2.3-macos-universal.zip qrouton_1.2.3_amd64.deb \
			qrouton_1.2.3_linux_amd64_headless.tar.gz qrouton_1.2.3_linux_arm64_headless.tar.gz; do
			echo "$file" > "$file"
		done
		sha256sum ./*.zip | sed 's|\./||' > checksums.txt
		sha256sum ./*.deb | sed 's|\./||' > checksums-linux-amd64.txt
		sha256sum ./*.tar.gz | sed 's|\./||' > checksums-linux-headless.txt
	)
}

run() { isolated "$root/build/release/publish.sh" v1.2.3 > "$state/output" 2>&1; }

wrote() {
	[ "$(paste -sd ' ' "$state/writes")" = "$1" ] ||
		fail "$name: expected the writes '$1', got '$(paste -sd ' ' "$state/writes")': $(cat "$state/output")"
}

publishes() {
	run || fail "$name: $(cat "$state/output")"
	wrote "$1"
}

# refuses REASON WRITES needs the reason too, so that no other fault can pass for it.
refuses() {
	! run || fail "$name: published"
	grep -qF -- "$1" "$state/output" || fail "$name: expected '$1': $(cat "$state/output")"
	wrote "$2"
}

start isolation
[ "$(isolated sh -c 'command -v gh')" = "$bin/gh" ] || fail 'the real gh is within reach'

start cask-before-latest
publishes 'cask latest'
sum=$(sha256sum "$state/files/qrouton-1.2.3-macos-universal.zip" | cut -d ' ' -f 1)
for line in '  version "1.2.3"' "  sha256 \"$sum\"" '  depends_on macos: :tahoe' \
	'  url "https://github.com/o/qrouton/releases/download/v1.2.3/qrouton-1.2.3-macos-universal.zip"'; do
	grep -qxF -- "$line" "$state/cask.rb" || fail "$name: the cask lacks '$line'"
done
: > "$state/writes"
name=rerun-when-finished
publishes ''

start failed-cask-is-not-announced
touch "$state/refuse-cask"
refuses 'GitHub refused' 'cask'

start rerun-after-failed-last-step
touch "$state/refuse-latest"
refuses 'GitHub refused' 'cask latest'
rm "$state/refuse-latest"
: > "$state/writes"
publishes 'latest'

start missing-file
rm "$state/files/qrouton_1.2.3_amd64.deb"
refuses 'v1.2.3 should hold' ''

start wrong-version
mv "$state/files/qrouton_1.2.3_amd64.deb" "$state/files/qrouton_1.2.2_amd64.deb"
refuses 'v1.2.3 should hold' ''

start wrong-checksum
echo changed > "$state/files/qrouton_1.2.3_linux_arm64_headless.tar.gz"
refuses 'do not match the packages' ''

start file-without-checksum
sed -i /arm64/d "$state/files/checksums-linux-headless.txt"
refuses 'do not match the packages' ''

start commented-checksum
sed -i 's/^/#/' "$state/files/checksums.txt"
echo changed > "$state/files/qrouton-1.2.3-macos-universal.zip"
refuses 'do not match the packages' ''

start approved-after-a-newer-release
echo '{"tag_name": "v1.2.10"}' > "$state/latest.json"
refuses '1.2.10 is already out' ''

start approved-after-a-newer-cask
sed -i 's/^  version .*/  version "1.2.10"/' "$state/cask.rb"
refuses '1.2.10 is already out' ''

start missing-environment
rm "$state/gate.json"
refuses 'no required reviewer' ''

start environment-without-approval
echo '{"protection_rules": [{"type": "wait_timer", "wait_timer": 5}]}' > "$state/gate.json"
refuses 'no required reviewer' ''

start normal-release
echo '{"prerelease": false}' > "$state/release.json"
echo '{"tag_name": "v1.2.3"}' > "$state/latest.json"
refuses 'is not a pre-release' ''

start unexpected-cask
sed -i '/^  sha256/d' "$state/cask.rb"
refuses 'needs one version' ''

printf 'publish.sh passed\n'
