#!/bin/sh
# Builds and signs the local native app bundle. Installation is separate.
#
# By default it is Wings-native.app (dev.wings.native), which runs beside the desktop app on a data folder of its own.
# WINGS_SWITCH=1 builds the replacement instead: Wings.app with the desktop's bundle id and name, running on the
# desktop's data folder (src/data_dir.rs). Signed with the same certificate, it keeps the desktop's privacy and
# keychain approvals, and the desktop's updater installs it in the desktop's place (docs/switch-to-native.md).
set -e
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
if [ "${WINGS_SWITCH-}" = 1 ]; then
  cargo build --release --bins --features switch
  NAME=Wings
  IDENTIFIER=dev.wings.app
  APP=target/release/Wings.app
  # The terminal server's helper app (src/terminal_server.rs, `HELPER`), named apart from the side-by-side app's.
  HELPER_NAME="Wings Terminals"
  HELPER_IDENTIFIER=dev.wings.terminals
else
  cargo build --release --bins
  NAME=Wings-native
  IDENTIFIER=dev.wings.native
  APP=target/release/Wings-native.app
  HELPER_NAME="Wings-native Terminals"
  HELPER_IDENTIFIER=dev.wings.native.terminals
fi
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
# The plugin worker and the semantic search helper are found next to the app's own binary, and Claude Code's settings
# point at the `wings` command beside it.
cp target/release/wings-native target/release/wings-plugin-worker target/release/wings target/release/wings-terminal-server target/release/wings-embed "$APP/Contents/MacOS/"
cp assets/icon.icns "$APP/Contents/Resources/icon.icns"
cp assets/fonts/OFL.txt "$APP/Contents/Resources/Geist-OFL.txt"
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>CFBundleIdentifier</key><string>$IDENTIFIER</string>
  <key>CFBundleExecutable</key><string>wings-native</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSBluetoothAlwaysUsageDescription</key><string>Signing in with a passkey on your phone or tablet reaches it over Bluetooth.</string>
  <key>NSLocalNetworkUsageDescription</key><string>Finding your other computers in Settings, Environments, and running commands on them.</string>
  <key>NSBonjourServices</key><array><string>_wings-pair._tcp</string></array>
</dict>
</plist>
EOF
# macOS files the keychain items an app saves under its Apple team, and lets every build signed for that team read
# them. A self-signed certificate has no team, so its items are filed under the build's own hash and each new build
# asks for keychain access again. So a valid Apple Development certificate wins, picked by hash because Xcode can
# leave several with the same name.
IDENTITY=-
APPLE=$(security find-identity -v -p codesigning | awk '/"Apple Development: / { print $2; exit }')
if [ -n "$APPLE" ]; then
  IDENTITY=$APPLE
elif security find-identity -p codesigning | grep -q '"Wings Local Signing"'; then
  IDENTITY="Wings Local Signing"
fi
# The terminal server runs from a helper app of its own, which macOS names by its bundle id, so System Settings, Files &
# Folders lists it with a switch for each app whose data its terminals ask for; it does neither for a bare program.
# The copy in Contents/MacOS stays only for the updaters of apps before it, which require it.
HELPER="$APP/Contents/Library/$HELPER_NAME.app"
mkdir -p "$HELPER/Contents/MacOS"
cp target/release/wings-terminal-server "$HELPER/Contents/MacOS/"
cat > "$HELPER/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$HELPER_NAME</string>
  <key>CFBundleDisplayName</key><string>$HELPER_NAME</string>
  <key>CFBundleIdentifier</key><string>$HELPER_IDENTIFIER</string>
  <key>CFBundleExecutable</key><string>wings-terminal-server</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSUIElement</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>Programs in your terminals, like ssh or a dev server, use your network.</string>
</dict>
</plist>
EOF
codesign --force --sign "$IDENTITY" "$HELPER"
codesign --force --deep --sign "$IDENTITY" "$APP"
