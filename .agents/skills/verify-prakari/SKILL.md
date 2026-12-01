---
name: verify-prakari
description: >-
  Launch, health-check, drive, and capture user-level proof against Prakari (Svelte web UI,
  HTTP API, and prakari-admin CLI) running inside an isolated Linux/arm64 Apple Container.
  Use when verifying UI workflows, API behavior, admin CLI commands, or visual/keyboard regressions
  end to end against a real running Prakari instance.
disable-model-invocation: false
---

# Verify Prakari

Prakari's primary surface is a keyboard-first Svelte 5 web application (`ui/dist`) served by the Rust `prakari-server` binary (`api/`), alongside a JSON/CSV HTTP API (`/api/*`) and the on-box `prakari-admin` CLI.

Every verification run boots a disposable Linux/arm64 **Apple Container** (`container` CLI 1.6+) connected over an Apple Containers `--publish-socket` Unix/vsock tunnel to a tracked localhost TCP forwarder (`http://127.0.0.1:<port>`, avoiding macOS Local Network privacy blocks on `192.168.64.x`), with an isolated filesystem (`/var/lib/prakari`) and isolated `agent-browser` session. Multiple verification runs can execute concurrently without sharing ports, sockets, cookies, databases, or host processes.

## Helpers

All lifecycle, health, driving, and teardown commands live in one executable script:

- [scripts/verify-prakari](./scripts/verify-prakari)
- [Containerfile](./Containerfile) (multi-stage `rust:1-slim-trixie` + `node:26-trixie-slim` -> `debian:trixie-slim` image carrying `prakari-server`, `prakari-admin`, and `/app/ui/dist`)

Run it from the repository root as `.agents/skills/verify-prakari/scripts/verify-prakari <subcommand>`.

## Launch

1. **Build the container image** whenever Rust, schema, or `ui/src` changed (uses BuildKit Cargo/npm caches and stages only clean source via APFS copy-on-write, never uploading host `target/` or `.git/`):

   ```bash
   .agents/skills/verify-prakari/scripts/verify-prakari build
   ```

2. **Launch an isolated verification instance** (demo mode seeds every weekday open with 11 role users and realistic patients including Marisol Vega `C-1001`; use `--mode db` for `prakari-admin` database/backup/export workflows):

   ```bash
   RUN_ID="verify-$(date -u +%Y%m%dT%H%M%SZ)"
   .agents/skills/verify-prakari/scripts/verify-prakari launch --run-id "$RUN_ID" --mode demo
   ```

   Readiness is proven automatically before `launch` returns: `container logs prakari-verify-$RUN_ID` prints `prakari-server listening on 127.0.0.1:8080` and `GET http://127.0.0.1:<port>/api/mode` (tunneled over `--publish-socket`) returns HTTP `200`.

   `launch` prints `RUN_ID`, `CONTAINER`, `URL`, `MODE`, `SESSION`, `ARTIFACTS`, and `GIT_REV`. Capture `URL` and `ARTIFACTS` for the run.

## Doctor

Run before the first drive and whenever anything looks unexpected:

```bash
.agents/skills/verify-prakari/scripts/verify-prakari doctor --run-id "$RUN_ID"
```

`doctor` is read-only and checks:
- Apple Containers service (`container system status`) is `running`
- Container `prakari-verify-$RUN_ID` is `running`
- Container's `prakari.git_rev` matches the current repo `HEAD` (flags stale builds)
- `GET <URL>/api/mode` returns HTTP `200` with the expected mode (`demo` or `database`)
- `GET <URL>/` returns HTTP `200` (SPA served)
- `/tmp/prakari-verify-artifacts/$RUN_ID` exists and is writable

## Drive

Drive the live app through its real user surfaces:

- **Web UI (`agent-browser`):**
  ```bash
  .agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" open "$URL"
  .agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" snapshot -i
  .agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" find role button click --name "Front desk" --exact
  .agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" wait '[data-testid="daybook-bar"]'
  .agents/skills/verify-prakari/scripts/verify-prakari browser --run-id "$RUN_ID" press 'Control+Space'
  ```
  Prefer ARIA roles/names and Prakari's stable `data-testid` attributes (`demo-roles`, `daybook-bar`, `command-menu`, `menu-row-*`, `chart`, `plan-card`, `ledger-card`, `claims-card`, `report-card`, `registration-toast`, `appointment-toast`) over pixel coordinates or DOM positions.
  Prakari is keyboard-first: drive menus with `Control+Space` and one-letter keys (`f`, `p`, `g`, `t`, `d`, `a`, `r`) rather than mouse workarounds wherever keyboard flows exist.

- **HTTP API read-back / auth checks (`curl` with per-run cookie jar):**
  ```bash
  .agents/skills/verify-prakari/scripts/verify-prakari api --run-id "$RUN_ID" /api/mode
  .agents/skills/verify-prakari/scripts/verify-prakari api --run-id "$RUN_ID" /api/session \
    -X POST -H 'content-type: application/json' -d '{"user_id":"01JD0000000000000000000016"}'
  ```

- **On-box admin CLI (`prakari-admin` inside the container):**
  ```bash
  .agents/skills/verify-prakari/scripts/verify-prakari admin --run-id "$RUN_ID" \
    export --db /var/lib/prakari/practice.sqlite --to /var/lib/prakari/exports/run1
  ```

## Evidence

Store all proof artifacts under `/tmp/prakari-verify-artifacts/$RUN_ID/<feature>/` (outside the container so teardown never removes them).

Proof standards:
- Drive the real user path (sign-in screen, `Control+Space` menu, real buttons/keys, real `prakari-admin` invocation) — never internal setters or test-only endpoints.
- Capture both the action and the resulting state, not only a final screenshot.
- For UI proof, capture an accessibility snapshot (`browser snapshot > "$ARTIFACTS/<feature>/state.aria.txt"`), a PNG screenshot (`browser screenshot "$ARTIFACTS/<feature>/state.png"`), and console/error checks (`browser errors`).
- For mutations (payments, bookings, plan decisions, claims, admin writes), verify persistence via a second read-only view (e.g., reopening the card/chart or reading `/api/...` / `sqlite3` inside the container).
- Record which feature ID and entry point produced each artifact.

## Cleanup

Always run cleanup at the end of a verification pass and after any failed attempt:

```bash
.agents/skills/verify-prakari/scripts/verify-prakari cleanup --run-id "$RUN_ID"
```

Cleanup closes ONLY `agent-browser --session prakari-verify-$RUN_ID`, stops and removes ONLY container `prakari-verify-$RUN_ID`, and deletes `/tmp/prakari-verify-runs/$RUN_ID.{env,cookies}`. It never kills by process name and **never removes `/tmp/prakari-verify-artifacts/$RUN_ID`**. After cleanup, verify `ls -la "/tmp/prakari-verify-artifacts/$RUN_ID"` still contains the captured evidence.

## Feature map

Read [features/README.md](./features/README.md) before driving, then follow the matching feature recipe:

- [Sign-in and Day Book](./features/sign-in-and-day-book.md)
- [Patient chart and treatment plan](./features/patient-chart-and-plan.md)
- [Patient ledger and payments](./features/ledger-and-payments.md)
- [Claims and remittance](./features/claims-and-remittance.md)
- [Reports, worklists, and prakari-admin CLI](./features/reports-and-admin.md)
