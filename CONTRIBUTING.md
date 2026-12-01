# Contributing to Prakari

Thank you for your interest in contributing to Prakari!

## Before You Start

1. Read [CONTEXT.md](./CONTEXT.md) to align on domain terminology (chart stream, chart store, building day vs. practice day, money basis).
2. Read the relevant [Architecture Decision Records](./docs/adr/) before proposing structural changes.
3. Never commit real patient data (PHI) or real practice databases. Use synthetic fixtures or the built-in `--demo` office.

## Running Checks

Before opening a pull request, make sure tests and repository checks pass:

```sh
# Rust workspace tests
cargo test --workspace

# UI typecheck & unit tests
cd ui && npm run check && npm run test:unit && cd ..

# Script, scenario, and lifecycle checks
node --test scripts/*.test.cjs
node scripts/scenarios
node scripts/lifecycles
```

Or run the unified gate script:

```sh
node scripts/gate --no-browser
```

## Licensing & Contributor License Agreement

Prakari's core is licensed under **AGPL-3.0-or-later** ([LICENSE](./LICENSE)).

To keep dual-licensing and long-term stewardship options open for the project, outside contributions require agreeing to a Contributor License Agreement (CLA). By opening a pull request, you confirm that your contribution is your own original work and that you have the right to submit it.

## Security Issues

If you discover a security vulnerability, please do not open a public GitHub issue. Contact the maintainers privately via GitHub Security Advisories on `https://github.com/PrakariPMS/prakari/security/advisories`.
