---
title: Hand a shard to the recovery runner only before its first test starts
author: Guillaume
date: 2026-12-02
branch: ci/shard-stall-recovery
cost: { minutes: 1349, tokens: 7800607 }
touches:
  - ".github/actions/test-shard-attempt/action.yml"
  - ".github/workflows/ci-test-shard.yml"
  - CONTRIBUTING.md
  - scripts/ci/run_test_shard.py
  - scripts/ci/shard_recovery.py
  - scripts/ci/test_run_test_shard.py
  - scripts/ci/test_shard_recovery.py
  - ".github/actions/cache-codegen-native/action.yml"
  - ".github/workflows/ci-build-host.yml"
  - ".github/workflows/ci.yml"
---

## Decided
A shard may be handed to the recovery runner only while no test has started. run_test_shard.py bounds each pre-test command by wall-clock time (archive extraction 300 s, native install 900 s), kills the child's whole process group on expiry, and watches the nextest run for its run header ("Nextest run ID" / "Starting N tests", ANSI stripped) for 300 s. A stall is reported by a `stalled=<step>` line in GITHUB_OUTPUT with exit 0, so the job stays green and the recovery job (which needs primary.result == success) runs. attempt_status turns stalled + success into `retryable-stall`, never `passed`; the verdict accepts it only with a passing recovery, and a stall in the recovery runner is final. After the run header nothing in the script limits or retries anything; nextest's slow-timeout (60 s x 3) covers a hung test.

## Tried and ruled out
Failing the step and relying on the job timeout: the job is cancelled, the recovery job is skipped and a completed run cannot rerun single jobs, so the whole run is rerun (runs 46886387717 and 46675245859 attempt 1, 33 to 39 minutes lost each). Output-silence limits for setup: a cold native build is silent for minutes. Reusing retryable-transfer: the status has to say what happened.

## Watch out
The cause of the two stalls is unknown; this only bounds the cost. The pdo, curl and eval families run their tests through bash helpers and are not watched for the run header (their setup commands are bounded). A hang after the first test started is not covered. macOS answers EPERM for killpg on a group of zombies; terminate() treats it as gone.
