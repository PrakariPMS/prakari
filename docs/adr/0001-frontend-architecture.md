# ADR 0001: Frontend architecture: web UI, Rust API, Electron shell

- Status: Accepted
- Date: 2026-11-03
- Decider: project owner
- Amended by: [ADR 0002](0002-office-deployment.md) (which machines run the Rust process, and who opens the document share)

## Context

The rewrite must run on Windows, macOS and Linux. Dental offices run several workstations (front desk, operatories, billing) against one practice database. SQLite allows one writer and must not be shared over a network file system, so exactly one process may own the database file. The hardest screens are the appointment book (multi-provider calendar, drag and drop), dense ledgers and claim grids, the tooth chart, and printed forms (claims, statements, prescriptions, labels). Rendering must be identical across platforms; system webviews differ (WebKit on macOS, Chromium-based WebView2 on Windows, WebKitGTK on Linux).

## Decision

1. **Rust core** (`prakari` crate) stays UI-agnostic. It owns all business logic and is the only code that touches SQLite.
2. **API server**: a thin `api` crate (axum, HTTP + WebSocket) wraps the core. It is the single owner of the SQLite file. Workstations connect over the office LAN; a single-workstation install runs it locally.
3. **Web UI**: a plain web application that talks to the API over HTTP/WebSocket only. No shell-specific APIs in UI code (no Electron `ipcRenderer`, no Node APIs, no Tauri APIs); shell features are reached through a small adapter module so the shell stays replaceable. TypeScript types for API payloads are generated from Rust.
   The web UI uses Svelte 5 + Vite + TypeScript (decided 2026-11-05); Electron is the display shell.
4. **Desktop shell: Electron**, for bundled Chromium (identical rendering on all three platforms) and built-in printing control (`webContents.print` with printer selection and silent printing, `printToPDF`). The Rust API runs as a sidecar process started by the Electron main process. Electron configuration: `contextIsolation: true`, `sandbox: true`, `nodeIntegration: false`, minimal preload exposing only the adapter.
5. **Browser clients** (e.g. operatory tablets) use the same UI in Chrome or Edge against the office API server.
6. **Builds**: each platform's installer is built natively in CI (Windows, macOS, Linux); no cross-compiling installers. End-to-end UI tests run in Chromium.

## Alternatives considered

- **Tauri 2**: smaller installers, lower memory, in-process Rust, stronger default security; rejected for now because it uses system webviews (rendering differs between macOS WebKit and Windows Chromium, WebKitGTK is weakest on Linux) and has limited printer control. Its Chromium (CEF) runtime was alpha (3.0.0-alpha.6, 2026-10-14) at decision time.
- **Slint**: native and fast, but thin ecosystem for data grids and calendars, printing left to us, no browser clients.
- **egui**: weak accessibility, complex forms, text layout and printing.
- **Dioxus**: young; grids and calendars would be built from scratch.

## Consequences

- Larger installers (about 100 MB+) and higher memory use than Tauri; acceptable for office PCs.
- We must ship Electron updates to deliver Chromium security fixes (only the last three Electron majors are supported).
- Two languages (Rust, TypeScript); the API contract is the boundary, enforced by generated types.
- Revisit when Tauri's Chromium runtime is stable: switching shells touches only the shell project (window setup, menus, printing adapter, updater), not the UI or the core.
