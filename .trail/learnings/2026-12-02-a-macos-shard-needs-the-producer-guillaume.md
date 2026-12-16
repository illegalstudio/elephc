---
title: "A macOS shard needs the producer's install-action PATH entry"
author: Guillaume
date: 2026-12-02
branch: ci/shard-native-cache-reuse
cost: { minutes: 1383, tokens: 8115673 }
touches:
  - ".github/actions/test-shard-attempt/action.yml"
  - ".github/workflows/ci-build-host.yml"
  - scripts/ci/run_test_shard.py
  - ".github/actions/cache-codegen-native/action.yml"
  - ".github/workflows/ci.yml"
  - docs/compiling/native-dependencies.md
  - scripts/ci/test_run_test_shard.py
  - ".github/traffic/clones-badge.svg"
  - ".github/traffic/clones.json"
  - benchmark/assets/hot-path-dark.svg
---

## Decided
On macOS the producer installs cargo-nextest with taiki-e/install-action, which publishes $HOME/.install-action/bin through GITHUB_PATH; the shards take cargo-nextest from the archive and have no such step. The fingerprint hashes PATH, so all ten macOS packages were rebuilt in every shard (PR 2605 run 46916339402, producer job 143585886446, shard job 143613551701). The shard action now publishes the same directory on macOS codegen shards, in a step placed BEFORE forbid-consumer-builds: the runner puts later GITHUB_PATH additions in front, and the producer's order (from its log) is guard directory, install-action directory, rest. The producer and the existing macOS caches stay as they are, so no cache key changes.

## Tried and ruled out
Stripping the directory in the producer: the runner re-prepends GITHUB_PATH entries at every step, so it would have to be done inside each materialize step, and the saved caches would need new keys. Changing what the compiler fingerprints is not a CI change. Linux needs nothing: the container image has nextest preinstalled, so the producer has no such directory.

## Watch out
Any producer step that publishes a PATH directory (install actions, setup actions) must be mirrored in test-shard-attempt, in the right order, or the reuse check in run_test_shard.py fails the shard and prints both PATHs (the producer's from the "Show the native fingerprint environment" step). The directory does not exist on a shard runner; only its text matters.
