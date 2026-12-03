# Release Pipeline, Signed Manifests, and Stable Download URLs

This document defines the release build, cryptographic verification contract (matching [ADR 0017](../adr/0017-updates-and-workstation-install.md)), and stable public download URLs shared by Prakari's one-line installers, single-download native installers, and `prakari.com`.

## 1. Stable Public URL Contract

All release URLs support overriding the release base via `PRAKARI_RELEASE_BASE_URL` (or `--update-url` on `prakari-server`) so self-hosted practices and forks can operate their own mirror.

### One-Line Bootstrap Scripts (hosted on `prakari.com`)

| Platform | Command | Hosted URL |
| --- | --- | --- |
| **macOS & Linux** | `curl -fsSL https://prakari.com/install.sh \| sh` | `https://prakari.com/install.sh` |
| **Windows (PowerShell)** | `irm https://prakari.com/install.ps1 \| iex` | `https://prakari.com/install.ps1` |

### Signed Trust Chain & Channel Manifests (`releases.prakari.com`)

| File | URL | Signed By |
| --- | --- | --- |
| Key delegation | `https://releases.prakari.com/delegation.json` | Offline root key (`delegation.json.sig`) |
| Stable channel manifest | `https://releases.prakari.com/stable/manifest.json` | Delegated online CI key (`stable/manifest.json.sig`) |
| Beta channel manifest | `https://releases.prakari.com/beta/manifest.json` | Delegated online CI key (`beta/manifest.json.sig`) |

### Stable Latest Single-Download Native Installers

| Target | Artifact Type | Stable URL |
| --- | --- | --- |
| `macos-aarch64` | Signed & notarized Apple Silicon `.dmg` | `https://releases.prakari.com/stable/latest/Prakari-macos-aarch64.dmg` |
| `macos-x86_64` | Signed & notarized Intel `.dmg` | `https://releases.prakari.com/stable/latest/Prakari-macos-x86_64.dmg` |
| `windows-x86_64` | Authenticode-signed Windows `.exe` installer | `https://releases.prakari.com/stable/latest/Prakari-Setup-windows-x86_64.exe` |
| `linux-x86_64` | Self-contained Linux `.tar.gz` bundle + installer | `https://releases.prakari.com/stable/latest/prakari-linux-x86_64.tar.gz` |
| `linux-x86_64` | Debian/Ubuntu `.deb` package | `https://releases.prakari.com/stable/latest/prakari-linux-x86_64.deb` |

### Versioned Self-Contained Server Bundles

Each server archive contains `prakari-server`, `prakari-admin`, and compiled `ui/dist` at the exact same version:

- `https://releases.prakari.com/releases/<version>/prakari-server-macos-aarch64.tar.gz`
- `https://releases.prakari.com/releases/<version>/prakari-server-macos-x86_64.tar.gz`
- `https://releases.prakari.com/releases/<version>/prakari-server-linux-x86_64.tar.gz`
- `https://releases.prakari.com/releases/<version>/prakari-server-windows-x86_64.zip`

## 2. Signing & Verification CLI (`scripts/release.cjs`)

The release pipeline (`.github/workflows/release.yml`) uses `node scripts/release.cjs` (Node.js built-in `ed25519` + `sha256`, zero third-party dependencies):

```sh
# Generate an offline root or online CI Ed25519 keypair
node scripts/release.cjs keygen --key-id root-2026 --out-dir ./keys

# Sign delegation.json with the offline root key
node scripts/release.cjs sign-delegation \
  --seq 1 --expires-days 365 \
  --root-pub ./keys/root-2026.pub.json --root-key ./keys/root-2026.key.pem \
  --ci-pub ./keys/ci-2026.pub.json --out-dir ./release-out

# Build & sign <channel>/manifest.json over all 4 target triples
node scripts/release.cjs build-manifest \
  --channel stable --version 1.0.0 --schema-version 0 --release-seq 1 \
  --artifacts-dir ./release-artifacts \
  --ci-pub ./keys/ci-2026.pub.json --ci-key ./keys/ci-2026.key.pem \
  --out-dir ./release-out

# Fail-closed verification (delegation chain, channel, expiry, monotonicity, SHA-256 + byte size)
node scripts/release.cjs verify \
  --root-pub ./keys/root-2026.pub.json \
  --delegation ./release-out/delegation.json \
  --delegation-sig ./release-out/delegation.json.sig \
  --manifest ./release-out/stable/manifest.json \
  --manifest-sig ./release-out/stable/manifest.json.sig \
  --channel stable --artifacts-dir ./release-artifacts
```

Automated tamper-rejection tests live in `scripts/release.test.cjs` and run as part of `node scripts/gate`.
