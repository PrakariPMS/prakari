# ADR 0017: Server self-updates and local workstation installation

- Status: Accepted
- Date: 2026-11-30
- Decider: project owner
- Related: [ADR 0001](0001-frontend-architecture.md) (Electron shell and native CI builds), [ADR 0004](0004-backup-and-replication.md) (hosted edition), [ADR 0007](0007-replicas-and-server-takeover.md) (replica PCs and `prakari.local` mDNS), [ADR 0011](0011-lan-tls.md) (LAN TLS hostname `<label>.lan.<domain>` and offline fallback), [ADR 0015](0015-second-factor-and-session-record.md) (in-memory `user_session` and second factor)
- Amends: [ADR 0002](0002-office-deployment.md), consequence "Electron updates ship to the server and to silent-print PCs, not to every operatory" (this ADR specifies delivery across Windows, macOS, and Linux); [ADR 0003](0003-schema-migrations.md), decision 5 (pre-migration backup written to `.tmp`, `fsync`ed, and atomically renamed)

## Context

Prakari runs on Windows, macOS, and Linux ([ADR 0001](0001-frontend-architecture.md)). In a single-building dental office, one server PC runs the Rust API server (`prakari-api`), `prakari-admin`, and the bundled web UI (`ui/dist`); ordinary seats use a browser; silent-print PCs and the server PC run the Electron shell (`desktop/`); and optional replica PCs run the Prakari service in replica mode ([ADR 0002](0002-office-deployment.md), [ADR 0007](0007-replicas-and-server-takeover.md)).

Dental offices rarely have dedicated IT staff. Two operational friction points must be solved without compromising patient data or security:

1. **Keeping the office server current without disrupting clinic hours or creating a privilege-escalation path.** `prakari-api`, `prakari-admin`, and `ui/dist` must upgrade atomically ([ADR 0003](0003-schema-migrations.md) decision 8). On Windows, a running executable cannot overwrite itself on disk. An update must never restart the server mid-day, must never lose unsaved clinical edits, and must recover cleanly if a new release fails before accepting traffic.
2. **Setting up and updating workstations from a local URL.** Browser seats need nothing installed, but silent-print PCs and replica PCs need a native install pointed at the office server (`https://<label>.lan.<domain>` or `http://prakari.local`). Today [`desktop/src/config.js`](../../desktop/src/config.js) reads `config.json` from `app.getAppPath()` (inside the signed application bundle) and falls back to `http://127.0.0.1:8080`, requiring manual setup on each machine.

Prakari's principles require that nothing depend on our hosted servers to run the day, and that every binary executed on any office machine be cryptographically verified end to end even over an unencrypted local network.

## Decision

### Hosted release server, key delegation, and signed JSON manifest

1. **A public static HTTPS release feed using signed JSON.** Prakari operates a hosted release server (static object storage behind HTTPS, e.g. Cloudflare R2, overridable via `--update-url` so a fork or self-hosted practice can run its own mirror). It serves:
   - A signed **key delegation** (`delegation.json` + detached signature envelope `delegation.json.sig`).
   - A signed **release manifest** per channel (`<channel>/manifest.json` + detached signature envelope `<channel>/manifest.json.sig`) for `stable` (default) and `beta`.
   - Versioned artifacts for each supported target (`windows-x86_64`, `macos-aarch64`, `macos-x86_64`, `linux-x86_64`):
     - **Server bundle**: one archive containing `prakari-api`, `prakari-admin`, and `ui/dist` at the exact same version. Replicas use the same signed server bundle.
     - **Workstation installer and update payload**: signed Electron shell packages for Windows (per-user NSIS `.exe`), macOS (notarized `.dmg` + `ditto`-built `.zip` update archive so framework symlinks survive), and Linux (per-user `.tar.gz` + install script).
   - Optionally, CI emits an unsigned human-only Atom feed of release notes from the same metadata for feed readers; the updater never reads RSS or Atom.
   - Updates are **not paywalled in v1** (see Alternatives and Open). All offices pull from the same public signed feed; paid support is gated separately.
2. **Two-tier trust chain with algorithm agility, downgrade protection, and freeze protection.**
   - **Algorithm-agile keys and multi-signature envelopes:** Compiled offline root key(s) and active online CI signing key(s) in `delegation.json` each carry `{ "key_id", "alg", "public_key" }` (`"ed25519"` in v1). Detached `.sig` files are JSON envelopes containing a list of `{ "key_id", "alg", "sig" }` entries over the exact bytes of the target JSON file. Multiple algorithms may co-sign the same file (for example, `ed25519` alongside `ml-dsa-65` during a future post-quantum migration), allowing older clients to keep verifying `ed25519` while upgraded clients require both—with no flag day.
   - **No algorithm negotiation or downgrade:** Verifiers enforce a compiled-in required-algorithm policy (`["ed25519"]` in v1), require `sig.alg == key.alg` (never letting a signature override a key's bound algorithm, and refusing `none` or unrecognized required algorithms), and ignore unrequested extra signatures from future algorithms.
   - An **offline root key** (compiled into `prakari-api`, `prakari-supervisor`, and the Electron shell) signs `delegation.json`, which carries a monotonic `delegation_seq`, active online CI signing key(s), optional `revoked_key_ids`, and a 1-year `expires` timestamp (rotated on a 6-month calendar).
   - The **online CI signing key** signs `manifest.json`. The signed JSON payload includes:
     - `channel` (`stable` | `beta`), preventing cross-channel substitution;
     - `version` (strict semver) and `schema_version` (`PRAGMA user_version` of that release);
     - a single global monotonic `release_seq` shared across all channels;
     - `released_at` and `expires` (21 days), refreshed weekly by a scheduled CI timestamp job even when no new version ships;
     - per-target artifact entries carrying `target`, `url`, `size`, and a `hashes` map (`{ "sha256": "<hex>" }` in v1, allowing additional digests such as `sha512` or `sha3-256` to be added later without breaking older verifiers).
   - **Monotonicity and freeze checks (server):** The server requires `release_seq >= installed_seq`. If `release_seq == installed_seq` (a weekly timestamp refresh), artifact hashes must match the installed release identically or the manifest is rejected. Switching from `beta` back to `stable` holds the office at its installed version until `stable` surpasses its `release_seq`. An expired manifest blocks auto-apply and raises a non-blocking admin warning ("Update feed has not refreshed since …"); clinic operations continue uninterrupted.
   - All native installers and binaries are also OS-signed in CI: Authenticode on Windows (Azure Trusted Signing), Developer ID + Apple Notarization with a stapled ticket (so offline LAN verification succeeds) and a stable bundle/signing identifier on macOS (so TCC and firewall grants survive updates).

### Server self-update and privilege boundary

3. **Unprivileged `prakari-api`, privileged `prakari-supervisor`, and copy-before-verify.** `prakari-api` never runs as `root` or `LocalSystem` and has write permission **only** to `<data-dir>` and `staging/`. `releases/` and `current.json` are owned by `root`/`LocalSystem` and are read-only to `prakari-api`.
   - **Unix (macOS `launchd` system daemon under `/Library/Application Support/Prakari/`, Linux `systemd` unit under `/var/lib/prakari/`):** `prakari-supervisor` runs as `root`, binds ports 80/443 on Linux and passes the listening file descriptors to the child (systemd-socket-activation style, avoiding `AmbientCapabilities` across `setuid`), and spawns `prakari-api` dropped to `_prakari` (macOS) or `prakari` (Linux).
   - **Windows (two-service SCM model under `%ProgramData%\Prakari\`):** Because Windows virtual service accounts (`NT SERVICE\Prakari`) cannot be spawned via `CreateProcessAsUser` and restricted `LocalSystem` tokens still carry the `SYSTEM` SID, Windows installs two SCM services:
     - `PrakariSupervisor` running as `LocalSystem` (automatic start);
     - `Prakari` running as `NT SERVICE\Prakari` (manual start, no SCM recovery actions).
     To start or switch versions, `PrakariSupervisor` updates `Prakari`'s `ImagePath` via `ChangeServiceConfig` to `releases\<ver>\prakari-api.exe`, calls `StartService`, and monitors exit code `75` via `dwServiceSpecificExitCode` with `NotifyServiceStatusChange`.
   - **Versioned layout and frozen supervisor contract:** Each verified release lives in `releases/<version>/` containing `prakari-api`, `prakari-admin`, `ui/dist`, and the exact `manifest.json`, `delegation.json`, and `.sig` files that authorized it. Active state is tracked in root-owned `current.json` (`format: 1`, updated via temp file, `fsync`, and atomic rename — avoiding Windows symlink privilege issues):
     ```json
     {
       "format": 1,
       "active": "1.2.0",
       "active_seq": 12,
       "previous": "1.1.0",
       "pending": null,
       "pending_attempts": 0,
       "failed_version": null
     }
     ```
     A thin `prakari-admin` shim on `PATH` reads root-owned `current.json` and execs `releases/<active>/prakari-admin`, preserving [ADR 0003](0003-schema-migrations.md) decision 8 without trusting `prakari-api`. `prakari-supervisor` performs **no network I/O** and is **reinstall-only**; its contract with `prakari-api` is frozen at `format: 1`, exit code `75`, and the loopback readiness socket.
   - **Copy-before-verify (eliminating staging TOCTOU):** `prakari-api` downloads the archive, `manifest.json`, `delegation.json`, and `.sig` files into `staging/<ver>/`, writes `staging/apply-request.json` (`{ "version": "<ver>" }`), and exits with code `75`. `prakari-supervisor` validates `version` against a strict semver regex, **copies** the staged files into a root-owned temporary directory first, then verifies the delegation chain, manifest signature(s) under the compiled required-algorithm policy, `expires`, `channel`, `target`, `version` equality with the signed manifest, `release_seq > active_seq`, and the required archive digest(s) in `hashes` (`sha256` in v1) and exact byte size before extracting. Extraction rejects absolute paths, `..`, symlinks, hardlinks, device nodes, duplicate entries, and Windows reserved names. Renaming into `releases/<ver>/` retries with exponential backoff on Windows to tolerate Defender file-handle locks.
4. **Two-phase update: background stage, off-hours auto-apply by default, zero patient-data loss.**
   - `prakari-api` polls the release feed every 6 hours (with jitter) and on admin request. Network failures log quietly and retry later. When a newer verified release exists and free disk space exceeds 3× the archive size, `prakari-api` downloads it into `staging/<new>/` and notifies admins (`security.admin`) via the UI and server tray ([desktop/src/tray.js](../../desktop/src/tray.js)).
   - **Off-hours maintenance window is ON by default** (default `02:00–04:00` in the office's building timezone, configurable; manual-only apply is an opt-out). If the server PC is asleep and misses the window, the update remains pending and notifies admins — it never falls back to applying during clinic hours.
   - **Idle and unsaved-edit gate:** Automatic apply runs only when no authenticated user-initiated action (ignoring background WebSocket pings and read-only polling) has occurred for 15 minutes **and** no active chart holds unsaved clinical edits (such as in-progress perio readings). Manual apply (`Setup` or `prakari-admin update apply`) either persists open drafts server-side before shutdown or blocks apply while any seat has unsaved edits, listing the affected seats. The confirmation prompt states plainly: *"Applying this update will sign out all staff. Remote users must enter their second factor again."* ([ADR 0015](0015-second-factor-and-session-record.md) decision 4).
5. **Readiness, atomic pre-migration backup, and WAL-safe rollback.**
   - Before running any schema migration ([ADR 0003](0003-schema-migrations.md) decision 5), `prakari-api` writes the SQLite online backup to `<db>.pre-v<N>.tmp`, `fsync`s it, and atomically renames it to `<db>.pre-v<N>`. Rollback trusts only the renamed file.
   - **Readiness is defined strictly as "HTTP/HTTPS listeners bound and migrations complete."** `prakari-api` signals readiness to `prakari-supervisor` over a per-launch loopback token socket passed via environment variable. During schema migrations, `prakari-api` emits progress heartbeats strictly from the migration loop itself (never from an independent timer thread) so large databases do not trip the 60-second startup timeout while hung migrations still time out.
   - **Before readiness:** If the new binary exits or times out before signaling readiness:
     - If `PRAGMA user_version` did **not** change and the exit was not a DB/migration error, `prakari-supervisor` retries up to 2 total attempts (`pending_attempts < 2`) before giving up, clearing `pending`, recording `failed_version` in `current.json` (so auto-apply does not loop), and restarting `releases/<active>/prakari-api`.
     - If `PRAGMA user_version` already incremented (or the exit code indicates a DB/migration failure), `prakari-supervisor` does **not** retry. Because migrations run before HTTP listeners bind ([ADR 0003](0003-schema-migrations.md) decision 4), no user writes have occurred. `prakari-supervisor` verifies `<db>.pre-v<N>` (`PRAGMA integrity_check` and `PRAGMA user_version` matching `active`'s `schema_version`), moves **all three** files (`<db>`, `<db>-wal`, `<db>-shm`) together aside to `<db>.failed-v<M>{,-wal,-shm}`, copies `<db>.pre-v<N>` into place, restores the `prakari-api` service account's file ownership/ACLs before starting `releases/<active>/prakari-api`, records `failed_version`, and raises a critical tray/UI alert with the failure log path.
   - **After readiness:** `prakari-supervisor` promotes `pending` to `active` and moves the prior `active` to `previous`. Once HTTP traffic is accepted, **no automatic rollback occurs**. Reverting after go-live is an explicit privileged operator action while the server is stopped: restoring `<db>.pre-v<N>` (acknowledging loss of work recorded since the upgrade) and running `prakari-admin update rollback`, which flips root-owned `current.json` back to `previous` as a one-time operator-authorized exception to `release_seq` monotonicity, records the rolled-back version in `failed_version` so auto-apply does not immediately re-apply it, and logs an audit entry when the server starts.
6. **Hosted edition disables self-update.** Hosted servers ([ADR 0004](0004-backup-and-replication.md)) run with `--no-self-update`; platform deployments roll out hosted binaries directly.

### Replica version alignment and promotion

7. **Schema-safe replica staging, replication, and promotion.**
   - When the primary stages `vN+1`, connected replicas pull and verify `vN+1` from the primary's LAN mirror immediately.
   - The primary pushes a snapshot of `schema_version = S` only to replicas that report a release supporting `S` already staged or active. Replicas store received snapshots as opaque bytes without opening them with their active binary, so holding a `schema_version = S+1` snapshot while `vN+1` is staged is safe.
   - Once the primary activates `vN+1`, replicas automatically apply their staged `vN+1` through the same `prakari-supervisor` mechanism (replicas serve no UI seats).
   - **Retention and promotion:** `prakari-supervisor` keeps `active` and `previous`, and **never prunes a release whose `schema_version` matches any snapshot held on disk**. `prakari-admin promote` reads the newest checked snapshot's `PRAGMA user_version` and activates the highest `release_seq` release in `releases/` matching that `schema_version` (an explicit operator-authorized exception to `release_seq >= active_seq` when the newest snapshot predates the replica's current binary).
   - Any update credential file (if added later) lives inside `<db>.tls/` so promoted replicas inherit it automatically ([ADR 0011](0011-lan-tls.md) decision 9).

### Local workstation installation (`/install`) and verified LAN updates

8. **One local URL for every workstation.** The office server serves `/install` at `https://<label>.lan.<domain>/install` (and `http://prakari.local/install` on the offline fallback). Because client installers are public signed binaries, `/install` does not rely on `--office-network` filtering; replica enrollment remains gated by an admin-issued pairing code. `/install` detects OS and architecture (with explicit links for Windows, macOS Apple Silicon/Intel, and Linux x64) and offers:
   - **Browser seat (default):** opens the UI directly and serves `/manifest.webmanifest` so Chrome and Edge offer one-click desktop/taskbar app shortcuts with zero native install.
   - **Workstation App (Electron shell, for silent USB printing and server tray):** downloads the unmodified, signed installer cached on the office server:
     - **Windows:** per-user NSIS `.exe` (`%LocalAppData%\Programs\Prakari`, no UAC prompt).
     - **macOS:** notarized `.dmg` installed into `~/Applications` (user-writable so non-admin users can auto-update via Squirrel.Mac; the app detects and warns if launched under App Translocation straight from the `.dmg`).
     - **Linux:** per-user `.tar.gz` unpacked by a small install script into `~/.local/share/prakari/<ver>/` with a `.desktop` launcher and versioned directory swap. On Ubuntu 24.04+ (where `kernel.apparmor_restrict_unprivileged_userns = 1` blocks Chromium's sandbox), the install script prompts for `sudo` **once** to install `/etc/apparmor.d/prakari` (`profile prakari @{HOME}/.local/share/prakari/*/prakari flags=(unconfined) { userns, }`, whose glob survives self-updates). The shell never silently falls back to `--no-sandbox`; if sandboxing is blocked it refuses to launch with a clear fix message.
   - **Replica PC ([ADR 0007](0007-replicas-and-server-takeover.md)):** downloads the signed server/replica installer and requires a single-use, 15-minute pairing code generated by `security.admin`. The pairing code embeds the server's current TLS certificate SPKI SHA-256 fingerprint **for the pairing handshake only** (surviving 47-day ACME renewals) alongside a one-time secret; server and replica complete a mutual HMAC handshake and exchange long-term mutual authentication keys for all subsequent snapshot and replication traffic.
9. **Verified workstation discovery without modifying signed installers.** The office server never modifies installer bytes. Writable workstation config moves from `app.getAppPath()` ([desktop/src/config.js](../../desktop/src/config.js)) to `app.getPath('userData')/config.json` (with `PRAKARI_SERVER_URL` taking precedence and `app.getAppPath()/config.json` as read-only fallback). On first launch without `config.json`:
   - The Electron shell browses `_prakari._tcp.local.` via mDNS (macOS `Info.plist` declares `NSLocalNetworkUsageDescription` and `NSBonjourServices` for `_prakari._tcp`).
   - It accepts only hostnames matching `^[a-z2-7]{8}\.lan\.<compiled-domain>$` over valid publicly trusted TLS — never auto-accepting a discovered `http://` address.
   - Because any Prakari customer holds a valid TLS certificate for *their own* label, the shell does **not** trust an attacker-controlled practice name; instead it derives a deterministic short **word phrase** from `<label>`, displays the hostname and word phrase, and asks staff to confirm it matches the word phrase shown on the server's Setup screen or server tray (one click when a single candidate is found).
   - If mDNS is unavailable or the office is on the plain-HTTP offline fallback, staff paste the URL from `/install` manually (with an explicit unencrypted warning for `http://`).
10. **Office server as a version-locked LAN mirror with end-to-end Electron verification.**
    - The office server caches workstation and replica artifacts on demand (per OS/arch actually requested) in `<data-dir>/update-cache/` after verifying the signature envelope(s) and required artifact digest(s) in `hashes`.
    - To prevent client/server API skew, the LAN mirror relays the **active** release's `manifest.json`, `delegation.json`, and `.sig` files from `releases/<active>/` — never a merely staged newer release.
    - **No `electron-updater` YAML synthesis:** Rather than generating unsigned `latest*.yml` files (which break end-to-end verification on Linux over plain HTTP), `desktop/src/` runs a small built-in verified updater:
      1. Fetches `manifest.json`, `delegation.json`, and `.sig` files from the office server (`https://<label>.lan.<domain>/updates/` for workstations; `http://localhost:<port>/updates/` for the server PC's own tray).
      2. Verifies the offline-root → CI-key delegation chain under its compiled required-algorithm policy (`["ed25519"]` in v1, honoring `revoked_key_ids` and enforcing `sig.alg == key.alg`), `channel`, `target`, and `release_seq >= installed_seq`, then downloads the matching artifact and verifies the required digest(s) in `hashes` (`sha256` in v1) and exact byte size before installing. Workstations intentionally **skip `expires` checks** on both manifest and delegation (freshness is the server's job; otherwise an office pinned on `vN` past manifest or delegation expiry could not install a new workstation). After a manual `update rollback` on the server, any Electron shell already at the newer version stays on that shell version rather than downgrading; the rolled-back server still serves the matching UI ([ADR 0001](0001-frontend-architecture.md)).
      3. Installs via the verified local file:
         - **Windows:** runs the verified NSIS `.exe` with `/S --force-run` (relying on the signature-pinned `hashes` digest rather than PowerShell Authenticode checks that AppLocker/Constrained Language Mode can block).
         - **macOS:** serves the verified `ditto`-built `.zip` over an ephemeral `127.0.0.1:<random-port>/<random-token>/` proxy to Electron's built-in `autoUpdater` (Squirrel.Mac), preserving Squirrel.Mac's designated-requirement code-signature verification.
         - **Linux:** unpacks to `~/.local/share/prakari/<ver>/`, atomically flips the `current` symlink, and relaunches.
    - Browser seats compare `X-Prakari-Version` (and WebSocket reconnect version) against their loaded UI version and show a non-intrusive *"Prakari was updated — reload"* banner.

### Authorization and audit

11. **Admin permissions and audit trail.** Triggering an update check, applying an update, changing the update channel or maintenance window, and creating or revoking a replica pairing code all require `security.admin` and record an `audit_event` row on both success and denial.

## Alternatives considered

- **Using `electron-updater` with office-generated `latest.yml` / `latest-mac.yml`.** Synthesized YAML files are unsigned, leaving Linux updates over the plain-HTTP LAN fallback vulnerable to MITM code execution. Relaying the original signed `manifest.json` + `.sig` directly to a small verified updater closes the gap on all three OSes. Rejected.
- **RSS / Sparkle appcast as the machine update feed.** Adds XML parsing surface and lacks a clean multi-OS/multi-role schema with `release_seq`, `schema_version`, and `expires`. Signed JSON is simpler and unambiguous; an unsigned human-only Atom changelog can still be emitted from the same metadata. Rejected.
- **Separate paid update feed or gating feature releases while leaving security fixes free.** Two feeds split `release_seq` ordering and complicate subscription lapse/renewal. With one monotonic `release_seq`, gating `vN+1` while leaving security release `vN+2` free leaks `vN+1`'s features into `vN+2` unless separate security backport branches are maintained. Deferred in favor of ungated v1 updates (see Open). Rejected for v1.
- **Single-service `LocalSystem` with restricted token or `CreateProcessAsUser` on Windows.** Windows virtual service accounts (`NT SERVICE\Prakari`) cannot be spawned via `CreateProcessAsUser`, and restricted `LocalSystem` tokens still carry the `SYSTEM` SID. The two-service SCM model gives a real OS privilege boundary. Rejected.
- **Filename-hint server binding (`Prakari-Setup__<host>.exe`).** Does not work inside macOS `.dmg` bundles, breaks when browsers append `(1)` to duplicate downloads, and trusts user-modifiable filenames. mDNS + word-phrase confirmation + manual paste covers all cases cleanly. Rejected.
- **Linux AppImage for workstations.** Ubuntu 22.04+ omits `libfuse2` by default, and Ubuntu 24.04 AppArmor blocks Chromium's sandbox inside AppImages regardless. A per-user `.tar.gz` with versioned directories avoids FUSE entirely while keeping the AppArmor profile glob simple. Rejected.
- **OS package managers (`winget`, Homebrew, `apt`) or Docker/Watchtower.** Require IT tooling on each PC, cannot keep server/replica/print-PC versions aligned over an offline LAN, and violate [ADR 0002](0002-office-deployment.md)'s minimal-moving-parts goal. Rejected.

## Consequences

- Office servers self-update safely across Windows, macOS, and Linux with a real privilege boundary between the network-facing `prakari-api` and the privileged `prakari-supervisor`.
- Workstations install from one local URL (`/install`), verify server identity with a word-phrase check, and stay version-locked to the server over the LAN with end-to-end cryptographic verification on every OS (`ed25519` + `sha256` in v1, algorithm-agile for future hybrid post-quantum transitions).
- Windows carries a two-service SCM setup (`PrakariSupervisor` + `Prakari`), while macOS and Linux use a single supervisor process that drops privileges to `_prakari`/`prakari` (passing listening fds for ports 80/443 on Linux).
- Per-user Windows NSIS installs (`%LocalAppData%`) avoid UAC prompts but install separately per Windows profile and may be blocked by MSP AppLocker/WDAC policies; new Azure Trusted Signing identities also go through a brief SmartScreen reputation ramp.
- [`desktop/src/config.js`](../../desktop/src/config.js) moves writable config to `app.getPath('userData')/config.json`, and chart/perio workflows must either persist drafts server-side or report unsaved edits so updates never lose clinical work.
- CI must build, sign, and notarize Windows/macOS artifacts, run a weekly manifest timestamp refresh job, and execute an offline-root delegation ceremony every 6 months.
- Server disk usage increases by retained releases (at least `active`, `previous`, and any release matching a held snapshot's `schema_version`) plus on-demand cached workstation installers (~200–400 MB typical).

## Open

- **Future update gating vs. ungated updates.** V1 ships one public signed feed with ungated updates. If future releases require paid update subscriptions, the project must choose between gating *all* prebuilt binaries behind a bearer token (keeping AGPL source public) or maintaining security-only backport branches (which requires a second release track).
- **Linux native workstation demand.** Ordinary Linux seats already work in Chrome/Firefox without a native install; confirm before building the Linux workstation tarball/AppArmor installer whether real dental offices run Linux silent-print PCs (or only Linux server PCs).
- **Windows per-machine MSI for MSP-managed offices.** If pilot offices run AppLocker/WDAC blocking `%LocalAppData%` executables, add an optional per-machine MSI alongside the per-user NSIS default.
- **Initial Windows server installer format.** WiX MSI (GPO-friendly) vs. NSIS `.exe` (shared toolchain with the Electron workstation installer) for first-time installation of `PrakariSupervisor` + `Prakari`.
- **Linux `arm64` and `.deb` workstation packages.** Deferred until a customer requests them.
