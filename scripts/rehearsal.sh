#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "=== Prakari Exit-Package Restore & Concurrent Recovery Rehearsal ==="
echo "[1/2] Exit-package export -> verify-export -> restore -> server boot..."
cargo test --manifest-path api/Cargo.toml --test it \
  exit_package_round_trip_restore_boots_server_with_zero_checksum_or_ar_variance \
  -- --nocapture

echo "[2/2] Concurrent multi-seat load + interrupted request + restart + ADR 0017 upgrade rehearsal..."
cargo test --manifest-path api/Cargo.toml --test it \
  concurrent_workload_interrupted_request_restart_and_upgrade_rehearsal \
  -- --nocapture

echo "=== REHEARSAL PASS: 0 checksum mismatches, 0 cents AR variance, 0 duplicate writes ==="
