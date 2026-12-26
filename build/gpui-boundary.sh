#!/bin/sh
set -eu

work=$(mktemp -d "${TMPDIR:-/tmp}/qrouton-boundary.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM
mkdir "$work/client" "$work/server"

# Use a private tool path because Go, Cargo and Node can all live in /usr/bin.
tools() {
    mkdir "$1"
    dest=$1
    shift
    for tool do
        if path=$(command -v "$tool"); then ln -s "$path" "$dest/$tool"; fi
    done
    PATH=$dest
    export PATH
}

tar --exclude=target -cf "$work/client.tar" desktop rpc-rs proto
tar -xf "$work/client.tar" -C "$work/client"
(
    cd "$work/client/desktop"
    tools "$work/rust" cargo rustup rustc rustdoc cc c++ gcc g++ clang clang++ ar as ld ranlib \
        pkg-config protoc cmake make ninja xcrun xcodebuild sw_vers install_name_tool \
        sh bash env uname sed grep cut tr mkdir cp mv rm touch cat dirname basename readlink
    cargo build --locked
)

tar --exclude=internal/desktop -cf "$work/server.tar" Makefile go.mod go.sum ./*.go cmd internal prompts
tar -xf "$work/server.tar" -C "$work/server"
(
    cd "$work/server"
    tools "$work/go" make go find git sh
    make server-binary
    CGO_ENABLED=0 go list -tags headless -deps . > "$work/deps"
)
if grep -E 'wailsapp|/internal/desktop' "$work/deps"; then exit 1; fi
printf '%s\n' 'Independent GPUI and headless server builds passed.'
