#!/usr/bin/env bash
# Builds the elephc static library and runs the Rust host against its generated bindings.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(cd "$HERE/../.." && pwd)"
ELEPHC="${ELEPHC_BIN:-$PROJECT_DIR/target/debug/elephc}"

if [ ! -x "$ELEPHC" ]; then
  echo "==> building elephc"
  (cd "$PROJECT_DIR" && cargo build)
fi

echo "==> compiling auth.php to a native static library"
(cd "$HERE" && "$ELEPHC" build --emit staticlib auth.php)

echo "==> running the Rust host"
(cd "$HERE" && cargo run --quiet)
