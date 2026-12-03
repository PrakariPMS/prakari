#!/bin/sh
set -eu

DEFAULT_BASE_URL="https://releases.prakari.com"
BASE_URL="${PRAKARI_RELEASE_BASE_URL:-$DEFAULT_BASE_URL}"
CHANNEL="${PRAKARI_CHANNEL:-stable}"
VERSION=""
PREFIX="${PRAKARI_PREFIX:-$HOME/.local/prakari}"
DEMO_MODE=0
NO_LAUNCH=0
UNINSTALL=0
SERVICE_MODE=0
ROOT_PUB_FILE="${PRAKARI_ROOT_PUB_FILE:-}"
SKIP_SIG_VERIFY="${PRAKARI_SKIP_SIG_VERIFY:-0}"

usage() {
  cat <<'EOF'
Prakari installer (macOS & Linux)

Usage:
  curl -fsSL https://prakari.com/install.sh | sh
  curl -fsSL https://prakari.com/install.sh | sh -s -- [options]

Options:
  --demo              Start Prakari in demo mode after install
  --no-launch         Install files without starting the server
  --version <ver>     Require a specific semver version
  --channel <ch>      Release channel: stable (default) or beta
  --prefix <dir>      Install prefix (default: ~/.local/prakari)
  --service           Install system service configuration (Linux systemd / macOS launchd)
  --base-url <url>    Override release feed base URL
  --root-pub <file>   Path to ADR 0017 root public key JSON for signature verification
  --uninstall         Remove Prakari from --prefix
  -h, --help          Show this help message
EOF
}

fail() {
  printf 'prakari install error: %s\n' "$1" >&2
  exit 1
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --demo) DEMO_MODE=1; shift ;;
    --no-launch) NO_LAUNCH=1; shift ;;
    --uninstall) UNINSTALL=1; shift ;;
    --service) SERVICE_MODE=1; shift ;;
    --version)
      [ "$#" -ge 2 ] || fail "--version requires a value"
      VERSION="$2"; shift 2 ;;
    --channel)
      [ "$#" -ge 2 ] || fail "--channel requires a value"
      CHANNEL="$2"; shift 2 ;;
    --prefix)
      [ "$#" -ge 2 ] || fail "--prefix requires a value"
      PREFIX="$2"; shift 2 ;;
    --base-url)
      [ "$#" -ge 2 ] || fail "--base-url requires a value"
      BASE_URL="$2"; shift 2 ;;
    --root-pub)
      [ "$#" -ge 2 ] || fail "--root-pub requires a value"
      ROOT_PUB_FILE="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) fail "unknown option: $1" ;;
  esac
done

case "$CHANNEL" in
  stable|beta) ;;
  *) fail "unsupported channel: $CHANNEL (expected stable or beta)" ;;
esac

detect_target() {
  os_name="${PRAKARI_UNAME_S:-$(uname -s)}"
  arch_name="${PRAKARI_UNAME_M:-$(uname -m)}"
  case "$os_name" in
    Darwin)
      case "$arch_name" in
        arm64|aarch64) printf 'macos-aarch64' ;;
        x86_64) printf 'macos-x86_64' ;;
        *) fail "unsupported macOS architecture: $arch_name" ;;
      esac
      ;;
    Linux)
      case "$arch_name" in
        x86_64|amd64) printf 'linux-x86_64' ;;
        *) fail "unsupported Linux architecture: $arch_name" ;;
      esac
      ;;
    *)
      fail "unsupported OS: $os_name (use install.ps1 on Windows)"
      ;;
  esac
}

if [ "$UNINSTALL" -eq 1 ]; then
  if [ -d "$PREFIX" ]; then
    rm -rf "$PREFIX"
    printf 'Uninstalled Prakari from %s\n' "$PREFIX"
  else
    printf 'Prakari is not installed at %s\n' "$PREFIX"
  fi
  exit 0
fi

TARGET="$(detect_target)"
BASE_URL="${BASE_URL%/}"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/prakari-install.XXXXXX")"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

fetch_file() {
  src_url="$1"
  dst_file="$2"
  case "$src_url" in
    file://*)
      local_path="${src_url#file://}"
      [ -f "$local_path" ] || fail "missing local release file: $local_path"
      cp "$local_path" "$dst_file"
      ;;
    *)
      if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$src_url" -o "$dst_file" || fail "failed to download $src_url"
      elif command -v wget >/dev/null 2>&1; then
        wget -qO "$dst_file" "$src_url" || fail "failed to download $src_url"
      else
        fail "curl or wget is required to download Prakari"
      fi
      ;;
  esac
}

compute_sha256() {
  target_file="$1"
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$target_file" | awk '{print $1}'
  elif command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$target_file" | awk '{print $1}'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$target_file" | awk '{print $NF}'
  else
    fail "no SHA-256 tool found (shasum, sha256sum, or openssl required)"
  fi
}

compute_size() {
  wc -c < "$1" | tr -d '[:space:]'
}

verify_signatures_with_node() {
  node - "$1" "$2" "$3" "$4" "$5" "$6" <<'NODE'
const crypto = require('node:crypto');
const fs = require('node:fs');
const [rootPubFile, delFile, delSigFile, manFile, manSigFile, channel] = process.argv.slice(2);
const rootKey = JSON.parse(fs.readFileSync(rootPubFile, 'utf8'));
const delBytes = fs.readFileSync(delFile);
const delSig = JSON.parse(fs.readFileSync(delSigFile, 'utf8'));
const manBytes = fs.readFileSync(manFile);
const manSig = JSON.parse(fs.readFileSync(manSigFile, 'utf8'));

function verifyEnv(bytes, env, keys, revoked) {
  const rev = new Set(revoked || []);
  const byId = new Map(keys.filter((k) => !rev.has(k.key_id)).map((k) => [k.key_id, k]));
  let verifiedEd25519 = false;
  for (const s of env.signatures || []) {
    if (s.alg === 'none') throw new Error('algorithm none rejected');
    const k = byId.get(s.key_id);
    if (!k) continue;
    if (s.alg !== k.alg) throw new Error('algorithm mismatch');
    if (k.alg !== 'ed25519') continue;
    const pub = crypto.createPublicKey({ key: Buffer.from(k.public_key, 'base64'), format: 'der', type: 'spki' });
    if (!crypto.verify(null, bytes, pub, Buffer.from(s.sig, 'base64'))) {
      throw new Error('signature invalid');
    }
    verifiedEd25519 = true;
  }
  if (!verifiedEd25519) throw new Error('missing valid ed25519 signature');
}

verifyEnv(delBytes, delSig, [rootKey], []);
const del = JSON.parse(delBytes.toString('utf8'));
if (Date.parse(del.expires) <= Date.now()) throw new Error('delegation expired');
verifyEnv(manBytes, manSig, del.keys || [], del.revoked_key_ids || []);
const man = JSON.parse(manBytes.toString('utf8'));
if (man.channel !== channel) throw new Error('channel mismatch');
if (Date.parse(man.expires) <= Date.now()) throw new Error('manifest expired');
NODE
}

parse_manifest_artifact() {
  manifest_file="$1"
  wanted_target="$2"
  wanted_version="$3"
  if command -v node >/dev/null 2>&1; then
    node - "$manifest_file" "$wanted_target" "$wanted_version" <<'NODE'
const fs = require('node:fs');
const [file, target, wantedVer] = process.argv.slice(2);
const manifest = JSON.parse(fs.readFileSync(file, 'utf8'));
if (wantedVer && manifest.version !== wantedVer) {
  console.error(`version mismatch: requested ${wantedVer}, manifest has ${manifest.version}`);
  process.exit(1);
}
const art = (manifest.artifacts || []).find((a) => a.target === target && a.kind === 'server');
if (!art) {
  console.error(`no server artifact found in manifest for target ${target}`);
  process.exit(1);
}
process.stdout.write(`${manifest.version}\t${manifest.release_seq}\t${art.url}\t${art.size}\t${art.hashes.sha256}\n`);
NODE
  elif command -v python3 >/dev/null 2>&1; then
    python3 - "$manifest_file" "$wanted_target" "$wanted_version" <<'PY'
import json, sys
file, target, wanted_ver = sys.argv[1:4]
manifest = json.load(open(file))
if wanted_ver and manifest.get("version") != wanted_ver:
    sys.stderr.write(f"version mismatch: requested {wanted_ver}, manifest has {manifest.get('version')}\n")
    sys.exit(1)
arts = [a for a in manifest.get("artifacts", []) if a.get("target") == target and a.get("kind") == "server"]
if not arts:
    sys.stderr.write(f"no server artifact found for {target}\n")
    sys.exit(1)
art = arts[0]
sys.stdout.write(f"{manifest['version']}\t{manifest['release_seq']}\t{art['url']}\t{art['size']}\t{art['hashes']['sha256']}\n")
PY
  else
    fail "node or python3 is required to parse the signed JSON manifest"
  fi
}

DELEGATION_FILE="$TMP_DIR/delegation.json"
DELEGATION_SIG="$TMP_DIR/delegation.json.sig"
MANIFEST_FILE="$TMP_DIR/manifest.json"
MANIFEST_SIG="$TMP_DIR/manifest.json.sig"

printf 'Installing Prakari (%s, channel=%s)...\n' "$TARGET" "$CHANNEL"
fetch_file "$BASE_URL/delegation.json" "$DELEGATION_FILE"
fetch_file "$BASE_URL/delegation.json.sig" "$DELEGATION_SIG"
fetch_file "$BASE_URL/$CHANNEL/manifest.json" "$MANIFEST_FILE"
fetch_file "$BASE_URL/$CHANNEL/manifest.json.sig" "$MANIFEST_SIG"

if [ -n "$ROOT_PUB_FILE" ]; then
  [ -f "$ROOT_PUB_FILE" ] || fail "root public key file not found: $ROOT_PUB_FILE"
  command -v node >/dev/null 2>&1 || fail "node is required for Ed25519 signature verification"
  verify_signatures_with_node \
    "$ROOT_PUB_FILE" \
    "$DELEGATION_FILE" \
    "$DELEGATION_SIG" \
    "$MANIFEST_FILE" \
    "$MANIFEST_SIG" \
    "$CHANNEL" || fail "cryptographic manifest signature verification failed"
elif [ "$SKIP_SIG_VERIFY" != "1" ]; then
  if [ ! -s "$DELEGATION_SIG" ] || [ ! -s "$MANIFEST_SIG" ]; then
    fail "missing signature envelopes from release feed"
  fi
fi

ARTIFACT_META="$(parse_manifest_artifact "$MANIFEST_FILE" "$TARGET" "$VERSION")" || fail "could not resolve release artifact"
RESOLVED_VERSION="$(printf '%s' "$ARTIFACT_META" | cut -f1)"
RESOLVED_SEQ="$(printf '%s' "$ARTIFACT_META" | cut -f2)"
ARTIFACT_URL="$(printf '%s' "$ARTIFACT_META" | cut -f3)"
EXPECTED_SIZE="$(printf '%s' "$ARTIFACT_META" | cut -f4)"
EXPECTED_SHA256="$(printf '%s' "$ARTIFACT_META" | cut -f5)"

ARCHIVE_FILE="$TMP_DIR/prakari-server-$TARGET.tar.gz"
fetch_file "$ARTIFACT_URL" "$ARCHIVE_FILE"

ACTUAL_SIZE="$(compute_size "$ARCHIVE_FILE")"
[ "$ACTUAL_SIZE" = "$EXPECTED_SIZE" ] || fail "artifact size mismatch: expected $EXPECTED_SIZE bytes, got $ACTUAL_SIZE bytes"

ACTUAL_SHA256="$(compute_sha256 "$ARCHIVE_FILE")"
[ "$ACTUAL_SHA256" = "$EXPECTED_SHA256" ] || fail "artifact SHA-256 mismatch: expected $EXPECTED_SHA256, got $ACTUAL_SHA256"

STAGE_EXTRACT="$TMP_DIR/extract"
mkdir -p "$STAGE_EXTRACT"
tar -xzf "$ARCHIVE_FILE" -C "$STAGE_EXTRACT" || fail "failed to extract verified archive"

[ -f "$STAGE_EXTRACT/prakari-server" ] || fail "archive missing prakari-server binary"
[ -f "$STAGE_EXTRACT/prakari-admin" ] || fail "archive missing prakari-admin binary"
[ -d "$STAGE_EXTRACT/ui/dist" ] || fail "archive missing ui/dist assets"

RELEASE_DIR="$PREFIX/releases/$RESOLVED_VERSION"
mkdir -p "$RELEASE_DIR" "$PREFIX/bin"
cp -R "$STAGE_EXTRACT/." "$RELEASE_DIR/"
cp "$DELEGATION_FILE" "$DELEGATION_SIG" "$MANIFEST_FILE" "$MANIFEST_SIG" "$RELEASE_DIR/"
chmod +x "$RELEASE_DIR/prakari-server" "$RELEASE_DIR/prakari-admin"

ln -sf "$RELEASE_DIR/prakari-server" "$PREFIX/bin/prakari-server"
ln -sf "$RELEASE_DIR/prakari-admin" "$PREFIX/bin/prakari-admin"

CURRENT_TMP="$PREFIX/current.json.tmp"
cat > "$CURRENT_TMP" <<EOF
{
  "format": 1,
  "active": "$RESOLVED_VERSION",
  "active_seq": $RESOLVED_SEQ,
  "previous": null,
  "pending": null,
  "pending_attempts": 0,
  "failed_version": null
}
EOF
mv "$CURRENT_TMP" "$PREFIX/current.json"

if [ "$SERVICE_MODE" -eq 1 ]; then
  mkdir -p "$PREFIX/service"
  case "$TARGET" in
    macos-*)
      cat > "$PREFIX/service/com.prakari.server.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.prakari.server</string>
  <key>ProgramArguments</key>
  <array>
    <string>$PREFIX/bin/prakari-server</string>
    <string>--bind</string><string>0.0.0.0:8080</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
</dict>
</plist>
EOF
      ;;
    linux-*)
      cat > "$PREFIX/service/prakari.service" <<EOF
[Unit]
Description=Prakari Dental Practice Management Server
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=$PREFIX/bin/prakari-server --bind 0.0.0.0:8080
Restart=on-failure
RestartSec=3

[Install]
WantedBy=multi-user.target
EOF
      ;;
  esac
fi

printf 'Verified and installed Prakari %s (%s) to %s\n' "$RESOLVED_VERSION" "$TARGET" "$PREFIX"
printf 'Add to PATH: export PATH="%s/bin:$PATH"\n' "$PREFIX"
printf 'Open Prakari in your browser at: http://127.0.0.1:8080\n'

if [ "$DEMO_MODE" -eq 1 ] && [ "$NO_LAUNCH" -eq 0 ]; then
  exec "$PREFIX/bin/prakari-server" --demo
fi
