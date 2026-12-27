#!/usr/bin/env bash
# Run from portable/ after flutter build linux --release.
set -euo pipefail
bundle=build/linux/x64/release/bundle
version="$(awk '/^version:/{print $2}' pubspec.yaml | cut -d+ -f1)"
pkg="$(mktemp -d)"
test -x "$bundle/veyshell"
mkdir -p "$pkg"/{DEBIAN,opt/veyshell,usr/bin,usr/share/applications,usr/share/icons/hicolor/256x256/apps}
cp -a "$bundle/." "$pkg/opt/veyshell/"
chmod 0755 "$pkg"
ln -s /opt/veyshell/veyshell "$pkg/usr/bin/veyshell"
install -m 0644 "$bundle/data/veyshell.png" "$pkg/usr/share/icons/hicolor/256x256/apps/veyshell.png"
cat > "$pkg/DEBIAN/control" <<EOF
Package: veyshell-preview
Version: $version~preview.${GITHUB_RUN_NUMBER:-1}
Architecture: amd64
Maintainer: VeyShell <1atex@users.noreply.github.com>
Depends: libc6 (>= 2.35), libgcc-s1, libstdc++6, libgtk-3-0, libsecret-1-0, libjsoncpp25, libglib2.0-0, xdg-desktop-portal
Recommends: gnome-keyring | org.freedesktop.secrets, xdg-desktop-portal-gtk
Homepage: https://github.com/1atex/VeyShell
Description: VeyShell desktop SSH and SFTP client preview
 Secure Shell sessions, remote file management and opt-in encrypted profile sync.
EOF
cat > "$pkg/usr/share/applications/tech.veyshell.client.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=VeyShell
Comment=SSH terminal and file transfer
Comment[ru]=SSH-терминал и передача файлов
Icon=veyshell
Exec=/opt/veyshell/veyshell
Terminal=false
Categories=Network;RemoteAccess;
EOF
mkdir -p "$pkg/usr/share/doc/veyshell-preview"
install -m 0644 ../LICENSE "$pkg/usr/share/doc/veyshell-preview/copyright"
mkdir -p dist
dpkg-deb --root-owner-group -Zxz --build "$pkg" dist/VeyShell-linux-amd64.deb
dpkg-deb --info dist/VeyShell-linux-amd64.deb
