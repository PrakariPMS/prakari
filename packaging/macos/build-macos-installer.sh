#!/bin/sh
set -eu

VERSION="${1:-0.1.0}"
ARCH="${2:-aarch64}"
BUNDLE_ID="com.prakari.desktop"
OUT_DIR="${3:-dist/macos}"
APP_NAME="Prakari.app"
STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/prakari-macos-pkg.XXXXXX")"
trap 'rm -rf "$STAGE_DIR"' EXIT INT TERM

mkdir -p "$OUT_DIR"
APP_DIR="$STAGE_DIR/$APP_NAME"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources/ui"

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>prakari-launcher</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Prakari</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSLocalNetworkUsageDescription</key>
  <string>Prakari discovers and connects to your office Prakari server on the local network.</string>
  <key>NSBonjourServices</key>
  <array>
    <string>_prakari._tcp</string>
  </array>
</dict>
</plist>
EOF

cat > "$APP_DIR/Contents/MacOS/prakari-launcher" <<'EOF'
#!/bin/sh
set -eu
APP_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
case "$APP_ROOT" in
  /private/var/folders/*/AppTranslocation/*)
    osascript -e 'display alert "Move Prakari to Applications" message "Drag Prakari.app into Applications (or ~/Applications) before opening so updates and local settings persist."' >/dev/null 2>&1 || true
    exit 1
    ;;
esac
exec "$APP_ROOT/Contents/MacOS/prakari-server" --demo
EOF
chmod +x "$APP_DIR/Contents/MacOS/prakari-launcher"

if [ -n "${PRAKARI_SERVER_BIN:-}" ] && [ -f "$PRAKARI_SERVER_BIN" ]; then
  cp "$PRAKARI_SERVER_BIN" "$APP_DIR/Contents/MacOS/prakari-server"
  chmod +x "$APP_DIR/Contents/MacOS/prakari-server"
fi
if [ -n "${PRAKARI_ADMIN_BIN:-}" ] && [ -f "$PRAKARI_ADMIN_BIN" ]; then
  cp "$PRAKARI_ADMIN_BIN" "$APP_DIR/Contents/MacOS/prakari-admin"
  chmod +x "$APP_DIR/Contents/MacOS/prakari-admin"
fi
if [ -d "ui/dist" ]; then
  cp -R ui/dist "$APP_DIR/Contents/Resources/ui/dist"
fi

if [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
  codesign --deep --force --options runtime --timestamp \
    --identifier "$BUNDLE_ID" \
    --sign "$APPLE_SIGNING_IDENTITY" \
    "$APP_DIR"
fi

DMG_OUT="$OUT_DIR/Prakari-macos-${ARCH}.dmg"
if command -v hdiutil >/dev/null 2>&1; then
  rm -f "$DMG_OUT"
  hdiutil create -volname "Prakari $VERSION" -srcfolder "$APP_DIR" -ov -format UDZO "$DMG_OUT"
  if [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
    codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$DMG_OUT"
  fi
  if [ -n "${APPLE_NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "$DMG_OUT" --keychain-profile "$APPLE_NOTARY_PROFILE" --wait
    xcrun stapler staple "$DMG_OUT"
    spctl --assess --type open --context context:primary-signature -v "$DMG_OUT"
  fi
fi

PKG_ROOT="$STAGE_DIR/pkg-root"
mkdir -p "$PKG_ROOT/Library/Application Support/Prakari/bin" \
         "$PKG_ROOT/Library/Application Support/Prakari/data" \
         "$PKG_ROOT/Library/Application Support/Prakari/share" \
         "$PKG_ROOT/Library/LaunchDaemons"
cp packaging/macos/com.prakari.server.plist "$PKG_ROOT/Library/LaunchDaemons/com.prakari.server.plist"
if [ -f "$APP_DIR/Contents/MacOS/prakari-server" ]; then
  cp "$APP_DIR/Contents/MacOS/prakari-server" "$PKG_ROOT/Library/Application Support/Prakari/bin/prakari-server"
fi
if [ -f "$APP_DIR/Contents/MacOS/prakari-admin" ]; then
  cp "$APP_DIR/Contents/MacOS/prakari-admin" "$PKG_ROOT/Library/Application Support/Prakari/bin/prakari-admin"
fi

PKG_OUT="$OUT_DIR/Prakari-server-macos-${ARCH}.pkg"
if command -v pkgbuild >/dev/null 2>&1; then
  pkgbuild \
    --root "$PKG_ROOT" \
    --identifier "com.prakari.server" \
    --version "$VERSION" \
    --install-location "/" \
    "$PKG_OUT"
  if [ -n "${APPLE_INSTALLER_IDENTITY:-}" ]; then
    productsign --sign "$APPLE_INSTALLER_IDENTITY" --timestamp "$PKG_OUT" "${PKG_OUT}.signed"
    mv "${PKG_OUT}.signed" "$PKG_OUT"
  fi
  if [ -n "${APPLE_NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "$PKG_OUT" --keychain-profile "$APPLE_NOTARY_PROFILE" --wait
    xcrun stapler staple "$PKG_OUT"
  fi
fi

printf 'Packaged macOS artifacts in %s\n' "$OUT_DIR"
