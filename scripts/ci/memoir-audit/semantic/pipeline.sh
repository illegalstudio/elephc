#!/usr/bin/env bash
# Replay saved inputs or exercise a deterministic set of per-commit PHP ownership traces.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
mkdir -p target
dir=$(mktemp -d "$PWD/target/memoir-pipeline.XXXXXXXX")
trap 'rm -r -- "$dir"' EXIT
export MEMOIR_PIPELINE_CORPUS="${MEMOIR_PIPELINE_CORPUS:-$PWD/target/memoir-pipeline-corpus}"
export ELEPHC_RUNTIME_CACHE_DIR="$dir/cache"
rustc --edition 2021 scripts/ci/memoir-audit/semantic/fuzz/pipeline.rs -o "$dir/check"
if ! "$dir/check" "$PWD/target/debug/elephc" "$dir" "$@"; then
    mkdir -p target/memoir-fuzz/failures
    cp "$dir/input" "$dir/trace.php" target/memoir-fuzz/failures/
    exit 1
fi
