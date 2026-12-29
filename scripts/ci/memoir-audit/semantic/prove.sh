#!/usr/bin/env bash
# Keep the syscall boundary out of the proof. Compile the production registry verbatim.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
mkdir -p target
dir=$(mktemp -d "$PWD/target/memoir-proofs.XXXXXXXX")
trap 'rm -rf -- "$dir"' EXIT
sed '/^\/\/\/ Runs one bookkeeping step/,$d' crates/elephc-memoir/src/eval_buffers.rs >"$dir/registry.rs"
echo "use std::convert::TryFrom;" >>"$dir/registry.rs"
sed '/^\/\/!/d' scripts/ci/memoir-audit/semantic/proofs.rs >>"$dir/registry.rs"
cp crates/elephc-memoir/src/runtime_foreign_owner.rs "$dir/"
echo "extern crate core;" >>"$dir/registry.rs"
cd "$dir"
"${KANI:-kani}" registry.rs --output-format terse | tee report
grep -Fq '9 successfully verified harnesses, 0 failures, 9 total.' report
