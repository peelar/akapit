#!/bin/sh
# Embedded in Akapit. Stage on the same volume so installation only needs renames.
set -eu
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
mode=$1
bundle=$2
tag=$3
cache=$4
zip=akapit-macos-arm64.zip

download() {
    curl -q -fsSL --proto '=https' -m "$1" "$AKAPIT_RELEASES/download/$tag/$2" -o "$3"
}

version() {
    plutil -extract CFBundleShortVersionString raw -o - "$1/Contents/Info.plist"
}

verify() {
    [ -d "$1" ] && [ ! -L "$1" ] && [ -x "$1/Contents/MacOS/akapit" ] &&
        [ "$(plutil -extract CFBundleIdentifier raw -o - "$1/Contents/Info.plist")" = md.akapit.Akapit ] &&
        [ "$(version "$1")" = "${tag#v}" ] &&
        codesign --verify --deep --strict "$1"
}

if [ "$mode" = stage ]; then
    work=$(mktemp -d "$(dirname "$bundle")/.akapit-update.XXXXXXXX")
    trap 'rm -rf "$work"' EXIT
    mkdir -p "$cache"
    download 20 "$zip.sha256" "$work/checksum"
    expected=$(awk 'NR == 1 {print $1}' "$work/checksum")
    printf '%s\n' "$expected" | grep -Eq '^[0-9a-f]{64}$'
    matches() {
        [ -f "$1" ] && [ "$(shasum -a 256 < "$1" | cut -d' ' -f1)" = "$expected" ]
    }
    if ! matches "$cache/$zip"; then
        download 300 "$zip" "$work/$zip"
        matches "$work/$zip" || { echo "Checksum mismatch for $tag" >&2; exit 1; }
        mv -f "$work/$zip" "$cache/$zip"
    fi
    ditto -x -k "$cache/$zip" "$work"
    verify "$work/Akapit.app" || { echo "Invalid Akapit bundle for $tag" >&2; exit 1; }
    # The app can quit while curl or ditto is still running.
    kill -0 "$5" 2>/dev/null || exit 1
    trap - EXIT
    printf '%s\n' "$work"
    exit 0
fi

[ "$mode" = install ] || exit 2
work=$5
pid=$6
current=$7
shift 7
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
# A separate installation might have replaced this version while Akapit was running.
if [ "$(version "$bundle")" != "$current" ]; then
    rm -rf "$work"
    exit 1
fi
if verify "$work/Akapit.app" && mv "$bundle" "$work/previous.app"; then
    if mv "$work/Akapit.app" "$bundle"; then
        if open -n "$@" "$bundle"; then
            rm -rf "$work"
            rm -f "$cache/failed"
            exit 0
        fi
        mv "$bundle" "$work/Akapit.app"
    fi
    mv "$work/previous.app" "$bundle"
fi
# Reopen the previous release and explain why it is still running.
echo "$tag" > "$cache/failed" || true
open -n "$@" "$bundle"
rm -rf "$work"
exit 1
