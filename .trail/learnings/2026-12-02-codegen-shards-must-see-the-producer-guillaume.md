---
title: "Codegen shards must see the producer's PATH or they rebuild cached natives"
author: Guillaume
date: 2026-12-02
branch: ci/shard-native-cache-reuse
cost: { minutes: 1240, tokens: 7383333 }
touches:
  - ".github/actions/cache-codegen-native/action.yml"
  - ".github/workflows/ci-build-host.yml"
  - ".github/workflows/ci.yml"
  - docs/compiling/native-dependencies.md
  - scripts/ci/run_test_shard.py
  - scripts/ci/test_run_test_shard.py
  - ".github/traffic/clones-badge.svg"
  - ".github/traffic/clones.json"
  - benchmark/assets/hot-path-dark.svg
  - benchmark/assets/hot-path-light.svg
---

## Decided
The native artifact directory ends with a toolchain fingerprint that hashes PATH, TMPDIR, TMP and TEMP. The codegen shards run with the forbid-consumer-builds directory ($RUNNER_TEMP/elephc-consumer-bin) on PATH, and the ci-build-host.yml producers did not have it, so every shard rebuilt xml, gmp, openssl, fileinfo, tidy and zip (341 to 530 s per shard) although the five caches reported a hit. The producers now append that directory to GITHUB_PATH (no cargo wrapper) before the cmake step, the five codegen cache keys carry a -v2 marker so old entries built under the old fingerprint are not restored, and run_test_shard.py fails a shard that creates a second fingerprint directory for an artifact identity the restored cache already held. gmp-phpt-corpus in ci.yml shares the linux-x86_64 gmp key, so it moved to -v2 too; the iOS gmp/tidy caches are independent (own cache root, ios targets) and stay.

## Tried and ruled out
Stripping the guard from PATH for the install commands only: the tests recompute the fingerprint with the shard's PATH, so artifacts must exist under that exact PATH. Changing src/native_deps/toolchain.rs to drop PATH from the fingerprint is the maintainers' decision and was left alone.

## Watch out
Any new PATH entry added to a consumer job (an action using GITHUB_PATH) must also be added to the three build-archive jobs, or the new shard check fails with the shard's PATH printed. The macOS producer PATH could not be established from the files (dtolnay/rust-toolchain and install-action run there but not in the shard). Bump the -v2 marker again when the producer environment changes while old cache entries exist.
