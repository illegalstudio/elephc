---
title: Corrections to the PR 2605 learnings on native reuse and shard stalls
author: Guillaume
date: 2026-12-03
branch: ci/shard-followups-2616
cost: { minutes: 0, tokens: 0 }
touches:
  - CONTRIBUTING.md
  - ".github/workflows/ci-build-host.yml"
  - scripts/ci/run_test_shard.py
  - ".github/workflows/ci.yml"
---

## Decided
This note corrects three learnings of PR 2605 (checked against `git show --stat` of 94ab1b0598, 8e69675c17, 20592a8707 and ce0a8f8cc1). It does not replace them; read them with these corrections.

Corrects `2026-12-02-codegen-shards-must-see-the-producer-guillaume.md`:
- It says the five codegen cache keys carry a -v2 marker. The change of 94ab1b0598 moved six (libxml2, libtidy, libzip, gmp, openssl-crypto, libsodium) in the producers and in cache-codegen-native, and also the gmp and libsodium keys of the gmp-phpt-corpus and sodium-corpus jobs of ci.yml. The libzip key was then renamed to -v3 by 8e69675c17 (the -v2 entry held the libzip chain under a fingerprint no shard computes), so libzip is `libzip-native-v3-...` in the three producers and in cache-codegen-native; the other five stay -v2. Bump the marker of a package again whenever the producer's environment changes while old entries exist.
- Its `touches` lists four files 94ab1b0598 did not change (.github/traffic/clones-badge.svg, .github/traffic/clones.json, benchmark/assets/hot-path-dark.svg, benchmark/assets/hot-path-light.svg); the files it changed are cache-codegen-native/action.yml, ci-build-host.yml, ci.yml, docs/compiling/native-dependencies.md, run_test_shard.py and test_run_test_shard.py.
- "Decided" says the producers append the guard directory "before the cmake step", which reads as if the cmake step contributed to PATH (the commit message of 94ab1b0598 even orders PATH as cmake, guard directory, rest). It does not: CI finds the pinned CMake through ELEPHC_CMAKE (src/native_deps/recipes/libzip.rs) and the "Ensure cmake" steps no longer write PATH to GITHUB_ENV (that line never reached the effective PATH of a container step; the runner's `env:` header for a step lists the GITHUB_ENV value, which is why it looked effective, while the echoed PATH has no CMake directory). docs/compiling/native-dependencies.md now says so.
- gmp-phpt-corpus was suspected of rebuilding the restored GMP package. It does not: "Materialize managed GMP" takes 0.5 to 1.2 s in runs 46907970721, 46916339402 and 46958652725 (same guard directory in front of the same image PATH as the producer). scripts/ci/check_native_reuse.py now makes the job fail if that ever stops being true.

Corrects `2026-12-02-a-macos-shard-needs-the-producer-guillaume.md`: its `touches` lists seven files 20592a8707 did not change (.github/actions/cache-codegen-native/action.yml, .github/workflows/ci.yml, docs/compiling/native-dependencies.md, scripts/ci/test_run_test_shard.py, .github/traffic/clones-badge.svg, .github/traffic/clones.json, benchmark/assets/hot-path-dark.svg). It changed test-shard-attempt/action.yml, ci-build-host.yml and scripts/ci/run_test_shard.py. The producer comments of the two Linux build-archive jobs repeated the macOS sentence that the install-action directory is already on PATH; those jobs run no taiki-e/install-action (nextest is in /usr/local/cargo/bin of the CI image), so their comments now say what is true.

Corrects `2026-12-02-hand-a-shard-to-the-recovery-guillaume.md`:
- Its `touches` lists three files ce0a8f8cc1 did not change (.github/actions/cache-codegen-native/action.yml, .github/workflows/ci-build-host.yml, .github/workflows/ci.yml).
- "The pdo, curl and eval families ... are not watched for the run header" is no longer true. Those helpers never start nextest first (pdo execs libtest, curl pipes it through tee, eval runs libtest in a background pass whose output goes to a log and uses nextest only for its pass 2), so there is no nextest header to wait for. run_test_shard.py now watches them for libtest's `running N tests` line, or for the line the eval helper prints itself, for 300 s, and reports `stalled=<family> test startup`.
- "nextest's slow-timeout (60 s x 3) covers a hung test" holds for the default only. .config/nextest.toml gives some tests 4 to 25 periods of 60 s (the five catalog-sized SimpleXML probes get 25, 25 minutes), and the `ci` profile has `status-level = "slow"`, so a passing test prints nothing there unless the run passes `--status-level pass` (run_test_shard.py does so for the non-codegen and cli families only).
- CONTRIBUTING.md described recovery as transfer-only in one paragraph and as also covering retryable-stall in another; both now say both.

## Tried and ruled out
Editing the three existing learnings: they are append-only records, so the corrections live here and name what they correct.

## Watch out
A trail `touches` list is not proof a commit changed the file: check `git show --stat` before trusting one. The runner's step `env:` header shows GITHUB_ENV values, not the PATH the step runs with; print PATH from inside the step to know the effective value.
