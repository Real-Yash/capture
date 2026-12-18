#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

# Build if the binary is missing or sources changed (cargo handles incremental builds).
cargo build --quiet

# Default to UI when no args are provided; otherwise forward args to the binary.
if [ "$#" -eq 0 ]; then
  exec ./target/debug/capture-lite ui
else
  exec ./target/debug/capture-lite "$@"
fi
