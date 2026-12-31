#!/bin/sh
# The Debian/Ubuntu package.
set -eu
cd "$(dirname "$0")/.."
BINARY=${1:-target/release/ppg-server}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
STAGE=$(mktemp -d)
chmod 755 "$STAGE"
install -Dm755 "$BINARY" "$STAGE/usr/bin/ppg-server"
install -Dm644 packaging/icon.png "$STAGE/usr/share/icons/hicolor/256x256/apps/ppg-server.png"
install -Dm644 LICENSE "$STAGE/usr/share/doc/ppg-server/copyright"
mkdir -p "$STAGE/usr/share/applications" "$STAGE/DEBIAN" dist
cat > "$STAGE/usr/share/applications/ppg-server.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=PPG Server
Comment=pyarchinit-photogrammetry in the browser
Exec=ppg-server
Icon=ppg-server
Terminal=true
Categories=Science;Graphics;
DESKTOP
cat > "$STAGE/DEBIAN/control" <<CONTROL
Package: ppg-server
Version: $VERSION
Architecture: amd64
Maintainer: PyArchInit <noreply@pyarchinit.invalid>
Depends: libc6, libsqlite3-mod-spatialite, libegl1, libgl1, libgomp1, curl, tar
Section: science
Priority: optional
Description: PPG web, pyarchinit-photogrammetry in the browser
 Excavation photogrammetry on your own server, behind a login, set up through a guided page.
CONTROL
dpkg-deb --root-owner-group --build "$STAGE" "dist/ppg-server_${VERSION}_amd64.deb"
rm -rf "$STAGE"
