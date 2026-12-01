# ADR 0014: Crates are layered shallowly; craft-libs is a model, not a platform

- Status: Accepted
- Date: 2026-11-19
- Decider: project owner
- Amended by: [ADR 0019](0019-interchange-bundle-and-external-converters.md) (external converters live in a separate repository; workspace returns to three layers)

## Context

The core is one crate of 66 files; 77 of 86 source files use rusqlite, and `commands.rs`
enumerates every domain's error type. The owner asked for a split in the manner of the Craft
apps' layered workspaces, with craft-libs as the model where Prakari is thin.

## Decision

1. Three crates in three layers: `prakari-rules` (L0, pure), `prakari` (L1, the only crate
   that opens SQLite), and `api` (L2). A crate depends only on strictly lower layers.
   `prakari-complexity` (`tools/complexity`, `scripts/complexity`) is a tool, not a layer: it
   is listed in `TOOLS` in `tests/it/layers.rs`, and no crate may depend on it.
2. `prakari-rules` holds the lifecycle transition tables and `allowed_actions` (ADR 0008),
   `visit_state`, `finding_types` and the coverage arithmetic. It names no rusqlite, tokio
   or axum, reads no file, socket, process or clock. `prakari` re-exports it.
3. `tests/it/layers.rs` enforces 1 by reading the manifests, and the parts of 2 the compiler
   cannot see (see the last consequence); the gate runs it with `cargo test --workspace`.
4. The command runner, permissions and audit stay in `prakari` with the domain. Splitting
   them below the domain requires replacing `CommandError`'s 21 domain variants and is
   deferred.
5. No wasm target: the quick-line parser is TypeScript and the server owns the rules.
6. craft-libs crates are read as models. `craft-atomic` is a dependency pinned to one tag;
   CSV quoting is ported; PDF is built on krilla with `craft-pdf`'s write guards as the
   model when statements need it; the MCP message types are ported when MCP is built.
7. Adapted MIT/Apache code keeps its header and is listed in NOTICE; bundled assets in
   ATTRIBUTION.md. The repository's own licence file is decided by the owner.

## Consequences

- Moving a type keeps its name, so `ui/src/lib/api/types.ts` is unchanged.
- `docs/lifecycles.tsv` rows name files under `crates/rules/src`.
- Build time is about neutral; incremental builds of rules-only changes are faster.
- Workspace `Cargo.toml` and `src/lib.rs` become shared files for parallel agents.
- A path dependency between workspace crates is added in the same commit as its first use,
  because cargo's `unused_dependencies` lint fails the gate on a dependency nothing uses.
- `prakari-rules` is `#![cfg_attr(not(any(test, feature = "ts")), no_std)]` and uses `alloc`. The `ts` feature enables the ts-rs derives on `finding_types`; `prakari` enables it. Because Cargo unifies features across a workspace build, the gate runs `cargo check -p prakari-rules`, where the compiler refuses std, chrono's clock and the print macros. `tests/it/layers.rs` keeps what the compiler cannot see: the dependency allowlist (serde, chrono, ts-rs, default features off, chrono without `clock`); the crate root, read from the lib target's `src_path` in cargo metadata and required to be exactly `crates/rules/src/lib.rs` (a `[lib] path` key in the manifest is refused too), so the token scan reads every file Cargo compiles, must begin with the inner attributes `#![cfg_attr(not(any(test, feature = "ts")), no_std)]` and `#![forbid(unsafe_code)]` outside comments and strings, and declare `extern crate alloc;`; the tokens `std`, `include`, `include_str`, `include_bytes` and `path` anywhere in `crates/rules/src`, so no source comes from outside the scanned tree and no `#[path]` moves a module; and the ts-rs file writers `export`, `export_to`, `export_all` and `export_all_to`. `forbid(unsafe_code)` closes foreign calls such as `extern "C" fn time`, which compile under `no_std`. A function in rules may be named `now`.
- Per [ADR 0019](0019-interchange-bundle-and-external-converters.md), all legacy-PMS converters live outside this repository and exchange data via the versioned interchange bundle (`docs/interchange/v1/`), so `prakari` remains the sole owner of its SQLite schema and command-runner write paths.
