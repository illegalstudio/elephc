# Benchmarks

All benchmark fixtures, runners, saved CI histories, and reports live here.
The process suites use one runner and the same versioned JSON format:

| Suite | Workload | Variants |
|---|---|---|
| `native` | Integer sum, array reads, string concatenation, substring counting | elephc, PHP, PHP+JIT, equivalent C (`-O2`) |
| `magician` | Literal/dynamic eval, arithmetic, arrays, builtins, callables, includes | elephc native/eval, PHP native/eval |
| `hot-path` | Equivalent position updates through different storage | elephc buffer, indexed array, associative array |

## Running

```bash
python3 benchmark/run.py --list
python3 benchmark/run.py --suite all
python3 benchmark/run.py --suite native --case sum_loop --iterations 7 --warmup 2
python3 benchmark/run.py --case magician/arithmetic_loop --json results.json --markdown results.md
```

The runner asks Cargo to refresh the release compiler before measuring, even if
the binary already exists. `--no-build` reuses a compiler built immediately
beforehand, as CI does. `--compiler PATH` selects an explicitly managed compiler
without building. Neither mode rewrites the selected compiler.

`--require-baselines` fails before building if PHP or a C compiler needed by the
selected cases is missing, or if PHP cannot run with its JIT on. CI enables this
flag and explicitly installs PHP 8.5 without coverage drivers. Local runs can
still skip unavailable comparison tools.

PHP, elephc, and C are measured again in every CI run. Each case gets one warmup
and three measured executions in CI; PHP results are not cached between runs.

Each fixture is copied to a temporary directory, each native variant is compiled
once, and only repeated process execution is timed. Process wall is measured from
just before spawn to the child's `wait4` return (parent-side thread setup is
included); post-reap pipe draining and report work are excluded. Every warmup and
measured execution must produce
`expected.txt` exactly. Temporary sources and binaries are removed on success and
failure. Use `--timeout SECONDS` to bound individual compilation/execution
commands (default: 120 seconds).

Missing PHP or C tools appear as skipped baselines, never zero times. The
compiler, Rust, C, PHP version and mode, runner, architecture, iterations,
warmup, and fixture hash are recorded with available raw samples. A result's
commit identifies the measured source, not the later statistics publication
commit.

### PHP configuration

PHP baselines run with OPcache and the tracing JIT, the configuration PHP is
deployed with for speed. Every PHP execution receives these flags, which
override the host `php.ini`:

```bash
php -d opcache.enable=1 -d opcache.enable_cli=1 -d opcache.jit=tracing \
  -d opcache.jit_buffer_size=128M -d opcache.file_update_protection=0
```

Both JIT settings are needed: PHP 8.4 and later default to `opcache.jit=disable`,
and earlier versions default to a zero JIT buffer. By default OPcache also
refuses to cache a script modified in the last two seconds, so a freshly written
fixture would run in the interpreter without any warning. Some setups turn the JIT off
without an error, for example when Xdebug is loaded. The runner therefore asks
`opcache_get_status()` with the same flags before measuring. If the JIT is not
on, the PHP variants are skipped with the reason, and `--require-baselines`
fails. A PHP time is never recorded under the wrong mode.

The CLI cannot share OPcache memory between processes. Each PHP execution
therefore compiles the script and warms the JIT inside its measured process
time, like PHP startup itself.

### Performance gate

`benchmark/gate.py` turns a recorded run into a non-regression test. It checks
Elephc's CPU medians against PHP+JIT (10% tolerance by default), against C (a
regression bound, 200% by default), and against the recent recorded history for
the same suite (a 2x wall-time trend bound against the median of the last five
points, each read at its fastest sample so shared-runner noise does not fail the
gate). The benchmark job runs it on `main`
after every benchmark, and a Pull Request can run the same suite and gate with
the `ci:benchmark` label:

```bash
python3 benchmark/gate.py benchmark-results/results.json --suite native \
  --require-c --history benchmark/data/native.json \
  --history benchmark/data/hot-path.json
```

The history files are the published per-day points; the gate compares only
Elephc variants, never the moving PHP/C baselines.

Samples recorded before this configuration ran with `opcache.enable_cli=0` and
`opcache.jit=0`. Their environment says `php_mode: CLI; OPcache/JIT disabled`.
The reports start a new line where the mode changes, and the SVG header names
the mode of the latest sample.

The hot-path variants include initialization and final checksum computation in
their process time. They replace the former combined in-process stopwatch and
have no historical series until the first CI run using this harness.

## FrankenPHP comparison

The optional comparison scripts run the same `native` fixtures against
FrankenPHP's embedded PHP through `frankenphp php-cli`. They do not change the
default CI variants. Download the latest security release (v1.13.5 at the time of
writing) and verify its SHA-256 against the release asset digest:

```bash
gh release download v1.13.5 -R php/frankenphp \
  -p frankenphp-linux-aarch64-gnu -D /tmp/frankenphp
sha256sum /tmp/frankenphp/frankenphp-linux-aarch64-gnu
```

Compare end-to-end process wall time (startup included) with Elephc, PHP, PHP+JIT,
FrankenPHP and FrankenPHP+JIT:

```bash
python3 benchmark/frankenphp_compare.py \
  --compiler target/release/elephc \
  --frankenphp /tmp/frankenphp/frankenphp-linux-aarch64-gnu \
  --iterations 5 --warmup 2 --json /tmp/frankenphp-wall.json
```

Because FrankenPHP's CLI binary pays a large fixed startup cost, use the body
comparison for runtime claims. It injects a top-level `hrtime(true)` start and a
body-time marker directly into each fixture, so Elephc's stored-map lowering and
the original `$argc` shape are preserved:

```bash
python3 benchmark/frankenphp_body.py \
  --compiler target/release/elephc \
  --frankenphp /tmp/frankenphp/frankenphp-linux-aarch64-gnu \
  --iterations 5 --warmup 2 --json /tmp/frankenphp-body.json
```

The regular `benchmark/run.py` Markdown report also renders CPU and peak-RSS
tables for every suite from the same rusage fields.

Both tools also report each child's user+system CPU time and peak resident set
size from `wait4` rusage, with efficiency ratios against FrankenPHP and
FrankenPHP+JIT. Pass `--require-ahead` to make every selected case a gate:
the command exits non-zero unless Elephc beats both FrankenPHP variants on time,
CPU and peak RSS. The gate is strict by default and is meant for local
certification runs, not CI; pass `--gate-tolerance 0.05` on a noisy machine to
allow a five-percent shortfall per metric while still reporting the raw ratios.
The JSON records keep every raw sample under `cpu_samples_ms`/`rss_samples_kb`,
so a higher ratio always means Elephc used less CPU or less peak RAM for the same
fixture.

Both tools pin OPcache/JIT explicitly: the plain FrankenPHP variant uses an
`opcache.enable_cli=0`/`opcache.jit=0` `PHPRC`, and the `-jit` variant uses the
same tracing-JIT settings as the PHP+JIT baseline. Missing FrankenPHP is reported
as a skipped variant, never as a zero time.

## Reports and dashboard

Native medians and recent trends:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/native-dark.svg">
  <img src="assets/native-light.svg" alt="Native benchmark medians and trends">
</picture>

<details>
<summary>Magician native/eval measurements</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/magician-dark.svg">
  <img src="assets/magician-light.svg" alt="Magician eval medians and native/eval ratios">
</picture>

</details>

<details>
<summary>Buffer and array storage measurements</summary>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/hot-path-dark.svg">
  <img src="assets/hot-path-light.svg" alt="Buffer and array storage benchmark medians">
</picture>

</details>

```bash
python3 benchmark/dashboard.py
python3 benchmark/dashboard.py --port 9000 --no-open
python3 benchmark/report.py
```

The dashboard runs on localhost and works offline, without CDN dependencies.
Choose a suite, time window, or absolute/relative metric; hover a point for its
commit and measured environment. SVG reports are deterministic and work directly
in GitHub README files, with light/dark variants. The root README embeds the
native report and links here for the other suites.

## CI and saved history

The existing `Benchmark Suite` job runs on pushes to `main`, using the release
compiler on `macos-15`, three measured executions and one warmup. It uploads one
`benchmark-results` artifact containing `results.json` and `results.md` for all
three suites. PRs run focused tooling tests and the normal fixture correctness
tests; they do not append performance samples to the product history.

Historical native and Magician artifacts have no PHP timings because the old
macOS job did not install PHP. Those values cannot be recovered by fetching the
old artifacts again. New CI runs measure the PHP baseline in each run with the
[PHP configuration](#php-configuration) above and record its version and mode.

The first available PHP measurement also supplies a reference for earlier points
that lack PHP timings. Reports use this reference to fill historical gaps. The
raw `median_ms` remains null; a separate `reference` records the value, PHP
version/environment, fixture hash, source commit/run, and measurement timestamp.
It is an estimate for historical comparisons, not a PHP execution from that
date. The dashboard draws reference segments with a dashed line and shows their
origin on hover. Known platform or fixture mismatches are never backfilled. Unknown legacy
metadata can use the first available reference. Existing PHP measurements and
references are preserved; each new CI run adds its own freshly measured PHP data.

Before artifact retention deletes a main benchmark artifact, it validates the
source run, commit, suite measurements and metadata, then saves its JSON records
under `benchmark-results/<artifact-id>.json` on the
`ci/development-artifact-ledger` branch. A failed save leaves the artifact intact.
These small data files are Git history, not Actions artifacts or releases.

The existing nightly `Repository Stats` workflow reads those durable records and
any still-available benchmark artifacts, merges them into
`data/{native,magician,hot-path}.json`, regenerates
`assets/*.svg`, and publishes them together with repository statistics. It uses
the existing Illegal Bot installation identity for a `[skip ci]` commit. Artifact
reads use an Actions-read workflow token. Publication uses an isolated checkout
of current `main`; concurrent updates trigger another merge and normal push,
without changing the source checkout or force-pushing.

Each suite keeps the latest sample per **UTC artifact-upload day and platform**.
A newer run can replace the existing sample for that day. Older dates remain
saved after artifact expiry. Selection happens after reading each artifact's
suite and platform. `data/imports.json` checkpoints sample metadata for each
artifact and the exact durable Git blob, so unchanged or superseded artifacts and legacy archives lacking
newer suites are not downloaded again every night. Fetch failures or malformed
saved results fail the refresh before replacing any history.

Manual refresh:

```bash
python3 benchmark/fetch.py
python3 benchmark/report.py
```

`fetch.py` imports both the original native/Magician artifact formats and the
new shared format. It filters artifacts by name, branch, expiry, and repository
origin. Use `--repo owner/repo` explicitly when needed. A different branch or
`--all-runs` sampling requires a separate `--out-dir`, preserving the main daily
history's meaning. No destructive rebuild option is provided.

Legacy native points were migrated with their timing values intact, including
expired artifacts. Available Magician history was recovered too. Legacy samples
lack runner/toolchain/fixture metadata and some raw samples; these fields remain
unknown rather than inferred. New environment or fixture versions start a new
plot segment. Hosted runner results describe trends, not universal performance
claims or hard regression thresholds. Eval/native ratios include process startup,
and eligible literal eval fragments can be AOT-lowered; fragment metadata in the
Magician history explains each case's intended path.

## Internal measurements

The [PR2090 follow-up comparison](diagnostics/pr2090-audit.md) records controlled
revision measurements, semantic checks and compiler-cost diagnostics for PR2247,
with raw samples kept separately from the CI benchmark history.

For an isolated numeric accumulator, compile `benchmark/diagnostics/numeric_local.php`
and pass the iteration count at runtime. Run the same source and arguments with
`php -n` plus the [OPcache/JIT flags](#php-configuration). Output is
`checksum|body_ns`; argument parsing and process startup precede the body clock. Measure several iteration
counts with alternating compiler/PHP executions and report dispersion. Collect
`--gc-stats` in separate diagnostic binaries so timings use ordinary code generation.

For controlled revision comparisons of the mixed workload, select each compiler
explicitly and supply its source revision. This diagnostic runner is separate
from the historical process-only suites:

```bash
python3 benchmark/compare.py --compiler main=/path/to/main/elephc \
  --revision main=FULL_COMMIT_SHA --bridge-dir main=/path/to/main/archives \
  --compiler release=/path/to/release/elephc --revision release=v0.27.3 \
  --bridge-dir release=/path/to/release/archives --require-idle --json mixed-results.json
```

Each compiler builds the same PHP fixture once with the selected PHP semantic
profile, optimizer setting and heap size. Supply matching release-built Magician
archives using `--bridge-dir` when they are not adjacent to that compiler. Opaque
eval can also link callbacks from other bridges, so supply their matching
archives in the same directory. Every supplied archive is fingerprinted and its
library-directory override replaces inherited overrides from other builds.
Compilation happens before timing. PHP is required and runs with `-n` plus the
[OPcache/JIT flags](#php-configuration); the comparison stops if the JIT is not
on. Two warmups precede 21 measured rounds with rotating variant
order. On Linux, `--cpu N` pins every measured child to an available CPU.

The output separates arithmetic, closure, append, dynamic eval, JSON decode with
function teardown, total workload body and whole-process wall time. JSON input
is prepared before timing, and the eval phase includes its first activation.
Use `--size`, `--rows`, `--columns` and `--eval-count` to investigate scaling;
changes to these parameters describe different workloads. Compiler/binary/input
hashes, supplied revisions, the exact PHP version and all raw samples are saved.
Every compiler label requires a matching `--revision`; missing revisions are
rejected before compilation because a compiler can come from another checkout.
SHA-256 fingerprints use streaming reads without Python 3.11-only hashing APIs.

Every warmup and measured run must produce the expected checksum and consistent
phase clocks. A phase whose median absolute deviation exceeds 5% of its median
marks the comparison noisy, preserves the results and exits nonzero. Run on a
quiet machine with no concurrent builds. `--require-idle` additionally checks
`ps` before and after each execution and rejects visible compiler/linker processes;
measurement start/end timestamps are saved. Neither this guard nor the noise
gate can detect all systematic contention or make different architectures comparable. These samples are not
appended to the historical dashboard. Startup-sensitive whole-process ratios and
body ratios must be reported separately, and isolated speedups must not be multiplied.

To separate JSON decode from explicit value release, compile
`benchmark/diagnostics/json_lifecycle.php` and pass `INPUT_JSON REPEATS DRAIN_CACHES`.
The last argument is `0` or `1`. Run the same source with `php -n`, the
[OPcache/JIT flags](#php-configuration) and the same arguments. Its output is `outer_count_sum|decode_ns:release_ns:drain_ns`; input
loading is outside all three clocks. With cache draining disabled, the last
clock only measures stopwatch overhead. `unset` includes any collector work
triggered by the normal lowering. Repeat counts and explicit cache draining
change allocation reuse, so report them alongside the heap size and keep them
identical across compiler revisions. Cache-drain timings are separate from the
mixed fixture, which does not call `gc_mem_caches()`.

Rust stopwatches that require private compiler/interpreter APIs retain their
owning test modules, with commands exposed through the same entry point:

```bash
python3 benchmark/run.py --internal script-cache
python3 benchmark/run.py --internal null-representation
```

For an mbstring bridge footprint probe, compile
`benchmark/diagnostics/mbstring.php` with matching release-built archives and
compare its output with real PHP with mbstring enabled. It exercises encoding
enumeration, lookup and multiple codec consumers in one executable. Compare
executable bytes and ELF/Mach-O section sizes separately from execution time;
`--keep-symbols` and the default stripped mode are different measurements.
Use a separate `CARGO_TARGET_DIR` for each revision when building bridge archives.
An older worktree sharing a target directory can otherwise reuse another
revision's artifacts based on their timestamps.

These manual measurements have different scopes (including parse/deserialize or
compile/link time). They do not join the process-execution histories or run in
the trend CI job.

## HTTP server (`--web`)

The process suites above time short-lived programs. A `--web` binary is a
long-running prefork HTTP server, so it has its own bash runner and is **not**
part of the historical dashboard. The rest of `benchmark/` remains Python; the
two web scripts are bash so the long-running-server path needs no Python
runtime:

```bash
./benchmark/web/run.sh
./benchmark/web/run.sh --workers 4 --threads 4 --connections 100 --duration 10s
./benchmark/web/run.sh --isolation pool --workers 8 --threads 4 --connections 32
./benchmark/web/run.sh --workers 8 --clients 3 --threads 4 --connections 200
./benchmark/web/run.sh --workers 1 --cpu
./benchmark/web/run.sh --no-build --compiler target/release/elephc \
  --json web-results.json --markdown web-results.md
./benchmark/web/run.sh --k6 vus --k6 constant
```

The default fixture, `benchmark/web/hello.php`, is the minimal handler from the
[FrankenPHP vs PHP-FPM article](https://vulovic.me/frankenphp-vs-php-fpm-benchmarks-surprises-and-one-clear-winner-173231cb1ad5):
one `echo` and one `$_SERVER['SERVER_SOFTWARE']` read. The runner compiles it
with `--web`, starts the server on an ephemeral port, warms up with `wrk`, then
takes repeated measurements and reports the median. `--clients N` starts N
concurrent `wrk` processes and reports aggregate throughput (useful for proving
whether one load generator is the bottleneck); `--cpu` samples the server
master and workers (`ps -o utime,stime` on macOS, `/proc` on Linux) and reports
server CPU per request, which stays meaningful when the host is busy;
`--php-baseline` measures the same fixture under `php -S` (single process, not
PHP-FPM), and `--k6` runs the article's 100-VU and 5,000 req/s shapes.
`--isolation` selects the compiled `--web-isolation` mode: `worker` is the
fastest in-process path but a blocking PHP handler pins a keep-alive connection
to one worker; `pool` and `request` move PHP behind the handler broker and are
the relevant modes for concurrent real workloads.

`wrk` is required. `--k6` requires `k6` and `jq`; `--php-baseline` requires
`php`. Results depend heavily on host load: run on an otherwise idle machine,
and keep the worker count and load-generator shape identical across
comparisons. The JSON result records the load average, platform, compiler
version, and every raw round.

To compare the origin with an already-running Nginx + PHP-FPM reference, use
the separate comparison client:

```bash
./benchmark/web/fpm_compare.sh \
  --elephc-url http://127.0.0.1:8080/ \
  --fpm-url http://127.0.0.1:8081/ \
  --threads 4 --connections 100 --duration 10s --repeat 3
```

Both URLs must serve the same fixture. The comparison runner measures
keep-alive throughput/latency with `wrk` and a sequential new-connection path
with a fresh TCP connection per request (`curl`); it does not start or configure
either server. It alternates the two endpoints between repeats to reduce
load-drift bias, and its JSON output keeps every raw round. `jq` is required for
the comparison report. A run with non-2xx responses, socket errors, or failed
new connections is invalid: the runner writes the reports for diagnosis and
then exits non-zero, so a saturated or misconfigured endpoint cannot be
published as a benchmark result.

Use a quiet machine: a busy shared host can make high-concurrency FPM numbers
unusable even when the Elephc side remains stable. On macOS,
`kern.ipc.somaxconn` (128 by default) caps PHP-FPM's accept queue. A
400-connection FPM run then returns `Connection refused`, which the runner now
rejects; raise the limit for the run or compare at a concurrency at or below
it. The c=64 reference used PHP-FPM `pm=static`, `pm.max_children=64`, and
`listen.backlog=65535`, with Nginx `worker_processes 8`,
`fastcgi_keep_conn on`, and an upstream `keepalive 64`.

## Tooling checks

```bash
bash benchmark/tests/test_web_bash.sh
python3 -B -m unittest discover -s benchmark/tests -v
python3 -B benchmark/report.py
git diff --check
```

Tests cover expired-history migration, later samples on the same day, reruns,
multiple platforms/suites, skipped baselines, invalid data, deterministic SVGs,
offline dashboard embedding, and publication racing against a newer main commit.
