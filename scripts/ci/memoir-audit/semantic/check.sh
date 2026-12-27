#!/usr/bin/env bash
# Keep compiler-private dependencies out of the product and stable audit.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
here="$PWD/scripts/ci/memoir-audit/semantic"
export RUSTUP_TOOLCHAIN LD_LIBRARY_PATH
RUSTUP_TOOLCHAIN="$(cat "$here/channel")"
LD_LIBRARY_PATH="$(rustc --print sysroot)/lib:${LD_LIBRARY_PATH:-}"
export MEMOIR_DRIVER="$here/target/release/memoir-semantic"
unset RUSTC_WORKSPACE_WRAPPER RUSTC_WRAPPER
cargo build --locked --release --manifest-path "$here/Cargo.toml" --target-dir "$here/target"
bash "$here/tests.sh"
export RUSTC_WORKSPACE_WRAPPER="$here/wrapper.sh"
export CARGO_TARGET_DIR="$PWD/target/memoir-semantic"
# Cargo fingerprints the wrapper path, not its contents. Invalidate only
# these packages in the dedicated cache and require a fresh callback per crate.
packages=(-p elephc -p elephc-magician -p elephc-memoir)
cargo clean "${packages[@]}"
log=$(mktemp "$here/target/audit.XXXXXXXX")
trap 'rm -f -- "$log"' EXIT
cargo check --locked --lib "${packages[@]}" 2>&1 | tee "$log"
for crate in elephc elephc_magician elephc_memoir; do
    grep -Eq "^memoir-semantic $crate: [1-9][0-9]* resolved paths," "$log" || exit 1
done
for crate in elephc_magician elephc_memoir; do
    grep -Eq "^memoir-semantic $crate: .* [1-9][0-9]* MIR bodies" "$log" || exit 1
done
# Exercise the other Magician surface with Memoir in runtime-only mode.
cargo check --locked --lib -p elephc-magician --features curl 2>&1 | tee "$log"
grep -Eq '^memoir-semantic elephc_magician: [1-9][0-9]* resolved paths, [1-9][0-9]* MIR bodies' "$log"
