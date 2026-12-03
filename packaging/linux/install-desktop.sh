#!/bin/sh
set -eu

VERSION="${1:-0.1.0}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
INSTALL_ROOT="${PRAKARI_LINUX_ROOT:-$HOME/.local/share/prakari}"
VERSION_DIR="$INSTALL_ROOT/$VERSION"
APP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
APPARMOR_SRC="$SCRIPT_DIR/apparmor-prakari"
APPARMOR_DST="/etc/apparmor.d/prakari"

mkdir -p "$VERSION_DIR" "$HOME/.local/bin" "$APP_DIR"
cp -R "$SCRIPT_DIR/." "$VERSION_DIR/"
if [ -f "$VERSION_DIR/prakari-server" ]; then
  chmod +x "$VERSION_DIR/prakari-server"
  ln -sf "$VERSION_DIR/prakari-server" "$HOME/.local/bin/prakari-server"
fi
if [ -f "$VERSION_DIR/prakari-admin" ]; then
  chmod +x "$VERSION_DIR/prakari-admin"
  ln -sf "$VERSION_DIR/prakari-admin" "$HOME/.local/bin/prakari-admin"
fi
if [ -f "$VERSION_DIR/prakari.desktop" ]; then
  cp "$VERSION_DIR/prakari.desktop" "$APP_DIR/prakari.desktop"
fi

if [ -r /proc/sys/kernel/apparmor_restrict_unprivileged_userns ]; then
  restricted="$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns 2>/dev/null || echo 0)"
  if [ "$restricted" = "1" ] && [ ! -f "$APPARMOR_DST" ] && [ -f "$APPARMOR_SRC" ]; then
    printf 'Ubuntu 24.04+ restricts unprivileged user namespaces for Chromium sandboxing.\n'
    printf 'Installing AppArmor profile at %s (one-time sudo prompt; Prakari never disables the sandbox)...\n' "$APPARMOR_DST"
    if command -v sudo >/dev/null 2>&1; then
      sudo install -m 0644 "$APPARMOR_SRC" "$APPARMOR_DST"
      sudo apparmor_parser -r "$APPARMOR_DST" || true
    else
      printf 'Run as root to enable the sandbox profile:\n  install -m 0644 "%s" "%s" && apparmor_parser -r "%s"\n' \
        "$APPARMOR_SRC" "$APPARMOR_DST" "$APPARMOR_DST" >&2
      exit 1
    fi
  fi
fi

printf 'Installed Prakari %s to %s\n' "$VERSION" "$VERSION_DIR"
