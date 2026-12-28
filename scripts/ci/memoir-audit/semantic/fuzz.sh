#!/usr/bin/env bash
# Build the harness separately so product artifacts never contain sanitizer hooks.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
here="$PWD/scripts/ci/memoir-audit/semantic"
export RUSTUP_TOOLCHAIN
RUSTUP_TOOLCHAIN=$(cat "$here/channel")
dir=${MEMOIR_FUZZ_DIR:-$PWD/target/memoir-fuzz}
mkdir -p "$dir"/{corpus,failures}
target=x86_64-unknown-linux-gnu
flags=(-Cpasses=sancov-module -Cllvm-args=-sanitizer-coverage-level=4
       -Cllvm-args=-sanitizer-coverage-inline-8bit-counters -Cllvm-args=-sanitizer-coverage-pc-table
       -Cllvm-args=-sanitizer-coverage-trace-compares -Cpanic=abort -Zsanitizer=address)
RUSTFLAGS="${flags[*]}" cargo build --locked --target "$target" --target-dir "$dir/build" --manifest-path "$here/fuzz/Cargo.toml" --lib
lib="$dir/build/$target/debug"
clang++ -fsanitize=fuzzer,address "$lib/libmemoir_fuzz.a" -ldl -lpthread -lm -o "$dir/drive"
printf '\010\002\003\004\005\006\007' >"$dir/corpus/lifecycle"
if [[ ${1:-} == replay ]]; then
    exec "$dir/drive" -runs=1 "${2:?provide a saved input}"
fi
if [[ ${1:-} == minimize ]]; then
    exec "$dir/drive" -minimize_crash=1 -max_total_time=60 -exact_artifact_path="$dir/failures/minimal" "${2:?provide a saved input}"
fi
exec "$dir/drive" -runs="${1:-10000}" -max_len=256 -timeout=10 -artifact_prefix="$dir/failures/" "$dir/corpus"
