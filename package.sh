#!/bin/sh
# Builds Akapit.app and installs it on this Mac, with the `akapit` command in ~/.local/bin:
#
#   ./package.sh
#
# Or, for a release (.github/workflows/release.yml), builds it as version <tag> into <out>:
#
#   ./package.sh --zip vX.Y.Z <out>    akapit-macos-arm64.zip, its checksum and install-mac.sh
#
# The installing itself is scripts/install-mac.sh, the same for a build and a download.
set -eu
cd "$(dirname "$0")"

# Only published bundles should replace themselves with a GitHub release.
unset AKAPIT_VERSION
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
out=""
if [ "${1:-}" = "--zip" ]; then
  if [ $# -ne 3 ] || ! printf '%s' "$2" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+$'; then
    echo "Usage: ./package.sh --zip vX.Y.Z <out>" >&2
    exit 2
  fi
  version="${2#v}"
  export AKAPIT_VERSION="$version"
  mkdir -p "$3"
  out="$(cd "$3" && pwd)"
elif [ $# -gt 0 ]; then
  echo "Usage: ./package.sh [--zip vX.Y.Z <out>]" >&2
  exit 2
fi

cargo build --release --locked
target="${CARGO_TARGET_DIR:-target}/release"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
app="$work/Akapit.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target/akapit" "$app/Contents/MacOS/akapit"
cp assets/fonts/Archivo/OFL.txt "$app/Contents/Resources/Archivo-OFL.txt"
cp assets/fonts/SourceSerif4/OFL.txt "$app/Contents/Resources/SourceSerif4-OFL.txt"

# The icon, in the sizes macOS asks for.
iconset="$work/Akapit.iconset"
mkdir "$iconset"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" assets/icon.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
  sips -z "$((size * 2))" "$((size * 2))" assets/icon.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Akapit.icns"

# AKAPIT_GUI makes the binary run the app instead of acting as the command line.
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Akapit</string>
  <key>CFBundleDisplayName</key><string>Akapit</string>
  <key>CFBundleIdentifier</key><string>md.akapit.Akapit</string>
  <key>CFBundleExecutable</key><string>akapit</string>
  <key>CFBundleIconFile</key><string>Akapit</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSEnvironment</key>
  <dict><key>AKAPIT_GUI</key><string>1</string></dict>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Markdown</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array><string>net.daringfireball.markdown</string><string>public.plain-text</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST

codesign --force --sign - "$app"
codesign --verify --strict "$app"

if [ -z "$out" ]; then
  sh scripts/install-mac.sh --app "$app"
  exit 0
fi

zip="akapit-macos-arm64.zip"
rm -f "$out/$zip"
# ditto, not zip, which breaks the bundle's signature.
ditto -c -k --sequesterRsrc --keepParent "$app" "$out/$zip"
(cd "$out" && shasum -a 256 "$zip" > "$zip.sha256")
cp scripts/install-mac.sh "$out/install-mac.sh"
echo "$out/$zip"
