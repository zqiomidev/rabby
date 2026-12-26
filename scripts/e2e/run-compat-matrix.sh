#!/usr/bin/env bash
# Lightweight, offline compatibility matrix (docs/10 §3.2 rule 8).
#
# Runs the golden wire fixtures and SDK fake-Core compatibility tests:
#   - previous-minor Core x current SDK (legacy fixture capabilities)
#   - current SDK x legacy v1 wire fixtures (unknown fields/events/error codes)
#   - current Core capability handling is covered by unit tests when core is built
#
# Usage: scripts/e2e/run-compat-matrix.sh

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

cargo test -p dotterm-protocol --test golden_compat -- --nocapture
cargo test -p dotterm-ipc --test lenient_golden -- --nocapture
cargo test -p dotterm-sdk --test integration -- --nocapture

echo "compatibility matrix fixtures passed"
