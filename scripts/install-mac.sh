#!/bin/sh
# Builds Akapit and installs it on macOS: Akapit.app in ~/Applications and the `akapit` command
# in ~/.local/bin. Set AKAPIT_APP_DIR or AKAPIT_BIN_DIR to put them elsewhere.
set -eu
cd "$(dirname "$0")/.."

cargo build --release
binary="${CARGO_TARGET_DIR:-target}/release/akapit"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
app="${AKAPIT_APP_DIR:-$HOME/Applications}/Akapit.app"
bin="${AKAPIT_BIN_DIR:-$HOME/.local/bin}"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$bin"
cp "$binary" "$app/Contents/MacOS/akapit"

# The icon, in the sizes macOS asks for.
iconset="$(mktemp -d)/Akapit.iconset"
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

ln -sf "$app/Contents/MacOS/akapit" "$bin/akapit"
echo "Installed $app"
echo "Installed $bin/akapit"
case ":$PATH:" in
  *":$bin:"*) ;;
  *) echo "Add $bin to your PATH to use the akapit command." ;;
esac
