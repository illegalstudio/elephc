#!/usr/bin/env bash
# Keep compiler-private dependencies out of the product and stable audit.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
here="$PWD/scripts/ci/memoir-audit/semantic"
export RUSTUP_TOOLCHAIN LD_LIBRARY_PATH
RUSTUP_TOOLCHAIN="$(cat "$here/channel")"
LD_LIBRARY_PATH="$(rustc --print sysroot)/lib:${LD_LIBRARY_PATH:-}"
export MEMOIR_DRIVER="$here/target/release/memoir-semantic"
unset MEMOIR_BRIDGES RUSTC_WORKSPACE_WRAPPER RUSTC_WRAPPER MEMOIR_REPORT MEMOIR_PROVIDER
command -v z3 >/dev/null || { echo "Install Z3 for symbolic bounds checks" >&2; exit 1; }
cargo build --locked --release --manifest-path "$here/Cargo.toml" --target-dir "$here/target"
bash "$here/tests.sh"
export RUSTC_WORKSPACE_WRAPPER="$here/wrapper.sh"
export CARGO_TARGET_DIR="$PWD/target/memoir-semantic"
# Cargo fingerprints the wrapper path, not its contents. Invalidate only
# these packages in the dedicated cache and require a fresh callback per crate.
mapfile -t catalog < <(sed -nE 's/^[[:space:]]*crate_name: "(elephc-[^"]+)",.*/\1/p' src/linker/bridges.rs)
packages=(-p elephc -p elephc-memoir)
for bridge in "${catalog[@]}"; do packages+=(-p "$bridge"); done
export MEMOIR_BRIDGES="${catalog[*]//-/_}"
# Reject stale providers, including the last row of a removed bridge.
while IFS= read -r bridge; do
    [[ " $MEMOIR_BRIDGES " == *" $bridge "* ]] || { echo "Stale bridge $bridge" >&2; exit 1; }
done < <(cut -f1 "$here/bridges.tsv" | LC_ALL=C sort -u)
cargo clean "${packages[@]}"
log=$(mktemp "$here/target/audit.XXXXXXXX")
trap 'rm -f -- "$log" "$log.curl"' EXIT
MEMOIR_REPORT=default cargo check --locked --lib "${packages[@]}" 2>&1 | tee "$log"
for bridge in "${catalog[@]}"; do
    [[ "$bridge" == elephc-magician ]] && continue
    grep -Eq "^memoir-retirements ${bridge//-/_} [1-9][0-9]* bodies" "$log" || exit 1
    grep -q "^memoir-bridge ${bridge//-/_} " "$log" || exit 1
done
for crate in elephc_crypto elephc_pcntl elephc_curl; do
    grep -q "^memoir-provider $crate " "$log" || exit 1
done
for crate in elephc elephc_magician elephc_memoir; do
    grep -Eq "^memoir-semantic $crate: [1-9][0-9]* resolved paths," "$log" || exit 1
done
for crate in elephc_magician elephc_memoir; do
    grep -Eq "^memoir-semantic $crate: .* [1-9][0-9]* MIR bodies" "$log" || exit 1
done
# Exercise the other Magician surface with Memoir in runtime-only mode.
MEMOIR_REPORT=curl cargo check --locked --lib -p elephc-magician --features curl 2>&1 | tee "$log.curl"
grep -Eq '^memoir-semantic elephc_magician: [1-9][0-9]* resolved paths, [1-9][0-9]* MIR bodies' "$log.curl"
# Prevent stale exceptions from masking future regressions at a reused location.
while IFS= read -r row || [[ -n "$row" ]]; do
    [[ -z "$row" || "$row" == '#'* ]] && continue
    key=${row%$'\t'*}
    if ! grep -Fxq -- $'memoir-gap\t'"$key" "$log" "$log.curl"; then
        echo "Stale Memoir exception: $key" >&2
        exit 1
    fi
done < "$here/unknown.tsv"
