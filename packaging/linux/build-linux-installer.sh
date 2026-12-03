#!/bin/sh
set -eu

VERSION="${1:-0.1.0}"
OUT_DIR="${2:-dist/linux}"
STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/prakari-linux-pkg.XXXXXX")"
trap 'rm -rf "$STAGE_DIR"' EXIT INT TERM

mkdir -p "$OUT_DIR"
TAR_ROOT="$STAGE_DIR/tarball"
mkdir -p "$TAR_ROOT/ui"

if [ -n "${PRAKARI_SERVER_BIN:-}" ] && [ -f "$PRAKARI_SERVER_BIN" ]; then
  cp "$PRAKARI_SERVER_BIN" "$TAR_ROOT/prakari-server"
  chmod +x "$TAR_ROOT/prakari-server"
fi
if [ -n "${PRAKARI_ADMIN_BIN:-}" ] && [ -f "$PRAKARI_ADMIN_BIN" ]; then
  cp "$PRAKARI_ADMIN_BIN" "$TAR_ROOT/prakari-admin"
  chmod +x "$TAR_ROOT/prakari-admin"
fi
if [ -d "ui/dist" ]; then
  cp -R ui/dist "$TAR_ROOT/ui/dist"
fi

cp packaging/linux/install-desktop.sh "$TAR_ROOT/install-desktop.sh"
cp packaging/linux/prakari.desktop "$TAR_ROOT/prakari.desktop"
cp packaging/linux/prakari.service "$TAR_ROOT/prakari.service"
cp packaging/linux/apparmor-prakari "$TAR_ROOT/apparmor-prakari"
chmod +x "$TAR_ROOT/install-desktop.sh"

tar -czf "$OUT_DIR/prakari-linux-x86_64.tar.gz" -C "$TAR_ROOT" .

if command -v dpkg-deb >/dev/null 2>&1; then
  DEB_ROOT="$STAGE_DIR/deb"
  mkdir -p "$DEB_ROOT/DEBIAN" \
           "$DEB_ROOT/var/lib/prakari/bin" \
           "$DEB_ROOT/var/lib/prakari/data" \
           "$DEB_ROOT/var/lib/prakari/share" \
           "$DEB_ROOT/var/lib/prakari/ui" \
           "$DEB_ROOT/lib/systemd/system" \
           "$DEB_ROOT/etc/apparmor.d" \
           "$DEB_ROOT/usr/share/applications"

  [ -f "$TAR_ROOT/prakari-server" ] && cp "$TAR_ROOT/prakari-server" "$DEB_ROOT/var/lib/prakari/bin/"
  [ -f "$TAR_ROOT/prakari-admin" ] && cp "$TAR_ROOT/prakari-admin" "$DEB_ROOT/var/lib/prakari/bin/"
  [ -d "$TAR_ROOT/ui/dist" ] && cp -R "$TAR_ROOT/ui/dist" "$DEB_ROOT/var/lib/prakari/ui/dist"
  cp packaging/linux/prakari.service "$DEB_ROOT/lib/systemd/system/prakari.service"
  cp packaging/linux/apparmor-prakari "$DEB_ROOT/etc/apparmor.d/prakari"
  cp packaging/linux/prakari.desktop "$DEB_ROOT/usr/share/applications/prakari.desktop"

  cat > "$DEB_ROOT/DEBIAN/control" <<EOF
Package: prakari
Version: $VERSION
Section: misc
Priority: optional
Architecture: amd64
Maintainer: Prakari PMS <support@prakari.com>
Description: Open-source dental practice management system
 Single-server SQLite dental practice management system with browser seats.
EOF

  cat > "$DEB_ROOT/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -eu
if ! id -u prakari >/dev/null 2>&1; then
  useradd --system --home-dir /var/lib/prakari --shell /usr/sbin/nologin prakari || true
fi
chown -R prakari:prakari /var/lib/prakari || true
if command -v systemctl >/dev/null 2>&1; then
  systemctl daemon-reload || true
fi
EOF
  chmod 0755 "$DEB_ROOT/DEBIAN/postinst"
  dpkg-deb --build "$DEB_ROOT" "$OUT_DIR/prakari-linux-x86_64.deb"
fi

printf 'Packaged Linux artifacts in %s\n' "$OUT_DIR"
