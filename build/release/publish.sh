#!/bin/sh
# publish.sh TAG offers a pre-release to Homebrew users, then to open windows.
set -eu

. "$(dirname -- "$0")/../common.sh"
checking=Release
tag=${1:?usage: publish.sh TAG}
repo=${GITHUB_REPOSITORY:?set GITHUB_REPOSITORY, such as owner/qrouton}
VERSION=$tag
read_version

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-publish.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM

# GitHub creates a missing environment by itself, and that one approves everything.
if ! gh api "repos/$repo/environments/release" > "$work/gate.json" ||
	! jq -e 'any(.protection_rules[]; .type == "required_reviewers" and (.reviewers | length > 0))' \
		"$work/gate.json" > /dev/null; then
	fail 'the "release" environment has no required reviewer. Add one under Settings, Environments'
fi

mac="qrouton-$version-macos-universal.zip"
packages="$mac
qrouton_${version}_amd64.deb
qrouton_${version}_linux_amd64_headless.tar.gz
qrouton_${version}_linux_arm64_headless.tar.gz"
lists='checksums-linux-amd64.txt
checksums-linux-headless.txt
checksums.txt'

mkdir "$work/files"
gh release download "$tag" -R "$repo" -D "$work/files"
expected=$(printf '%s\n%s\n' "$lists" "$packages" | LC_ALL=C sort)
found=$(cd "$work/files" && find . -mindepth 1 | sed 's|^\./||' | LC_ALL=C sort)
[ "$found" = "$expected" ] ||
	fail "$(printf '%s should hold:\n%s\nbut it holds:\n%s' "$tag" "$expected" "$found")"
(
	cd "$work/files"
	printf '%s\n' "$packages" | xargs sha256sum | LC_ALL=C sort > "$work/sums"
	cat checksums*.txt | LC_ALL=C sort > "$work/listed"
	cmp -s "$work/sums" "$work/listed" ||
		fail "$(printf 'the checksum files do not match the packages. They list:\n%s\nbut the packages are:\n%s' \
			"$(cat "$work/listed")" "$(cat "$work/sums")")"
)

cask_api="repos/$repo/contents/Casks/qrouton.rb"
gh api "$cask_api?ref=main" > "$work/cask.json"
jq -er .content "$work/cask.json" | base64 -d > "$work/main.rb"
version_line="  version \"$version\""
checksum_line="  sha256 \"$(awk -v mac="$mac" '$2 == mac { print $1 }' "$work/sums")\""
url_line="  url \"https://github.com/$repo/releases/download/$tag/$mac\""
sed -e "s|^  version .*|$version_line|" -e "s|^  sha256 .*|$checksum_line|" \
	-e "s|^  url .*|$url_line|" "$work/main.rb" > "$work/qrouton.rb"
[ "$(grep -cxF -e "$version_line" -e "$checksum_line" -e "$url_line" "$work/qrouton.rb")" = 3 ] ||
	fail 'the cask on main needs one version, one sha256 and one url line'
make -s -C "$root" cask-minimum CASK="$work/qrouton.rb"

# Another release may have gone out while this one waited for approval. One that
# goes out from here on changes the cask, so the write below fails on its old sha.
gh api "repos/$repo/releases/latest" > "$work/latest.json"
cask_version=$(sed -n 's/^  version "\(.*\)"$/\1/p' "$work/main.rb")
latest_version=$(jq -er '.tag_name | ltrimstr("v")' "$work/latest.json")
newest=$(printf '%s\n' "$version" "$cask_version" "$latest_version" | sort -V | tail -n 1)
[ "$newest" = "$version" ] || fail "$newest is already out, so $version would take people back"

cask_is_current() { cmp -s "$work/main.rb" "$work/qrouton.rb"; }

gh api "repos/$repo/releases/tags/$tag" > "$work/release.json"
if ! jq -e '.prerelease == true' "$work/release.json" > /dev/null; then
	if cask_is_current && jq -e --arg tag "$tag" '.tag_name == $tag' "$work/latest.json" > /dev/null; then
		printf '%s is already published\n' "$tag"
		exit 0
	fi
	fail "$tag is not a pre-release"
fi

# The update notice sends Mac users to Homebrew, so the cask has to be ready first.
if ! cask_is_current; then
	gh api --method PUT "$cask_api" --silent \
		-f message="Update Homebrew cask to $version" \
		-f branch=main \
		-f sha="$(jq -er .sha "$work/cask.json")" \
		-f content="$(base64 -w 0 "$work/qrouton.rb")"
	printf 'Updated the Homebrew cask to %s\n' "$version"
fi
gh release edit "$tag" -R "$repo" --prerelease=false --latest
printf 'Published %s\n' "$tag"
