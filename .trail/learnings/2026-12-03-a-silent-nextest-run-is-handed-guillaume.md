---
title: A silent nextest run is handed over only without failure evidence
author: Guillaume
date: 2026-12-03
branch: ci/shard-followups-2616
cost: { minutes: 0, tokens: 0 }
touches:
  - scripts/ci/run_test_shard.py
  - scripts/ci/test_run_test_shard.py
  - CONTRIBUTING.md
  - ".config/nextest.toml"
---

## Decided
A nextest run that prints nothing for 1200 s after its run header is a stalled runner, not a hung test, and is handed to the recovery runner as `stalled=nextest silent`, but only when the output so far holds no failure evidence. Why it is sound: all four direct-nextest families (non-codegen, cli, web, codegen) now run with `--status-level pass`, so a finished test prints its status line, and a running test prints SLOW at the end of every slow-timeout period until nextest kills it. The longest period in .config/nextest.toml is 600 s (the SimpleXML GMP operator bundle, which runs alone; a few overrides use 180 s and 300 s), so a healthy run cannot be silent for longer than 600 s; the limit is twice that (MAX_SLOW_PERIOD_SECS, SILENCE_LIMIT_SECS in run_test_shard.py) and a test guards the file against a longer period. Failure evidence is a whole nextest status token at the start of a line, with colour and indentation stripped: FAIL, TIMEOUT, LEAK-FAIL, EXECFAIL, ABORT, SIGxxx, FLAKY n/m, optionally behind `TRY n`, followed by the bracketed time, plus a `Cancelling due to` line; a PASS line for a test named test_fail_closed is not evidence. With evidence the run is killed and fails with a line saying why, so the recovery runner cannot retry a real failure into a pass. shard_recovery.py and the workflow take any non-empty stalled value, so no change was needed there. This relaxes the earlier rule "recovery only before the first test starts" (see the learning 2026-12-02-hand-a-shard-to-the-recovery-guillaume.md).

## Tried and ruled out
A silence watchdog on the pdo, curl and eval libtest helpers: libtest prints nothing while a test runs, eval pass 1 does not forward its output at all, and eval compiles run 324 to 430 s on macOS, so silence there is legitimate; eval keeps its own progress watchdog. A silence watchdog on codegen and web without per-test status lines: with the ci profile's status-level = "slow" a healthy shard is silent from the header to the summary (job 143763045139 of run 46958652725: 475 tests, 242 s, no output in between). A fixed 5 x 60 s limit: the ci profile has overrides with 180 s and 300 s periods.

## Watch out
Adding a slow-timeout period longer than 600 s, or a status level that hides SLOW lines, makes the silence limit unsound; test_nextest_periods_stay_within_the_silence_limit fails first. Evidence matching depends on nextest's status-line format (status token, then `[ time]`); recheck it when upgrading cargo-nextest (0.9.140 in the CI image). A stall after a failure fails the shard on purpose; do not widen the hand-over to "any silence".
