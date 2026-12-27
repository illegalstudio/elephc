#!/usr/bin/env bash
# Execute only the portable owner tests. Never ship instrumented runtime objects.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
export RUSTUP_TOOLCHAIN
RUSTUP_TOOLCHAIN=$(cat scripts/ci/memoir-audit/semantic/channel)
args=(--locked -p elephc-memoir --features runtime --lib runtime_opaque_owner::tests::)
export CARGO_TARGET_DIR="$PWD/target/memoir-dynamic"
cargo miri test "${args[@]}"
RUSTFLAGS=-Zsanitizer=address cargo test --target x86_64-unknown-linux-gnu "${args[@]}"
