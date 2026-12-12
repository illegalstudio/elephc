# difffuzz

A differential fuzzer for elephc. It generates deterministic PHP programs, runs them under real `php`
and as `elephc`-compiled binaries, and reports every difference. It targets silent miscompiles: the compiled
program prints a different value than php, with no error.

It is a standalone Cargo package (not a member of the root workspace) with no third-party dependencies.

## Build

```bash
cargo build --manifest-path tools/difffuzz/Cargo.toml
cargo test  --manifest-path tools/difffuzz/Cargo.toml
```

The package is outside the root workspace, so these commands neither use nor disturb the compiler's build. It needs a
Rust toolchain and, for the tests, `php` 8.5 on PATH.

## Run

```bash
difffuzz --seed 1 --cases 200 --batch 20 --jobs 2 --elephc target/debug/elephc --out /tmp/difffuzz-out --keep-going
```

Run it from the repository root, with the compiler built by `cargo build` there.

| Option | Meaning |
| --- | --- |
| `--seed N` | Run seed (default 1). Everything is a deterministic function of the seed. |
| `--cases K` / `--start I` | Generate cases `I .. I+K` (default 100 from 0). |
| `--batch B` | Cases packed into one compiled program (default 10, at least 1). |
| `--gen a,b` | Only these generators (default: all, round-robin by case index). |
| `--jobs J` | Parallel batches (default 2, at least 1; compiling is heavy). |
| `--timeout S` | Wall clock for one php or binary run (default 60 s). |
| `--compile-timeout S` | Wall clock for one compile (default 900 s). |
| `--out DIR` | Findings and scratch directory (default `$TMPDIR/difffuzz-out`). Keep it outside the repository. |
| `--elephc PATH`, `--php PATH` | Tools (`ELEPHC` env var also sets the compiler; php defaults to `php` on PATH). |
| `--keep-going` | Without it the run stops at the first saved finding. |
| `--min-budget N` | Maximum compile+run probes spent minimising one finding (default 40). `0` is statistics mode: suspects are counted in the `unconfirmed` column (not in `mismatch` or `crash`) and saved as `UNCONFIRMED-<class>` with the batch run's output, with no solo confirmation or minimisation. |
| `--php-check` | Generator debugging: run each case under php only, one after the other (it ignores `--jobs` and `--batch`), and list the ones php rejects. |
| `--case I --emit` | Print the program of case `I` and exit. It takes `--seed` and `--gen`; combining it with `--cases` or `--start` is refused. |
| `--baseline FILE` | Compare the run with a baseline of known differences (see [Baseline](#baseline)). A missing or malformed file exits 2. |
| `--write-baseline FILE` | At the end of the run, write the baseline that describes it (every case that differs, known or new). Works with or without `--baseline`. Not written when the run ended early. |
| `--print-new N` | Needs `--baseline`. At the end of the run, print the saved files of at most `N` new entries (default 0, none); see [Reading a failure in the log](#reading-a-failure-in-the-log). |
| `--print-baseline` | Needs `--write-baseline`. Also print the written file between two marker lines, only when at least one entry is new. |
| `--github-log` | Wrap what `--print-new` and `--print-baseline` print in `::group::` / `::endgroup::` lines. Without it the output holds no GitHub syntax. |

A bad argument names the flag at fault and exits 2: an unknown flag, a missing or non-numeric value, `--jobs 0`,
`--batch 0`, `--emit` with `--cases`/`--start` or without `--case`, a `--start` + `--cases` range that overflows.

## Exit status

| Status | Meaning |
| --- | --- |
| 0 | The run completed, at least one case reached a verdict, nothing was saved. |
| 1 | At least one finding was saved (any class, PHP-INVALID included). With `--baseline`: at least one case is not in the baseline (known and gone entries never count). |
| 2 | Usage or bad argument. |
| 3 | The run could not judge anything: php or the compiler cannot be started (both are checked once before the first batch, the message says which), the output directory cannot be created, a finding could not be saved, or no case reached a verdict (everything was refused or php-invalid). |

`--php-check` exits 0 when php rejects no program, 1 when it rejects some, 3 when php cannot be started. `--emit`
exits 0. A job can therefore tell a clean run (0) from a run where nothing ran (3).

## Baseline

The compiler has differences from php that are known and not yet fixed. A baseline lists them so a run can tell a
known difference from a new one.

- **Identity of a case.** The 64-bit FNV-1a hash (16 hex digits) of the case's program text exactly as
  `difffuzz --seed S --case I [--gen G] --emit` prints it, before the prescreen drops any statement. It depends on the
  text only, so an entry survives as long as the generator writes the same program. The text holds the function name
  `cI`, so an entry is tied to the case index through the text.
- **Key of an entry.** `<class> <hash>`. The class is the one the run assigns before solo confirmation and
  minimisation (the suspect class seen in the batch run, the one `--min-budget 0` saves as `UNCONFIRMED-<class>`),
  lower-case: `mismatch`, `crash`, `timeout`, `stderr`, `compiler-crash`, `compiler-timeout`, plus two classes that
  are not saved findings otherwise: `refused` (the whole case is refused with an ordinary diagnostic, which includes a
  case whose every statement the prescreen dropped) and `php-invalid`. A case whose class changes (a known mismatch
  that now crashes) is a new entry.
- **File format.** Text, one entry per line, sorted: `<class> <hash>  # seed=S case=I gen=G`. Lines starting with `#`
  and blank lines are ignored; only the class and the hash count, the trailing comment is for people. A header comment
  says how the file is regenerated. An unknown class or a malformed line exits 2 naming the file and the line; an empty
  file is a valid empty baseline; a missing file exits 2 naming the path.
- **`known`, `new`, `gone`.** With `--baseline FILE` every case whose key is in the file is *known*: it is counted in
  the `known` column of the summary table, is not saved, and no solo compile or minimisation is spent on it. A case
  that differs and whose key is not in the file is *new*: it goes through the normal path (confirmation and
  minimisation under `--min-budget`, saved as a finding). A new `refused` case is saved as
  `<out>/refused-<seed>-<case>/` with `case.php` and the compiler's first diagnostic in `elephc.out`; a new
  `php-invalid` case is saved as without a baseline. A baseline entry that no case of the run produced is *gone*: the
  difference was fixed or the generator changed. Gone entries are listed and never fail the run.
- **Summary.** With `--baseline` the table gets a last `known` column (the `total` row still starts with `total`), and
  the summary ends with `baseline: N new, M known, K gone`, one `NEW <class> <hash> seed=.. case=.. gen=.. -> <where
  saved>` line per new entry and one `GONE <class> <hash>  # ...` line per gone entry. Gone entries are not computed
  when the run ended early (a finding without `--keep-going`, an I/O error).
- **`--write-baseline FILE`** writes, at the end of a complete run, the baseline describing it: every case that
  differs, known and new, by the key above. To update a baseline, run the same command line as the one that uses it
  with `--write-baseline` and replace the file.

## CI

The job "Differential fuzzer (tests and known-difference gate)" in `.github/workflows/ci.yml` (job id `difffuzz`,
linux-x86_64, php 8.5 reference image) builds the tool, runs its tests and `difffuzz --php-check --seed 9 --cases 600`.
It then runs the gate against the compiler the run built:

```bash
difffuzz --seed 9 --cases 200 --batch 10 --jobs 4 --keep-going --baseline tools/difffuzz/baseline/linux-x86_64.txt \
  --write-baseline "$RUNNER_TEMP/difffuzz-out/baseline.proposed" --print-new 10 --print-baseline --github-log \
  --elephc target/debug/elephc --out "$RUNNER_TEMP/difffuzz-out"
```

- **Status 0** passes: every difference is in the baseline. Entries that are gone are printed as a `::notice::` so the
  author of a fix sees which lines can be removed from the baseline.
- **Status 1** fails: the change introduces a difference from php that is not in the baseline. The job fails with an
  `::error::` line that points at the log. Fix the difference; or, when it is not caused by the change (a generator
  change, a new case), copy the proposed baseline from the log into `tools/difffuzz/baseline/linux-x86_64.txt`.
- **Status 2 and 3** fail as for any run.

The step passes `--print-new 10 --print-baseline --github-log`, so the job log is enough on its own. This repository's
artifact retention workflow deletes the artifacts of a completed pull-request run within minutes, so the
`difffuzz-findings` artifact (the same files plus `baseline.proposed`, and `summary.txt`) is only available while the
run is in progress; the log is the source.

### Reading a failure in the log

After the summary the step prints, in this order:

1. One log group per new entry, titled `difffuzz new finding: <class> <hash> seed=S case=I gen=G`, for at most 10 entries
   (`--print-new 10`, in the order of the `NEW` lines). Each holds the saved files under a one-line label:
   `--- case.php ---`, `--- php.out ---`, `--- elephc.out ---`, `--- note.txt ---`. For a `refused` entry `case.php` is
   the program and `elephc.out` the compiler's diagnostic. Each file is capped at 200 lines and 16 KiB; a line
   `[cut: showing X of Y lines and A of B bytes]` says how much was left out (the artifact holds the whole file while the
   run lasts). When more than 10 entries are new, a line says how many were not printed; all of them are in the `NEW`
   lines of the summary. A content line that starts with `::` or `##[` is indented by one space so the log does not
   run it as a workflow command.
2. When at least one entry is new, the group `difffuzz proposed baseline`: the file `--write-baseline` wrote, between
   the lines `----- BEGIN difffuzz baseline -----` and `----- END difffuzz baseline -----`. Copy the lines between them
   (the header comment lines may be kept or dropped, `--baseline` ignores comments) into
   `tools/difffuzz/baseline/linux-x86_64.txt`. Nothing is printed when nothing is new: gone entries are listed in the
   `::notice::` and in the `GONE` lines.

The baseline is per platform: the program text is the same everywhere, but the compiler differs, so only
`linux-x86_64.txt` exists, produced from that job's log. Do not put results from another platform in it. The
tool is built before the artifact restore steps because those install the consumer build guard.

## Reproduce a report

Every finding is saved as `<out>/<class>-<seed>-<case>/` (for example `mismatch-7-42`, `batch-only-7-42`,
`compiler-crash-7-42`; a numeric suffix is added when the name exists, so findings never overwrite each other)
with `case.php`, `php.out`, `elephc.out` and
`note.txt`. `case.php` is the program both sides ran. For a confirmed finding it is the case alone, minimised (one case,
labelled `case N:`); for BATCH-ONLY and UNCONFIRMED findings it is the whole batch program. `note.txt` says which,
and gives the commands that reproduce what was saved:

```bash
php case.php; php case.php x y
elephc build case.php && ./case; ./case x y
```

`$n` is `$argc`, so the run with two extra arguments flips every `($n > 2 ? a : b)`.

`note.txt` also gives the command that regenerates the original program as the generator wrote it:

```bash
difffuzz --seed 7 --case 42 [--gen callables] --emit > original.php
```

`--emit` prints the program before the prescreen dropped the statements elephc refuses, so for a case that lost
statements (the note says how many) the emitted program may be refused or differ from `case.php`. Pass the same
`--gen` as in the original run, because the generator of case `I` depends on the enabled list.

## How programs are built

Each case is a PHP function `cI(int $n)`; a batch calls them in turn inside `try/catch (Throwable)` and prints
one line `case I: <dump>`. `d()` prints `gettype=var_export;` for a value and `e()` prints `!Class:message;` for an
exception. The oracle is php: a case whose php run warns, errors or is incomplete is PHP-INVALID (a generator bug).
Each program is run twice (`$argc` is 1, then 3) so opaque branches take both directions.

## Classification

| Class | Meaning |
| --- | --- |
| identical | same case line in both variants, nothing printed outside the `case N:` framing, same exit status, empty stderr |
| MISMATCH | different line, or output outside the framing (before the first case line, after the last newline, a repeated case line), confirmed by compiling the case alone and comparing its complete stdout byte for byte |
| BATCH-ONLY | differs inside the batch but not alone: cross-case state or whole-program inference (a finding). Also a suspect that cannot be run alone because it is refused or php-invalid there; the note gives the reason |
| `UNCONFIRMED-<class>` | `--min-budget 0` only: a suspect seen in the batch run, saved with that run's outputs, counted in the `unconfirmed` column |
| CRASH | the binary died on a signal, exited with a status different from php's, stopped printing without a timeout, or was killed for printing more than the output cap |
| TIMEOUT | the binary exceeded `--timeout` (also when every case line was already printed) |
| STDERR | the binary wrote to stderr while its stdout and exit status equal php's (php's stderr must be empty). A group that writes to stderr is narrowed down until the case that wrote it is alone; a stdout difference stays MISMATCH |
| COMPILER-CRASH | `elephc build` or `elephc build --check` panicked or died on a signal (a finding, saved with the compiler's output) |
| COMPILER-TIMEOUT | the compiler exceeded `--compile-timeout` (a finding, saved with the compiler's output, not minimised) |
| REFUSED | elephc rejected it with an ordinary diagnostic; the first diagnostic is counted in the histogram, not a miscompile |
| PHP-INVALID | php warned or failed: fix the generator (the case is saved as `<out>/php-invalid-<seed>-<case>.php`, suffixed when it exists) |

A refused batch is bisected until each refusing case is isolated, so one unsupported construct only costs
its own case. A batch that dies is attributed to the first case with no complete line; that case is re-run
alone and the cases after it are re-run as a new batch. Confirmed mismatches and crashes are minimised with
statement-level delta debugging (statements first, then declarations) under the probe budget. A reduced program is
accepted only when it shows the same class of difference as the original and php's output for it contains no
error the original php output did not contain: no caught `!<Name>Error:<message>` entry (`Error`, `TypeError`,
`ArgumentCountError`, `ValueError`...) and no `Warning:`, `Deprecated:`, `Notice:` or `Fatal error:` line that is
absent from the original. A reduction that lost a declaration, or whose argument count or property state changed,
differs for another reason and is rejected.

## What is saved where

| What | Where |
| --- | --- |
| A finding | `<out>/<class>-<seed>-<case>[-N]/` with `case.php`, `php.out`, `elephc.out`, `note.txt` |
| A php-invalid case | `<out>/php-invalid-<seed>-<case>[-N].php` |
| Scratch files | `<out>/work/<pid>-<n>/`, removed at the end of the run |

A save that fails is reported on stderr and in the summary, is never listed as saved, and makes the run exit 3.

## Limits

- Only stdout, stderr and the exit status of the two implementations are compared; nothing else a program does
  (files, signals sent, timing) is observed.
- Each stream a child writes is capped at 16 MiB (`OUTPUT_CAP` in `runner.rs`); a child past the cap has its
  process group killed, and saved outputs show at most 64 KiB of each stream.
- A timeout, or the cap, kills the child's whole process group (the compiler's `as` and `ld` included).
- Ctrl-C and kill signals are not handled: a run stopped that way leaves `<out>/work` behind. Normal ends and I/O
  error ends remove it.
- A group of cases that writes to stderr is recompiled in halves to find the case that wrote it, which costs
  extra compiles when stderr is common.
- The gate uses a fixed seed, so it is a regression net over the same 200 programs, not a search: it finds a new
  difference only in those programs. Other seeds find new differences but are not gated.
- Statement-level refusals (the prescreen dropping a statement elephc refuses) are not keyed: a case that runs
  after losing statements is judged on what remains, and only a whole-case refusal is a `refused` entry.
- A generator change shifts the hashes of the programs it touches; every such case is then new, and the gone entries
  list the old ones. Replace the baseline with the proposed file (printed in the log) in the same change.
- A BATCH-ONLY difference depends on which cases share a batch, so the gate's `--batch 10` is part of the baseline.
- The tests need a real `php` on PATH (php 8.5 in CI) and fail without it; they never need the real compiler.

## Add a generator

1. Create `src/gen/<name>.rs` with a `//!` preamble and `pub fn generate(ctx: &mut Ctx)`.
2. Inside, emit top-level declarations with `ctx.decl(..)` and statements with `ctx.emit(..)` / `ctx.dump(expr)`.
   Prefix every declared name with `ctx.p` (for example `format!("{}_f", ctx.p)`) so batches never collide.
   Build typed expressions with `ctx.expr(Ty::Int, depth)`; use `ctx.opaque(a, b)` to hide a choice behind `$n`.
   Wrap statements that may throw as `try { d(..); } catch (Throwable $e) { e($e); }`.
3. Register it in `GENERATORS` in `src/gen/mod.rs` (and add `pub mod <name>;`).
4. Check php-validity with `difffuzz --php-check --gen <name> --cases 500`, then measure the refusal rate with a real run.

Emit mostly flat statements: the minimiser deletes whole statements.
