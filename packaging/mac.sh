#!/bin/sh
# The Mac installer: "PPG Server.app" in a disk image. PPG_CODESIGN_IDENTITY signs it ("-", the default: for tries
# only); with PPG_NOTARY_PROFILE too, Apple notarizes it and the ticket is stapled.
set -eu
cd "$(dirname "$0")/.."
BINARY=${1:-target/release/ppg-server}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
IDENTITY=${PPG_CODESIGN_IDENTITY:--}
OUT=dist
STAGE=$(mktemp -d)
APP="$STAGE/PPG Server.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$OUT"
cp "$BINARY" "$APP/Contents/MacOS/ppg-server"
cp packaging/icon.icns "$APP/Contents/Resources/icon.icns"
cp LICENSE "$APP/Contents/Resources/LICENSE"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>PPG Server</string>
<key>CFBundleIdentifier</key><string>org.pyarchinit.ppg-server</string>
<key>CFBundleExecutable</key><string>ppg-server</string>
<key>CFBundleIconFile</key><string>icon.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>CFBundleVersion</key><string>$VERSION</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
</dict></plist>
PLIST
if [ "$IDENTITY" = "-" ]; then
  codesign --force --sign - "$APP"
else
  codesign --force --timestamp --options runtime --sign "$IDENTITY" "$APP"
fi
ln -s /Applications "$STAGE/Applications"
DMG="$OUT/PPG-Server-$VERSION-macos-arm64.dmg"
rm -f "$DMG"
hdiutil create -quiet -volname "PPG Server" -srcfolder "$STAGE" -format UDZO "$DMG"
rm -rf "$STAGE"
if [ "$IDENTITY" != "-" ]; then
  codesign --force --timestamp --sign "$IDENTITY" "$DMG"
  if [ -n "${PPG_NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "$DMG" --keychain-profile "$PPG_NOTARY_PROFILE" --wait
    xcrun stapler staple "$DMG"
  fi
fi
echo "$DMG"
