---
title: "difffuzz: verdict classes, exit status and what a review found"
author: Guillaume
date: 2026-12-03
branch: fix/difffuzz-review
touches:
  - tools/difffuzz/README.md
---

## Decided

- Exit status of tools/difffuzz: 0 completed with a verdict and nothing saved; 1 a finding was saved (any class, PHP-INVALID too); 2 usage; 3 nothing could be judged (php or the compiler cannot start, checked once up front and named; output dir unusable; a save failed; every case refused). status.rs owns it and `run(args) -> i32` is tested in-process.
- Classes: MISMATCH, BATCH-ONLY, CRASH, TIMEOUT, STDERR, COMPILER-CRASH, COMPILER-TIMEOUT, REFUSED, PHP-INVALID, plus UNCONFIRMED-<class> in `--min-budget 0` runs (own `unconfirmed` column, never mixed into mismatch/crash). Only an ordinary diagnostic is REFUSED: compile/check return a typed error (CompileError/CheckError) so a panic, signal death or hang can no longer be mistaken for one.
- Output outside the `case N:` framing (leading lines, unterminated tail, repeated case line) is never dropped: on php's side it makes the case PHP-INVALID, on the binary's side it is a difference attributed to the first/last/repeated case and the solo run settles it by comparing the complete stdout byte for byte.
- The binary's exit status is compared with the php run that validated that case (its own run when the batch run failed), never with a failed batch php run.
- Stderr cannot be attributed to a case in a batch, so a group that wrote to stderr is recompiled in halves until one case carries it (STDERR); a stdout difference stays MISMATCH.
- Findings are `<class>-<seed>-<case>[-N]`, created exclusively; every write is checked; a failed save is reported, counted and makes the run exit 3. A suspect that is refused or php-invalid when run alone is saved as BATCH-ONLY with the reason.
- The minimiser accepts a reduction only when its class is the same and php's output shows no `!<Name>Error:` entry or Warning/Deprecated/Notice/Fatal line absent from the original (replaces the four lookup-error prefixes).
- Every child runs in its own process group and the group is killed on timeout or when stdout/stderr passes 16 MiB (killpg declared by hand, no dependency). I/O errors end the run through Shared::fail, the stats lock survives poisoning, scratch dirs are swept at the end.

## Tried and ruled out

- Attributing stderr to the last case of the batch: a solo run of that case is clean, so the finding becomes a false BATCH-ONLY. Halving the group is the honest answer.
- A test that makes `--out` unwritable with chmod: it does not hold when the tests run as root. Exhausting the numeric suffixes of the finding name (100 taken) and putting a file where a directory is needed work for any user.
- Proving the minimiser guard with statements alone: ddmin tries the first chunk first, so the good reduction is found before the bad one; the test needs two declarations in the order that makes the bad candidate come first.
- Showing the output cap failing before the fix: it means letting `yes` write for the whole timeout, which is the defect itself.

## Watch out

- Tests need a real php on PATH and fail without it (testkit::require_php); the compiler is always a fake: shell scripts written by testkit::Fake that imitate `elephc check|build FILE` and write the binary next to the source with the extension removed.
- Verdict logic is only trustworthy with a fake that misbehaves in one precise way; build the fake from Spec fields (php_hook, check, build, bin_pre, bin_post, bin_all) instead of editing scripts by hand.
- `--emit` prints the program before the prescreen dropped refused statements, so it is not what the saved case.php holds; the note says so.
- Ctrl-C leaves `<out>/work` behind (no signal handler); every other end removes it.
- Generation must stay byte-identical across these changes: seeds 1, 4, 9, cases 0..149, each generator and all together, compared before/after with --emit (2700 programs, 0 differences). Do not touch gen/ or prng.rs for verdict work.
- A test machine under load makes the fake-compiler tests slow (20 s for the whole suite) but not flaky; timeouts in tests are 1 s where exercised.
