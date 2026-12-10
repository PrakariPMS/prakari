# Prakari

**Open-source practice management software for dental offices.**

Prakari is built for all-day use at the front desk, chairside, and in billing — covering the appointment book, clinical tooth and perio charting, treatment plans, patient ledger and receipts, insurance claims, worklists, and reports.

Website: [prakari.com](https://prakari.com)

---

## Architecture & Principles

- **One server PC, one SQLite file.** A single Rust process (`prakari-server`) owns the practice database (`schema/prakari/schema.sql`), with built-in scheduled backups and read-only LAN replicas. No separate database server or client install on every workstation.
- **Browser seats everywhere, Electron where silent printing is needed.** Ordinary workstations and operatory tablets connect in Chrome, Edge, or Safari; the server PC and silent-print seats can run the thin Electron shell in `desktop/`.
- **Runs with or without the internet.** Fonts, UI assets, and data live on the office server on the local network.
- **Explicit commands, permissions, and audit log.** Every write goes through a permission-checked, idempotent command that records an audit entry. The UI only offers actions permitted by each record's lifecycle.
- **Keyboard-first with full mouse paths.** Every action is reachable via the command menu (`Ctrl+Space` / `Cmd+K`), quick-line charting (e.g. `c 14 mo caries` with live readback before saving), and visible controls.
- **No data lock-in.** Your practice data lives in a standard SQLite file, with full practice export (`prakari-admin export`) and a versioned, PMS-agnostic interchange bundle format (`docs/interchange/v1/` + `prakari-admin import`) for importing from external converters.

---

## Repository Layout

```text
src/                 Core Rust domain library (charting, scheduling, ledger, claims, perio, permissions)
crates/
  rules/             Shared business rules and TypeScript type generation
api/                 Axum HTTP/WebSocket server (prakari-server), prakari-admin CLI, export-types
ui/                  Svelte 5 + Vite + TypeScript web interface
desktop/             Thin Electron shell for server tray & silent printing
schema/prakari/      SQLite schema and release migration fixtures
docs/
  adr/               Architecture Decision Records
  api/v1/            OpenAPI specification
  behavior/          Gherkin workflow features and scenario verification map
  interchange/v1/    PMS-agnostic interchange bundle v1 JSON Schemas
  data-model.md      Schema and domain invariants
  backup-checklist.md
  connect-ai-assistant.md  2-minute guide to connecting Claude, Cursor, or local LLMs via MCP
  mcp.md             MCP server interface specification
  runbooks/          Operations runbooks
tools/               Complexity checker, LAN TLS DNS Worker reference, Litestream unit
scripts/             Test gate, scenario checker, and lifecycle verifier
```

See [CONTEXT.md](./CONTEXT.md) for the domain glossary and [DESIGN.md](./DESIGN.md) for UI tokens and ergonomics rules.

---

## Quick Install

Install a signed, verified Prakari release with no Rust or Node.js prerequisites — or download the native installer for your platform at [prakari.com](https://prakari.com/#open-source):

**macOS & Linux**

```sh
curl -fsSL https://prakari.com/install.sh | sh
```

**Windows (PowerShell)**

```powershell
irm https://prakari.com/install.ps1 | iex
```

See [docs/operations/release-and-install.md](./docs/operations/release-and-install.md) for the signed release manifest contract, SHA-256 / Ed25519 verification instructions, and direct installer URLs.

---

## Quick Start (Build from Source)

### Prerequisites

- **Rust** (stable toolchain, edition 2024)
- **Node.js** 22+ and npm

### 1. Build the Web UI

```sh
cd ui
npm ci
npm run build
cd ..
```

### 2. Run the Server with the Built-In Demo Practice

```sh
cargo run --manifest-path api/Cargo.toml --bin prakari-server -- --demo
```

Open the printed local URL in your browser to explore the seeded demo dental office (appointment book, chart, perio, treatment plans, ledger, claims, and command menu).

### 3. Optional: Run the Desktop Shell (Dev Demo)

```sh
cd desktop
npm ci
npm run dev:demo
```

---

## Development & Testing

Prakari leans on end-to-end browser tests (`ui/browser-tests/*.test.ts`) for general workflows and user-facing behavior. Unit tests are reserved for money handling (ledger postings, payments, claims, EOBs, deposits, period close, fee/estimate calculations, refunds, reversals) and hard non-E2E invariants enforced by repository gates (such as `docs/lifecycles.tsv` transition tables, permission/existence-leak boundaries, audit immutability, and static design rules).

Run the Rust test suites:

```sh
cargo test --workspace
```

Run UI type checks and unit tests:

```sh
cd ui
npm run check
npm run test:unit
```

Run the repository verification gates (parallelized; supports `--no-browser`, `--browser-smoke`, and `--browser-file <file>`):

```sh
node scripts/gate --no-browser --all
node scripts/gate --browser-smoke
```

---

## Contributing

Contributions are welcome! Please read [CONTRIBUTING.md](./CONTRIBUTING.md) before opening a pull request.

## License

Prakari is licensed under the **GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)**. See [LICENSE](./LICENSE) for the full license text.
