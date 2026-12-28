---
title: "CLI reference"
description: "The complete, authoritative list of every elephc command-line flag, its accepted values, default, and environment-variable override."
sidebar:
  order: 3
---

This page lists every compiler flag and native-package subcommand the `elephc`
command accepts. Topical pages
([optimization](optimization.md), [output](output-and-diagnostics.md),
[linking](linking-and-conditional-compilation.md), [native
dependencies](native-dependencies.md)) explain the *why*; this page is the
exhaustive *what*.

## Synopsis

```text
elephc
elephc help [COMMAND]
elephc build [OPTIONS] <source-file>
elephc run [OPTIONS] <source-file> [-- <program-args>...]
elephc check [OPTIONS] <source-file>
elephc --version
elephc native <COMMAND> [OPTIONS]
elephc extension <COMMAND> [OPTIONS]
elephc monitor <PROGRAM> [OPTIONS]
elephc apm <TARGET> [OPTIONS]
elephc trace stitch <LOG>... [OPTIONS]
elephc capabilities
elephc bridges <COMMAND> [OPTIONS]
elephc doctor
elephc init [PATH] [--force]
elephc repl [OPTIONS]
elephc test [PATH] [OPTIONS] [COMPILE OPTIONS]
```

For `build` and `check`, exactly one positional argument is required: the path to
tagged `.php` or tagless `.lfc` source. The binary is written next to it, named after
the source without its extension. `check` runs the analysis of `build --check` and
writes nothing.
A command word is required to compile: only an exact first argument of `build`,
`run`, `check`, `native`, `extension`, `monitor`, `apm`, `trace`, `capabilities`,
`bridges`, `doctor`, `init`, `repl`, or `test` selects one.
`apm` is shorthand for `elephc monitor --apm`, and `trace stitch` is shorthand for
`elephc monitor --stitch`; both accept the corresponding monitor options.
`capabilities` is the command spelling of `--print-capabilities`, `doctor` checks
the host toolchain and project, and `init` writes the manifest template. A bare
`elephc` prints the command summary. `elephc help <command>` prints that command's
full reference, and `elephc <command> --help` / `elephc <command> -h` are equivalent.
The pre-`build` form (`elephc app.php`, `elephc --web app.php`) fails and prints the
rewritten `elephc build ...` command. `--help`/`-h`, `--version`/`-V`, and
`--print-capabilities` work in any position. When information flags are combined,
`--version` wins over `--print-capabilities`, which wins over `--help`. Source files
named like a command must use an explicit path such as `./build`.

## Getting help

`elephc` with no command prints the command summary. `elephc help build` (or
`elephc build --help` / `elephc build -h`) prints every build flag; the same works for
`check`, `native`, `extension`, `repl`, `test`, and `monitor`. `elephc help` with no
topic prints the summary, and `elephc --help` / `elephc -h` do the same.
`elephc help <command> --all` adds a command-specific advanced appendix: build/check
list environment overrides, target matrix and emit aliases; run, test, repl,
monitor, apm, trace, native, extension, capabilities, bridges, doctor and init add
their own mode and export details. `elephc <command> --help --all` is accepted by the
commands whose reference is printed directly (`build`, `check`, `run`, `apm`,
`trace`, `capabilities`, `bridges`, `doctor`, `init`); for `native`, `extension`,
`repl`, `test` and `monitor`, use `elephc help <command> --all`.

## Capabilities command

`elephc capabilities` prints the same tab-separated report as
`elephc --print-capabilities`: one `<kind>\t<name>[\t<archive>...][\tnative:<package>...]`
line per optional capability this binary can link. It takes no arguments; use the
flag spelling when composing it into an existing compile command.

## Color, glyphs, and plain output

The CLI uses the Ember palette: orange for the brand and section markers, blue for
commands and flags, green/amber/red for success/warning/error, and a muted gray for
secondary text. Color is a presentation layer: the reference information and
diagnostic messages are the same with or without it, while colorized help may add
Ember headers, rules and section markers, and a decorated success line may use a
different arrow.

| Flag | Values | Default | Description |
|---|---|---|---|
| `--color WHEN` / `--color=WHEN` | `auto`, `always`, `never` | `auto` | `auto` colors interactive terminals and honors `NO_COLOR` and `TERM=dumb`; `always` forces ANSI even through a pipe; `never` disables it. Accepted on every command. |
| `--ascii` | — | off | Use ASCII glyphs (`ok`, `x`, `!`, `-`) and `+`/`-`/`|` timing tables instead of Unicode `✓`, `✗`, `⚠`, `•` and box drawing in compiler help, diagnostics, progress and timing output. Accepted on every command. |
| `--quiet`, `-q` | — | off | Suppress live/completed progress lines. Accepted by `build`, `check`, `run`, `test` and `repl`; other commands reject it. Diagnostics keep their color unless `--color=never` or `NO_COLOR` is set. |

`NO_COLOR` (any non-empty value) and `TERM=dumb` disable auto color. A non-empty
`CLICOLOR_FORCE` other than `0` forces it for `auto`, but `NO_COLOR` and
`TERM=dumb` still win; an explicit `--color=always` wins over all of them. When
color is off, no ANSI escapes are emitted: help renders its plain text.
Diagnostics add source context on an interactive terminal and stay one line
when piped; timing tables keep their historical plain output. Piped output
stays stable so logs and snapshots do not change.

The screenshots below show the same text with ANSI color enabled:

![The grouped command summary in the Ember palette](../images/cli/help-overview.png)

![A successful build with the Ember checkmark, arrow, and muted duration](../images/cli/success.png)

![A compiler diagnostic with the completed phase trail, source context and caret](../images/cli/error-diagnostic.png)

On a decorated terminal, `--timings` adds a share bar filled in the brand orange;
[open the full timings capture](../images/cli/timings.png). Piped and plain reports
keep the three-column table.

## Run command

`elephc run [OPTIONS] <source-file> [-- <program-args>...]` compiles an
executable with the same options as `build`, then launches it and exits with
the program's status. Arguments after the standalone `--` become `$argv`
entries. `--check`, `--emit ir|asm`, library/PHP-extension emits and `--web`
are rejected because they do not produce a standalone program. On Unix the
compiler process is replaced with the program (`exec`), so the program owns
stdout, stdin and terminal signals: `elephc run app.php > out.json` writes only
the program's output to `out.json`, and the compiler's completion line goes to
stderr.

## Doctor and init commands

`elephc doctor` is read-only: it checks the host assembler, linker and C
compiler, reports whether the nearest `elephc.toml` exists, and exits non-zero
only when a required tool is missing. `elephc init [PATH] [--force]` writes a
commented manifest template (default `./elephc.toml`) and refuses to overwrite
an existing file without `--force`.

![elephc doctor checks the toolchain and project](../images/cli/doctor.png)

![elephc init creates the manifest template](../images/cli/init.png)

## Interactive REPL

`elephc repl` starts a persistent PHP session powered by
[Magician](../php/eval.md), with parser-driven multiline input, expression
results, line editing, and history. The native host is compiled on first use
and reused from the existing per-user cache root. See
[Interactive REPL](repl.md) for session semantics, errors, and cache invalidation.

| Option | Meaning |
|---|---|
| `--php-version VERSION` | Select the PHP profile; otherwise use project detection. Also accepts `--php-version=VERSION`. |
| `--php-only` | Hide elephc extension builtins in evaluated code. |
| `--with CAP[,CAP...]` / `--with-<capability>` | Enable optional eval capabilities at host build time. Web and monitoring modes are unavailable. |
| `--ini KEY=VALUE` | Override project INI settings; repeatable, last value wins. Also accepts `--ini=KEY=VALUE`. Nonempty `opcache.preload` is unsupported. |
| `--heap-size BYTES` / `--heap-size=BYTES` | Set session heap size, using the compiler's normal limits/default. |
| `--heap-debug`, `--gc-stats` | Enable normal runtime heap diagnostics or GC statistics. |
| `--no-history` | Disable history loading and persistence. |
| `--quiet`, `-q` | Hide the banner and host-build notice. |
| `--help`, `-h` | Show REPL usage without building a host. |

The session runs on the current supported desktop host, so `--target` and artifact
output modes are not accepted. Piped input uses the same session semantics without
prompts or history.

## Test runner command

`elephc test` compiles the test suite under a path into a native binary and runs it.
See [Testing](../beyond-php/testing.md) for the runtime API, the discovery rules, and
the report format.

| Argument or flag | Meaning |
|---|---|
| `PATH` | A directory walked recursively for `*Test.php` and `*Test.lfc` files, or one such file. Default: `tests`. |
| `--filter PATTERN` | Run only the tests whose `Class::method` contains `PATTERN` (case-sensitive substring). Also accepts `--filter=PATTERN`. Filtered-out tests are not compiled; a data-provider test is matched by its run-time label (`testX with data set "name"`). |
| `--no-isolation` | Run every test in the runner's own process instead of a forked child per test. Faster and debugger-friendly; a native fatal then ends the whole run. |
| `--timeout SECONDS` | Seconds an isolated test may run before `SIGALRM` ends it and it is reported as an error. Default `60`; `0` disables. Also accepts `--timeout=SECONDS`. |
| `--junit FILE` | Write a JUnit XML report to `FILE`, resolved against the working directory. Also accepts `--junit=FILE`. |
| `--help`, `-h` | Show the subcommand usage. |
| compile options | `--php-only`, `--with CAP[,CAP...]`, `--with-<crate>`, `--heap-size`, `--php-version`, `--define`, `--ini`, `--quiet`, and the other ordinary options are forwarded to the compiler. `--with web` is refused with the other web flags. |

The project root is the nearest directory, starting at `PATH` itself, that holds a
`composer.json`; both its `autoload` and `autoload-dev` sections resolve project and
test classes. The binary is built under the per-user cache
(`$XDG_CACHE_HOME/elephc/test/` or `~/.cache/elephc/test/`), never beside the
sources, in a directory of its own per invocation that is removed after the run,
so concurrent runs of one project never share a binary. It runs with the caller's
working directory and inherited stdio. By
default every test runs in a forked child: a native fatal, a signal, or a timeout
in one test is reported as that test's error and the run continues.

Output modes (`--emit-ir`, `--emit-asm`, `--emit`, `--check`, `-o`, `--output`),
`--target`, and the web flags are rejected: the runner owns the suite output path
and always builds and runs a host executable. The
exit code is the suite's: `0` when every test passed (skipped and incomplete tests
do not fail a run), the runner's `1` on failures or errors, `128 + signal` when the
suite itself died of a signal, and `1` for a compile or usage error (including an empty run: no test files, no test classes, or a
`--filter` that matches nothing).

## Bridge bundle commands

A bridge bundle holds every bridge archive (the libraries behind the `--with-<name>`
capabilities) of one target, built and packed by a release. `elephc bridges` keeps
them in a local cache, where `build` and the Rust library find them.

| Command | Arguments and flags | Description |
|---|---|---|
| `bridges fetch` | `[--target TARGET]` | Download, verify and install the bundle of `TARGET` (default: the host) for this compiler version, then print its library directory. A bundle already installed is not downloaded again. |
| `bridges path` | `[--target TARGET]` | Print the installed bundle's library directory; exit 1, with the `fetch` command as recovery, when it is not installed. |
| `bridges list` | `[--target TARGET]` | Print the archive file names the bundle of `TARGET` carries, one per line. |
| `bridges prune` | none | Remove bundles of other elephc versions, leftover downloads and interrupted installations; print each removed path. |
| `bridges pack` | `--target TARGET --archives DIR [--notices NAME=DIR]... --out DIR` | Release tooling: pack the bundle of `TARGET` from the built archives in `DIR`, adding each notice directory under `notices/NAME/`. Fails, naming them, when archives the target needs are missing. |
| `bridges index` | `--out DIR BUNDLE...` | Release tooling: write `elephc-bridges-v<version>.json` and `elephc-bridges-v<version>-SHA256SUMS` for bundles packed by this compiler. |

A bundle belongs to one compiler build. `fetch` reads the release index first and
refuses, before downloading, a release whose bundles were packed by a compiler built
from other sources: a development build has no published bundle. The bundle's size
and SHA-256 are checked against the index, and every file against the bundle's own
manifest, before the bundle is installed by an atomic rename.

`build` uses an installed bundle without downloading anything. For another target
than the host, the bundle of that target is searched before the directories next to
the binary (which hold host archives); for the host, after them. The variables
`ELEPHC_BRIDGE_CACHE`, `ELEPHC_BRIDGE_BUNDLE_URL` and `ELEPHC_BRIDGE_OFFLINE` (see
[Environment variables](#environment-variables)) apply to every bridges command and
to `build`. See [Bridge bundles](../internals/bridge-bundles.md) for the format.

## Native dependency commands

| Command | Arguments and flags | Description |
|---|---|---|
| `native add` | `<package>[@<exact-version>] [--target TARGET] [--offline] [--manifest-path FILE]` | Declare, lock, and install one catalog package. |
| `native install` | `[--target TARGET] [--locked] [--offline] [--manifest-path FILE]` | Materialize declared artifacts; without `--locked`, reconcile the lock from the manifest. |
| `native update` | `[<package>[@<exact-version>]] [--target TARGET] [--offline] [--manifest-path FILE]` | Refresh one or every dependency from the current catalog and install it. |
| `native remove` | `<package> [--manifest-path FILE]` | Remove a declaration and lock entry without deleting the shared cache. |
| `native list` | `[--target TARGET] [--manifest-path FILE]` | Print deterministic read-only package status. |
| `native doctor` | `[--target TARGET] [--manifest-path FILE]` | Diagnose project, lock, approximate cache size, stale staging, toolchain, and receipt state without mutation. |
| `native prune` | `[--target TARGET]` | Explicitly remove abandoned staging, catalog-orphan artifacts, and old selected-target toolchain fingerprints from the global native cache. Never changes project files. |

`--offline` guarantees that the downloader is never invoked. `--locked` is
accepted only by `install` and rejects an absent or stale lock without rewriting
it. `--manifest-path` names an `elephc.toml` file and disables ancestor
discovery. Package versions are exact catalog versions; ranges and arbitrary
URLs are rejected. `native --help` and `<command> --help` need no project.
`native remove` changes only the selected project; global cache deletion happens
only through the explicit `native prune` command.

See [Native dependencies](native-dependencies.md) for project files, cache
selection, toolchain overrides, and transactional behavior.

## Hosted PHP extension commands

| Command | Arguments and flags | Description |
|---|---|---|
| `extension add` | `<name>[@<version>] \| <vendor/package>[@<version>] \| <name> --path DIR` plus `[--target TARGET] [--offline] [--manifest-path FILE]` | Fetch a PECL release or PIE package (or use a local tree), pin its SHA-256, build it, and record its surface. |
| `extension install` | `[--target TARGET] [--offline] [--manifest-path FILE]` | Build every declared extension that is not built yet, verifying pinned digests. |
| `extension remove` | `<name> [--manifest-path FILE]` | Remove a declaration; built artifacts stay in the shared cache. |
| `extension list` | `[--target TARGET] [--manifest-path FILE]` | Print each declared extension, whether it is built, and its surface. |

A program whose project declares extensions is linked against them
automatically; see [Hosting PHP extensions](../beyond-php/php-extensions.md).

## Performance monitoring command

| Command | Arguments and flags | Description |
|---|---|---|
| `monitor` | `<program\|source.php> [--html <file>] [--trace <file>] [--assert <expr>] [--assert-file <file>] [--save <file>] [--baseline <file>] [--out <file.speedscope.json>]` | Profile a program built with `--instrument` (a `.php` source is built first): exact per-function wall time, allocations, retained objects, DB-driver wait, SQL queries, outgoing network operations and network wait, plus calls, rooted at `{main}`. File I/O is not measured. A service endpoint answers from the sampled CPU-time ring instead unless `--exact` requests one completed request. A binary without the capability is refused. |
| `monitor <address>` | `<host:port\|http://host\|https://host\|/path/to.sock> [--key <file>] [--out <file>] [--pprof <file>] [--dot <file>] [--html <file>]` | Profile a service already running. Sampled CPU time, allocation attribution and route tags by default; no blocked wall time or combined-build SQL/wait summary. `--exact` returns the measured table for the next completed request. Needs the build key. |
| `monitor --attach` | `<pid> [--live] [--duration <seconds>]` | Monitor an already-running local process (and its worker children) instead of spawning one. Sampled, and reads the process from the outside, so the target must have been built with `--keep-symbols` and the OS must permit tracing it. |
| `monitor --live` | `<program\|source.php> [--duration <seconds>] [--html <file>] [--serve <host:port>]` | Top-style table refreshed once per window. Sampled — it answers from the ring — but on every platform: it launches the program, so it asks over the same control channel the exact path uses rather than reading it from the outside. |
| `monitor --apm` | `<host:port\|socket> [--key <file>] [--live] [--duration <seconds>] [--route <label>] [--capture-every <seconds>] [--store <dir>] [--retention <days>] [--retention-full <days>] [--retention-minute <days>] [--resolution <seconds>] [--serve <host:port>]`, or `<host:port\|socket> --reset-routes`, or `--listen <host:port> [--key <file>] [--live] [--store <dir>] [--serve <host:port>] [--alert ...]`, or `<program\|source.php> [--store <dir>] [--html <file>] [--route <label>] [-- <args>...]`, or `--store <dir> [--serve <host:port>]` | Transaction monitoring. Against a `--web` service built with `--instrument` or `--apm` and started with `--apm`: per-route requests, rate, mean, p50/p95/p99, 4xx/5xx shares and share of wall time, with the service's CPU and memory; `--live` refreshes with per-route sparklines, `--route` adds a latency histogram, `--otlp <endpoint>` pushes the counters as OTLP metrics, `--store` keeps a daily history, rolled up by the minute past `--retention-full` days and by the hour past `--retention-minute` days, `--serve` serves the monitor page with a Transactions view and on-demand profile capture, plus Prometheus `/metrics`; `--capture-every <seconds>` keeps exact profiles of the slowest and failed requests of each route; `--alert <metric>:<route><op><value>` budgets are checked continuously with an `--alert-exec` hook, or once (exit 2 when broken) without a collector, where `--capture-every`, `--alert-exec` and `--alert-window` are refused; routes also carry database statements and wait. Against a program: records the run as `CLI <script> [<command>]` (failed when it does not exit 0), prints that transaction's runs, and exits with the program's code. `--reset-routes` empties the service's route table (the page has the same action). `--listen` receives the counters of programs built with `--apm-collector` (each proving the build key), as sources of one history. With only `--store`: the stored history in the terminal, or on the page with `--serve`. See [Transaction monitoring](../beyond-php/apm.md). |
| `monitor --stitch` | `<log> [<log>...] [--html <file>] [--otlp <endpoint>] [--prometheus <file>]` | Correlate per-request slices from several services into distributed traces, joined by W3C trace id; summarise them per service and route, and export them as OpenTelemetry spans or Prometheus metrics. |
| `apm` | same as `monitor --apm` | Shorthand for `elephc monitor --apm ...`; accepts the same options. |
| `trace stitch` | same as `monitor --stitch` | Shorthand for `elephc monitor --stitch ...`; accepts the same trace and export options. |

`elephc monitor` runs the program and renders what it measured: a per-function
cause table with proportion bars (runtime helper time translated to heap
allocation, Mixed cell boxing, reference counting, ...), and a Speedscope JSON
with two views — **PHP (helpers folded)** shows only PHP functions and methods,
with runtime-helper time folded into the calling frame; **Why (runtime)** keeps
the helper frames, each annotated. In GitHub Actions (when `$GITHUB_STEP_SUMMARY`
is set) the same report is appended to the job summary as a Markdown table plus a
Mermaid cause chart.

**Which target, not which mode.** A `.php` source is compiled with
`--instrument` and read; a binary that carries the capability is read; an
address is read through the running service's endpoint. The command is the same
one in every case, and you never choose a mechanism. What the target can answer
does differ, and in exactly one place: a **program** is measured exactly, while a
**service** answers from its sample ring — it is serving other traffic, and
stopping it to instrument one request is not on offer. `--exact` against a
service asks for the measured per-function table of the next request that
completes, at that request's expense. A binary built without `--instrument`
is **refused**, with both remedies printed — there is no reduced fallback,
because a degraded profile that looks like the real one is worse than none.

| Capture | CPU / wall | Calls | Allocation | Queries / network / file I/O / wait | Routes |
|---|---|---|---|---|---|
| launched default | exact wall; recorded waits are derived dimensions, not OS CPU | exact | exact plus exact retained | exact DB queries and curl operations; no file-I/O metrics; exact DB and network wait | untagged |
| service default | sampled CPU; no blocked wall time | none | exact inter-sample deltas with sampled attribution; no retained | none in combined `--instrument`; no file-I/O metrics | sampled stacks carry route tags |
| service `--exact` / signed request | exact request wall; no separate OS CPU | exact | exact plus exact retained | exact DB queries and curl operations; no file-I/O metrics; exact DB and network wait | exact request route/trace |
| launched `--live` | sampled CPU from the shared ring | none | none | none | request route tags for `--web`; otherwise untagged |
| `--attach` | sampled CPU from outside (`ptrace` on Linux, `/usr/bin/sample` on macOS) | none | none | none | none |
| `--apm` | exact request wall time as a latency histogram; no OS CPU | requests per route, not calls | none | DB statements and curl operations per route; DB and network wait; no file-I/O metrics | every request per route shape, with status classes |

Reading a running service (`monitor <address>`) needs the build key: from
`--key <file>`, the `ELEPHC_PROBE_KEY` hex environment variable, or a `.key`
sidecar next to the socket. Client and server run a mutual HMAC handshake — no
secret crosses the connection, a client that cannot prove the key is disconnected
before any samples are sent, and the client rejects a server that cannot prove
it, and the profile itself crosses sealed under keys both sides derive from the build key and the two nonces — so a relay that forwards both proofs still receives ciphertext. `https://` is for an endpoint behind a TLS terminator, where the certificate is validated against the system roots first; the probe listener itself speaks the framed protocol, not TLS. Unix
socket paths are limited to ~104 bytes (`SUN_LEN`), so keep the socket in `/tmp`
or `/run`. Launching a program locally needs no key at all: `monitor` hands the
child a control channel on fd 3, and possession of that channel is the credential.

`--pprof <file.pb.gz>` additionally exports the capture as a gzip-compressed
pprof profile readable by `go tool pprof`, Grafana Pyroscope, and Parca.
`--dot <file.dot>` and `--html <file.html>` export the capture as a **call
graph** — one node per PHP function (inclusive and self share, plus the runtime
causes sampled under it), edges weighted by the samples that took each
caller→callee call. `--dot` writes Graphviz (`dot -Tsvg call.dot -o call.svg`);
`--html` writes a self-contained, interactive Blackfire-style page (hover for
per-function metrics and cause bars, click to isolate a function's callers and
callees, search, zoom/pan) that opens in any browser with no network access.
Both flags also apply to a `monitor <address>` capture.

Combined with `--live`, `--html` becomes a **real-time** view: it rewrites the
page every window and keeps the last 10 captures navigable — a timeline scrubber
(arrow keys), a follow-latest toggle (`l`), and a diff-vs-previous mode (`d`)
that outlines functions whose self time grew since the previous frame. The page
auto-reloads and restores your selected frame, pan, and zoom across reloads, so
you watch the hot path move phase by phase. The frames are laid out on one
stable union of every capture, so a node keeps its position as you scrub.
`--baseline <prior.speedscope.json>` compares this run's per-function shares
against a previous monitor capture and prints the deltas; with
`--fail-on-regression <points>` the command exits with status 2 when any
function's share grew by more than that many percentage points. Compare
captures of the same kind — a `.php` capture recovers inlined frames that a
bare-binary capture cannot, and the asymmetry reads as phantom deltas.
Sampling noise on identical runs measures around ±0.3 points at ~1,500
samples; thresholds of a few points are well clear of it.

`--live` launches its target, so it can hand it a socketpair and **ask**: it needs
no external tool and works wherever elephc does. `--attach` is handed a pid that
is already running under someone else's control, with no channel in, so it reads
the process from the **outside** — `/usr/bin/sample` on macOS, and on Linux
elephc does it itself, stopping each thread with `ptrace` and walking its frame
chain. Reading from the outside also needs the target's symbol table
(`--keep-symbols`) and the kernel's permission (`yama/ptrace_scope`, or
`CAP_SYS_PTRACE` in a container). Both report sampled shares and cannot see time
spent blocked on I/O. For a process that carries the capability, use
`monitor <address>`: it answers from the process's own CPU-time sample ring,
which also cannot see blocked wall time. In a combined
`--instrument` build that default answer has no SQL/wait summary; `--exact`
returns the measured per-function table and DB-driver wait for one completed
request.

`--live` turns the table into a top-style display refreshed once per window
(`--duration`, default 3s in live mode): the current window's shares with
trend arrows against the previous window, the cumulative share alongside, and
a final cumulative table on exit. `--attach <pid>` monitors a process that is
already running — Ctrl-C stops monitoring and leaves it running. `--attach`
discovers the target's direct children each window and merges them, so a
`--web` prefork server is measured across all its workers, not just the master.
A launched `--live` asks the program it started, over the channel it handed it.
A `--web` binary fills one shared ring from its workers, so the answer includes
worker samples and request route tags (`METHOD /path`), as the endpoint does.
The header counts discovered processes, which can differ from the ring's sample
contributors. Live mode skips inlined-frame recovery to keep the refresh light.
For `--attach`, an external-sampling permission refusal is reported as an error.
A Linux tracee that cannot stop within the deadline remains attached; even an
empty live window retries it on the next redraw.

When the target is a `.php` source and its `.dSYM` bundle is present, calls
erased by the inliner reappear as virtual `name (inlined)` frames: the inliner
preserves the callee's source lines, so a sample inside the caller that
resolves to a line owned by another function's declaration marks the erased
call boundary. This recovery is best-effort and silently degrades to plain
frames without the source or the dSYM.

What the capability buys is **measuring** rather than sampling: exact numbers,
eight dimensions, and true edge counts instead of statistical shares.
`--assert '<metric>:<function><op><value>'` gates the run — for example
`--assert 'queries:load_price<=1'` or `--assert 'self_ms:*<250'`. Metrics are
`calls`, `allocs`, `retained`, `queries`, `self_ms`, `incl_ms`, `wait_ms`,
`network`, `network_wait_ms` and `time_pct`; the operator is one of `<=`, `>=`,
`==`, `<`, `>`; `*` as the
function name means the whole run. Any failure exits 2. Repeat the flag for several budgets. A project's
standing budget lives in the `[budgets]` table of its `elephc.toml`, found by walking up from the source,
so `--assert` is for one-off checks and the file is for the ones you keep; both
are reported in the page's ✓ Checks view. `--save <file.json>` writes the exact
capture and `--baseline <file.json>` reads one back, colouring the graph red and
green by what grew and shrank between two runs — an A/B whose numbers are
measured, so a difference of one allocation is real rather than noise.
`--trace <file.json>` additionally writes a Chrome/Perfetto timeline of every
call.

A stitched capture opens with a **per-service summary** — request count, p50/p90/
p95/p99, rate, mean queries per request, and the share of time spent waiting on a
database. Percentiles are nearest-rank, so each one is a duration some request
actually took; below 20 requests the report says outright that its upper
percentiles are that service's slowest requests rather than a distribution. When
every slice names a route the rows split per endpoint, which is where a slow one
hides — a service-wide p95 averages it away.

`--otlp <endpoint>` posts those slices to an OTLP/HTTP collector as
**OpenTelemetry spans**. elephc already carried the W3C trace identity, so a
service belonged to its caller's trace; this makes it *appear* there rather than
leaving a gap. Plain HTTP to a local agent (`http://127.0.0.1:4318`) is the
intended shape — an https endpoint is refused with that advice, keeping a TLS
stack out of the compiler. A slice with no timestamp is skipped and counted,
since OTel needs both ends of an interval and epoch 0 would file it under 1970.

Traces only, deliberately. The OTel **Profiles** signal is alpha and its own SIG
advises against depending on it; it is also unnecessary here, because OTLP
Profiles round-trips losslessly with pprof and the Collector ships a `pprof`
receiver — so `--pprof` already puts elephc profiles into an OTel backend:

```yaml
receivers:
  pprof:
    endpoint: 127.0.0.1:4319
service:
  pipelines:
    profiles:
      receivers: [pprof]
      exporters: [otlp]
```

`--prometheus <file>` writes the same per-service stats in the text exposition
format for a textfile collector — a file rather than an endpoint, because
`monitor` runs and exits and leaves nothing to scrape. Percentiles are exposed as
a `summary`, not a histogram: we hold exact per-request values, and buckets would
invent a resolution the capture does not have. It also writes mean network
operations and network-wait seconds per request as gauges.

`--serve <addr>` serves the HTML page over HTTP instead of writing it to disk,
rewriting it in place as new captures arrive — the page updates without a
reload, which is what makes `--live --serve` usable on a second monitor.
`--stitch <log>...` reads the per-request slices that a `--web` binary emits and
groups them by W3C trace id, so one page shows a request's path across several
services. See [Profiling](../beyond-php/profiling.md) for both in full.

## Input and output

| Flag | Values | Default | Description |
|---|---|---|---|
| `<source-file>` | path | — | Required. A tagged `.php` or tagless `.lfc` file to compile. Other suffixes retain tagged-PHP behavior. |
| `--emit KIND` / `--emit=KIND` | `executable` (`exe`, `bin`), `cdylib` (`dylib`, `shared`), `staticlib` (`static`, `lib`), `phpext`, `ir`, `asm` | `executable` | Output artifact kind. `cdylib` builds a C-ABI shared library; `staticlib` builds a C-ABI archive. `lib` is an alias of `staticlib`, not `cdylib`. `phpext` produces a real PHP 8.5 extension using the matching native development SDK. `ir` prints the EIR textual form and stops; `asm` writes assembly and stops before linking. |
| `-o PATH` / `--output PATH` / `--output=PATH` | path | beside the source | Write the final executable or library to exactly `PATH`, creating missing parent directories. Refused when `PATH` is the source file, an intermediate (`.s`, `.o`), or another artifact of the same build. Not accepted with `--check`, `--emit ir`, or `--emit asm`. |
| `--export-constant NAME` / `--export-constant=NAME` | Fully qualified constant name; repeatable | None | Select a top-level source constant for `--emit phpext`. Exported classes include their public class constants automatically. |
| `--emit-asm` | - | off | Alias for `--emit asm`: write generated assembly and stop before runtime-object preparation, native assembly, or linking. |
| `--emit-ir` | - | off | Alias for `--emit ir`: print the EIR textual form and stop. |
| `--check` | - | off | Run checks and write nothing (`elephc check` is the same); exported code also receives EIR cdylib call-graph safety validation. |
| `--php-only` | - | off | Reject elephc extensions in every physical PHP-mode file; `.lfc` remains extension-enabled. See [PHP-only mode](#php-only-mode). |
| `--strict-locals` | - | off | Keep local binding types stable, including integer/float changes. See [Strict locals mode](#strict-locals-mode). |
| `--source-map` | — | off | Emit a `.map` JSON sidecar next to the assembly ([schema](source-maps.md)). |
| `--debug-info` | — | off | Embed DWARF `.file`/`.loc` line directives in the assembly for lldb/gdb/profilers. |
| `--keep-symbols` | — | off | Keep the symbol table in the linked executable. It is stripped by default; `--debug-info` also implies keeping it. See [Symbol stripping](#symbol-stripping). |
| `--php-version VERSION` / `--php-version=VERSION` | `8.0` through `8.6` | detected, else `8.5` | Select a PHP compatibility profile for version-dependent behavior. Automatic project detection chooses among the maintained stable profiles `8.2` through `8.5`; historical `8.0`/`8.1` and preview `8.6` remain explicitly selectable. Sessions use the profile for PHP 8.4 deprecations/validation and PHP 8.5 CHIPS/option semantics. Usually unnecessary; see [Where the profile comes from](#where-the-profile-comes-from) and [Profile dependence](#profile-dependence). |
| `--web` | — | off | Compile a prefork HTTP server binary instead of a CLI executable. See [Web Server](../beyond-php/web.md). |
| `--web-isolation MODE` / `--web-isolation=MODE` | `worker`, `pool`, `request` | `worker` | Bake the web handler process model into the produced binary. Requires `--web`; plain `--web` is exactly `worker`. |
| `--web-lifecycle MODE` / `--web-lifecycle=MODE` | `request`, `application` | `request` | Select PHP state lifetime. `application` bootstraps one typed application after fork and requires worker isolation. See [Persistent Web Applications](../beyond-php/web-application.md). |

`--emit ir`, `--emit asm`, `--emit-ir`, `--emit-asm`, and `--check` are mutually
exclusive. `--web` cannot be combined with `--check`, a library emit kind
(`cdylib`, `staticlib`, or `phpext`), `--emit ir`, `--emit asm`, `--emit-ir`, or
`--emit-asm`. See
[Output formats and diagnostics](output-and-diagnostics.md).

### Where the profile comes from

Without an explicit `--php-version`, elephc uses the profile the project already
declares. It walks up from the entry file's directory to the filesystem root and
takes the first directory that declares one, trying these in order:

| Source | Meaning |
|---|---|
| `--php-version` | Always wins. |
| `composer.lock` → `platform-overrides.php` | What the project actually installed against. |
| `composer.json` → `config.platform.php` | Composer's own "resolve as if PHP were exactly this". |
| `.php-version` | The phpenv/asdf toolchain convention. |
| `composer.json` → `require.php` | Only when it *excludes* the newest profile — see below. |
| *(nothing)* | The newest maintained profile. |

```
$ elephc build src/app.php          # composer.json pins config.platform.php = "8.3.11"
php profile 8.3 (composer.json); 2 constructs depend on it
```

**Nothing is required.** Every source is optional at every level, so a lone
`.php` file compiles with no manifest, exactly as before. Only the patch
component is ignored — `8.3.11` and `8.3` name the same profile.

A `require.php` **constraint** is a range rather than a pin, so it is honored
only when it *narrows* — when the newest profile it admits is not the one that
would have been chosen anyway:

| Constraint | Effect |
|---|---|
| `"^8.2"` | Nothing. It admits everything through the newest profile, so it says nothing elephc did not already assume. |
| `"~8.3.0"` | Profile `8.3`. It excludes everything above 8.3, which is a deliberate statement. |
| `">=8.2 <8.5"` | Profile `8.4`. |
| `"~7.4.0"` | Nothing — it admits no maintained profile, so the default stands. |

Picking a point inside a range is a judgement call, and this makes it only in
the case where every reasonable reading agrees: the project has explicitly
ruled newer PHP out. Composer's range syntax is parsed on its own terms, not
Cargo's — Composer's `~8.2` means `>=8.2 <9.0` where Cargo's means
`>=8.2 <8.3`. Hyphen ranges follow Composer too: `8.2 - 8.4` admits 8.4,
because a partial upper bound admits everything carrying that prefix. A
constraint elephc cannot read leaves the default in place rather than being
half-read into a wrong answer.

A pin outside the maintained range is clamped to the nearest supported profile
and reported, never applied silently. A malformed `composer.json` never fails
the build; elephc says the pin was not read and carries on.

### Profile dependence

`--php-version` selects a **semantics profile**, not a compatibility floor. A
compiled binary *is* its own runtime — there is no target machine's PHP for it
to be compatible with — so the only question the profile answers is *which
PHP's observable behavior should this binary emulate?*

For most programs the answer never matters, and elephc says nothing. A program
has to go out of its way to notice which profile it was built for: by asking
the runtime about its own version (`PHP_VERSION`, `PHP_VERSION_ID`,
`PHP_MINOR_VERSION`, `phpversion()`, `zend_version()`), by querying OPcache
(`opcache_get_configuration()`, `opcache_get_status()`, `ini_get('opcache.*')`,
`ini_get_all()`), or — under `--web` — by driving sessions.

When a program *does* depend on the profile, the compiler says so and points at
the construct responsible:

```
$ elephc build app.php
php profile 8.5 (default); 2 constructs depend on it — pin it with --php-version to make the choice explicit
  note[3:5]: PHP_VERSION_ID reports 80200 through 80500 depending on the profile
  note[6:6]: phpversion() returns the profile's version string
```

The report is emitted whether or not `--php-version` was passed. With an
explicit flag it drops the pinning suggestion and confirms what that flag is
governing, so a deliberate choice stays visible rather than silently doing work
you cannot see.

These are `note[…]` lines, not warnings: nothing is wrong with the program.
They stay out of the `warning[…]` stream that tooling scans for real problems.

Detection is argument-aware where the dependence is: `ini_get('opcache.jit')`
reads a directive whose value moves with the profile, while
`ini_get('precision')` does not, and only the first is reported. An argument
the compiler cannot resolve to a literal is treated as a dependence, since it
cannot know what the program will ask for at runtime.

`eval()` counts too, and is matched on what its fragment *contains* rather than
on what it names — a fragment is a program, not a subject. `eval('echo
PHP_VERSION;')` is reported; `eval('echo 1 + 1;')` is not; `eval($code)` is,
because the compiler cannot read a string it does not have. Eval'd code sees
the profile the binary was compiled for, the same one the surrounding code
sees — see [eval()](../php/eval.md).

`PHP_MAJOR_VERSION`, `PHP_RELEASE_VERSION` and `PHP_EXTRA_VERSION` are never
reported: across the maintained profiles they are invariant (`8`, `0` and `""`
— every profile is an `8.x` at patch `.0`).

### Minimum version

elephc's parser is version-agnostic: it accepts the whole language whatever
`--php-version` says. A profile older than the program's own syntax is
therefore rejected, so a binary cannot claim a version its source could never
have run under:

```
$ elephc build --php-version 8.2 app.php
error[app.php:3:5]: this program needs PHP 8.4 (property hooks), but --php-version selected 8.2; a binary built for 8.2 could not have run this source
```

Detected today: the pipe operator `|>` (8.5), property hooks and asymmetric
property visibility (8.4), typed class constants (8.3), and calls to functions
introduced after 8.2 (`json_validate`, `array_find`, `array_any`, `array_all`,
`array_first`, `array_last`).

Two properties worth knowing:

- **A default build is never rejected.** The default profile is the newest
  maintained one and the minimum can never exceed it, so this check fires only
  when `--php-version` explicitly names an older profile.
- **Feature detection is honored.** `function_exists('json_validate')` anywhere
  in the program suppresses that function's requirement — it is the idiom for
  staying portable, and rejecting it would defeat its purpose. The guard is
  inert inside elephc (these builtins exist at every profile), but it states
  the author's intent, and that is what the check serves.

Where a construct's version mapping is not certain, it is left out rather than
guessed. A missed requirement preserves existing behavior; an invented one
would break a working build of valid code.

## Web server binary runtime arguments

When a program is compiled with `--web`, the produced binary accepts these
runtime arguments (not elephc compiler flags):

| Argument | Required | Default | Description |
|---|---|---|---|
| `--listen host:port \| unix:/path` | Yes | — | TCP address to bind, or a Unix-domain socket path. Missing `--listen` prints an error to stderr and exits non-zero. Unix socket paths are limited to 100 bytes; a stale socket file is replaced, but a regular file at the path is refused. |
| `--trusted-proxy LIST` | No | — | Comma-separated IPv4/IPv6 addresses, CIDRs, or `unix` allowed to supply `Forwarded` / `X-Forwarded-*`; repeatable. Without it, forwarded headers do not change `$_SERVER`. |
| `--workers N` | No | CPU count | Number of prefork worker processes. Minimum 1. |
| `--max-body-size N` | No | `8388608` (8 MiB) | Max request body in bytes; oversized bodies get `413`. `0` removes the cap in `worker` only — `pool` and `request` still refuse a body over the 64 MiB the broker protocol carries to the handler process. |
| `--max-file-uploads N` | No | `20` | Non-empty file parts accepted per `multipart/form-data` request (PHP's `max_file_uploads`); later parts are skipped before they are written. `0` accepts none. |
| `--max-requests N` | No | `0` (never) | Recycle each worker after N completed requests; stop accepting, drain active HTTP connections, then respawn it. |
| `--max-execution-time N` | No | `0` (no limit) | Kill/respawn the web worker in `worker`; kill only the handler process in `pool`/`request`. |
| `--handler-concurrency N` | No | `1` | Handler processes per web worker; `pool`/`request` only. |
| `--max-handler-requests N` | No | `1000` | Replace a persistent handler after N requests (`0` = never); `pool` only. |
| `--body-read-timeout N` | No | `30` | Request-body receive deadline in seconds (`0` = unlimited). Enforced in every isolation mode. |
| `--response-write-timeout N` | No | `30` | Client-backpressure deadline in seconds (`0` = unlimited); `pool`/`request` only. |
| `--gzip` | No | off | Compress responses when the client sends `Accept-Encoding: gzip`. |
| `--access-log` | No | off | Log one line per request to stderr. |
| `--help` (`-h`), `--version` (`-V`) | No | — | Print usage / version and exit. |

```bash
elephc build --web app.php
elephc build --web --web-isolation=pool app.php
elephc build --web --web-isolation=request app.php
./app --listen 127.0.0.1:8080
./app --listen 0.0.0.0:8080 --workers 4 --max-body-size 1048576 --access-log
./app --listen unix:/run/elephc/app.sock
```

The isolation choice is compile-time: the generated entry stub calls the
selected bridge symbol directly. Mode-specific runtime flags are rejected by a
binary compiled for another model rather than ignored. See [Choosing a web
isolation model](../beyond-php/web.md#choosing-a-model) for concrete worker,
pool, and request deployment examples, then [Concurrency
model](../beyond-php/web.md#concurrency-model) for process trees, state lifetime,
streaming, cancellation, and performance trade-offs.

The served program also receives `$_COOKIE`, `$_REQUEST`, and `$_ENV`, and can
emit cookies with `setcookie()`. The server shuts down cleanly on
`SIGINT`/`SIGTERM` and respawns workers that die.

The served program receives the HTTP request through the standard superglobals
`$_SERVER`, `$_GET`, `$_POST`, and `php://input`, and controls the response
status and headers with `http_response_code()` and `header()`. See
[Web Server](../beyond-php/web.md#request-input).

## Targets

| Flag | Values | Default | Description |
|---|---|---|---|
| `--target TARGET` / `--target=TARGET` | `macos-aarch64`, `ios-arm64`, `ios-sim-arm64`, `linux-aarch64`, `linux-x86_64` (plus alias spellings; recognized future targets produce an unsupported-backend diagnostic) | host platform | Select the compilation target. iOS is ARM64-only and emits libraries for an app host, not standalone app executables. |

See [Targets and cross-compilation](targets.md) for the full list of accepted
spellings. For `ios-arm64` and `ios-sim-arm64`, use `--emit staticlib` (normally)
or `--emit cdylib`; `--emit executable` is rejected because it would be an
Elephc CLI process, not a signed iOS application bundle.

## Optimization and code generation

| Flag | Values | Default | Env override | Description |
|---|---|---|---|---|
| `--ir-opt=on\|off` / `--ir-opt on\|off` | `on`, `off` | `on` | `ELEPHC_IR_OPT` | Toggle the EIR optimization passes in `src/ir_passes/`, including scalar promotion, canonical loop optimization, integer range analysis, concat scratch-state optimization, and the cross-function small-function inliner, run to a module-level fixed point. |
| `--no-ir-opt` | — | — | `ELEPHC_IR_OPT=off` | Shorthand for `--ir-opt=off`. |
| `--regalloc=linear\|stack` / `--regalloc linear\|stack` | `linear`, `stack` | `linear` | `ELEPHC_REGALLOC` | Register allocator: linear-scan with cost-aware constant rematerialization, or stack-only fallback. |
| `--null-repr=sentinel\|tagged` / `--null-repr sentinel\|tagged` | `sentinel`, `tagged` | `tagged` | `ELEPHC_NULL_REPR` | Representation for null-capable scalar slots. |

See [Optimization and codegen controls](optimization.md).

## Linking and FFI

| Flag | Values | Default | Description |
|---|---|---|---|
| `--link LIB` / `-l LIB` / `-lLIB` | library name | — | Link an extra native library (repeatable). |
| `--link-path DIR` / `-L DIR` / `-LDIR` | directory | — | Add a library search path (repeatable). |
| `--framework NAME` | framework name | — | Link a macOS framework (repeatable). |
| `--with CAP[,CAP...]` / `--with=CAP[,CAP...]` | `pdo`, `pgsql`, `tls`, `crypto`, `openssl`, `bcmath`, `gmp`, `sodium`, `password`, `random`, `mbstring`, `iconv`, `phar`, `tz`, `image`, `pcntl`, `xml`, `tidy`, `zip`, `fileinfo`, `filter`, `ftp`, `readline`, `proc`, `sysv`, `intl`, `tokenizer`, `eval`, `reference`, `regex`, `curl`, `mysqli`, `zend`, `ffi`, `uri`, `web`, `monitoring`, `apm` | - | Force-enable one or more optional capabilities as a comma-separated list; repeatable. Each name behaves exactly like the matching `--with-NAME`. `web` aliases `--web`, `monitoring` selects `--instrument`, and `apm` selects `--apm`. An unknown name is an error listing the accepted set. |
| `--with-NAME` | `pdo`, `pgsql`, `tls`, `crypto`, `openssl`, `bcmath`, `gmp`, `sodium`, `password`, `random`, `mbstring`, `iconv`, `phar`, `tz`, `image`, `pcntl`, `xml`, `tidy`, `zip`, `fileinfo`, `filter`, `ftp`, `readline`, `proc`, `sysv`, `intl`, `tokenizer`, `eval`, `reference`, `regex`, `curl`, `mysqli`, `zend`, `ffi`, `uri`, `web`, `monitoring`, `apm` | - | Force-enable an optional bridge or runtime capability (repeatable). Bridge names force-link their staticlib and inject any PHP-surface prelude. `--with-bcmath` force-links exact decimal arithmetic and retains the `BcMath\Number` class for indirect calls and opaque eval source. `--with-gmp` force-links the pinned libgmp bridge and injects the `GMP` class plus all 51 functions for indirect calls and serialized class names; the project must declare the managed `gmp` package (`elephc native add gmp`). `--with-sodium` force-links the pinned libsodium bridge and injects all 110 `sodium_*` functions, the 102 `SODIUM_*` constants, `SodiumException`, and the sodium-gated Argon2 password provider; the project must declare the managed `libsodium` package (`elephc native add libsodium`). `--with-password` force-links the core `elephc_password` bcrypt provider (no native package). `--with-random` force-links the random bridge and injects the `Random\*` surface and the procedural `mt_*`/`lcg_value`/`random_bytes` functions; static detection already links it when a program names that surface, `array_rand()`, or `shuffle()`. `--with-uri` force-links the URI bridge and injects the `Uri\Rfc3986\Uri` and `Uri\WhatWg\Url` surface; static detection already links it when a program names `Uri\`. It requires `--php-version 8.5` or later, because ext/uri does not exist in older PHP profiles and the combination is rejected. `--with-openssl` force-links the OpenSSL symmetric-cipher bridge; the project must declare `openssl-crypto` (`elephc native add openssl-crypto`). `--with-mbstring`, `--with-iconv`, and `--with-pcntl` force-link their native support when static detection cannot see a call. `--with-ffi` force-links the `ext/ffi` bridge, which bundles libffi, and injects the `FFI`/`FFI\CData`/`FFI\CType` prelude; ordinary FFI use is auto-detected. `--with-intl` force-links the ICU-backed Intl bridge and injects the `Collator`, `IntlDateFormatter`, `IntlCalendar`, `NumberFormatter`, `MessageFormatter`, `ResourceBundle`, `Transliterator`, `UConverter`, `IntlTimeZone`, `IntlBreakIterator`, `IntlListFormatter`, `Locale`, and `Normalizer` surface plus the grapheme/idn functions; the project must declare the managed `icu` package (`elephc native add icu`), exactly as auto-detected Intl use does. `--with-tokenizer` retains PHP source tokenization and `PhpToken` for indirect use. `--with-xml` force-links the XML bridge and injects the `XMLParser`, `XMLWriter`, `SimpleXMLElement`, and `SimpleXMLIterator` prelude; the parser uses the managed `libxml2` package, so the project must declare it (`elephc native add libxml2`), exactly as auto-detected XML use does. `--with-tidy` force-links the tidy bridge and injects the `tidy`/`tidyNode` prelude; the parser uses the managed `libtidy` package, so the project must declare it (`elephc native add libtidy`), exactly as auto-detected tidy use does. `--with-zip` force-links the libzip-backed ext/zip bridge; the project must declare the managed `libzip` package (`elephc native add libzip`), exactly as auto-detected zip use does. `--with-filter` force-links the filter bridge and injects the `filter_*` surface for indirect calls and opaque eval source; `FILTER_VALIDATE_REGEXP` additionally declares the managed `pcre2` package, exactly as auto-detected regexp validation does. `--with-regex` enables managed PCRE2 for opaque dynamic eval; the project must declare `pcre2`. `--with-eval` force-links Magician but is not required for normal `eval()` use. `--with-reference` force-links the native property-reference metadata and validation bridge; it exposes no additional PHP functions or classes. `--with-mysqli` force-injects the mysqli prelude (which links the shared `elephc_pdo` bridge); it does not inject the PDO classes. `--with-zend` force-links `libelephc_zend.a`, the engine [hosted PHP extensions](../beyond-php/php-extensions.md) run on; a project that declares extensions links it without the flag. `--with-pgsql` injects the procedural [PostgreSQL extension](../php/pgsql.md) for indirect calls and opaque eval source (declare the managed package with `elephc native add libpq`). `--with-web` is an alias for `--web`. An unknown name is an error. Run `elephc --print-capabilities` for the list a given binary actually accepts. |

See [Linking, heap, and conditional compilation](linking-and-conditional-compilation.md).

## Memory and conditional compilation

| Flag | Values | Default | Description |
|---|---|---|---|
| `--heap-size=BYTES` / `--heap-size BYTES` | integer ≥ 65536, at most 1073741824 | `134217728` (128 MB, PHP's default `memory_limit`) | Size of the program's runtime heap. It is reserved as zero-filled memory, so pages the program never touches cost nothing. Also sizes the shared string-result arena, so string-producing builtins are bounded by this budget rather than a fixed 64 KiB cap. The 1 GiB maximum keeps the emitted heap and side tables inside AArch64's ±4 GiB `ADRP` window; a larger value is rejected at compile time instead of failing in the linker. |
| `--define SYMBOL` / `--define=SYMBOL` / `-D SYMBOL` / `-DSYMBOL` | symbol name | — | Define a compile-time symbol for `ifdef` (repeatable). |

## PHP-only mode

| Flag | Values | Default | Description |
|---|---|---|---|
| `--php-only` | - | off | Accept only PHP-compatible constructs in PHP-mode user files; LFC and compiler-generated source remain extension-enabled. |

Under `--php-only` the compiler rejects the
[beyond-PHP extensions](../beyond-php/pointers.md) at the source level in every
physical PHP-mode file:

- extension syntax — `ifdef` blocks, `packed class`, `extern` declarations,
  `ptr_cast<T>(...)`, `buffer_new<T>(...)`, typed local variable declarations
  (`int $x = 5;`), and `ptr`/`buffer<T>` type annotations — is reported with a
  `rejected by --php-only` diagnostic, one error per violation, wherever the
  construct appears (statement bodies, closures, class members, and PHP
  attribute arguments alike);
- extension builtins (`ptr_*`, `zval_*`, `buffer_*`, `class_attribute_*`) behave
  as if they did not exist, exactly as under the PHP interpreter:
  `function_exists()` returns `false` for them, calling one is an undefined
  function (the diagnostic names the disabled extension), and user code may
  declare its own functions with those names;
- first-class callable and pipe targets carry the same disabled-extension hint as direct
  calls. In PHP-mode source, a user-defined `is_real()` is not treated as the hidden
  builtin's float type guard; LFC source retains the extension guard. Type narrowing
  and mixed-storage warnings follow the guarded statement's file mode, not its caller;
- names prefixed with `__elephc_` are reserved for the compiler and rejected in
  user code.

The audit covers a PHP entry plus every PHP-mode `include`/`require`d and
autoloaded user file. Physical `.lfc` files are always extension-enabled, even
when reached from a PHP-only entry; conversely, PHP included by an LFC entry
is still audited. Compiler-injected preludes (PDO, timezone, image, web, …) are
exempt, so programs using those PHP-level APIs keep compiling in PHP-only mode.
This same call-site profile controls direct and dynamic calls,
`function_exists()`, `is_callable()`, first-class callables, and `eval()`.

PHP-only mode also reaches `eval()`, matching PHP's runtime semantics for eval'd
code: the compiled binary marks the eval bridge as PHP-only, so extension
builtins do not exist inside eval'd fragments either, calling one is a runtime
fatal (like any unknown function in eval), `function_exists()`/`is_callable()`
report them as missing, and extension syntax in a fragment is a runtime parse
error. Fragments are never rejected at compile time: PHP only fails eval'd code
when it actually executes, and PHP-only mode preserves that. User functions that
shadow extension names remain callable from eval'd code.

`--php-only` may be combined with `--define`. LFC `ifdef` blocks consume the
symbol normally, while a PHP-mode file containing `ifdef` is rejected by the
PHP-only audit before conditional compilation can remove either branch. Supplying
an otherwise unused define is valid.

PHP-only mode guarantees that the *constructs* used are PHP-compatible; it does
not change elephc's static-subset semantics. A PHP-only-valid program can still be
rejected by the type checker in places where the PHP interpreter would run it.

`--strict-php` has been renamed to `--php-only`; the old option is rejected.
Semantic strictness is configured separately through the `--strict-*` family.
Enabling `--php-only` does not enable semantic strictness, and semantic strictness
does not restrict LFC syntax.

## Strict semantic profiles

The shared option catalog resolves independent `--strict-<feature>` requests.
`--strict` selects the complete catalog, including `--strict-opcache`.
An explicit `--no-strict-<feature>` overrides the umbrella in either argument
order. Repeating an explicit feature option uses the last value.

All sixteen guarantees are available individually and through `--strict`:
locals, coercions, overflow, arithmetic, casts, bools, comparisons, nullability,
mixed, strings, array-types, array-keys, initialization, indexing, dynamic-code
and opcache. The same resolved profile reaches compiler, eval, runtime and cache
boundaries. `--strict-mixed` requires narrowing dynamic producers before an
incompatible consumer. `--strict-array-types` retains array content contracts
separately from the binding's outer value kind. Intentional `mixed` and union
declarations preserve their explicit openness.

See [the complete strict example](../../examples/strict-mode/main.php).

### Dynamic values and array contents

`--strict-mixed` checks the source alternatives before an operation uses a dynamic
value. A compatible current occupant alone does not prove that an explicitly
`mixed` producer has been narrowed. Use predicates such as `is_int()` or
`is_array()` on the reached path. Source evidence crosses calls and `eval`
boundaries separately from the physical storage representation.

`--strict-array-types` retains the key and element contracts established by a
successful array producer. Empty arrays acquire content contracts when their
first elements are stored. An explicit `array<mixed>` or union element type
allows intentional heterogeneous contents. These checks cover element writes,
mutating builtins and references; they do not enable `--strict-locals`.

A typed array declaration continues to constrain its contents independently of
these inferred-array rules. `--strict-array-keys` separately controls exact key
identity and accepted key kinds.

### Non-null values

`--strict-nullability` checks ordinary dimension and member receivers and values
bound to non-null declarations, parameters, returns and builtin inputs before
PHP conversions can erase null. A statically known invalid null is a compile
error; a dynamic null throws a catchable `TypeError`. Property aliases preserve
their declaration checks, and a rejected write keeps the previous value.

Explicit nullable and mixed contracts, null tests, nullsafe short-circuiting,
`isset`, `empty` and `??` retain their intentional null behavior. Keys and member
names evaluated inside a probe are ordinary expressions. An ordinary access after
a successful nullsafe hop still checks a real null. Other non-null conversions
retain their own policies, independently of `declare(strict_types=0)`.

The rule applies to included PHP/LFC source, runtime eval and REPL submissions.
Existing static-subset diagnostics still apply, including opaque mixed values
passed to unsupported container parameter layouts. Native Reflection invocation
requires a statically known target; runtime-selected or lost targets throw an
explicit unsupported-target `Error`. Runtime eval retains its Reflection dispatch.
See `examples/strict-nullability/main.php` for a runnable example.

### Initialized reads

`--strict-initialization` requires every ordinary local or property read to
observe initialized storage. A statically absent binding is a compile error;
conditional initialization, `unset()` and runtime-selected storage are checked
when read and throw a catchable `Error`. Initialized `null` remains a value.

Intentional probes (`isset`, `empty`, `??`) and nullsafe receiver short-circuiting
keep their absence behavior. Property reads retain getter and visibility protocols; reflection's
physical property reads check the physical slot. The rule also applies in
literal and runtime eval, included source and REPL sessions. It is independent
of local type stability and `declare(strict_types=0)`.

```php
function displaySetting(bool $load): void {
    if ($load) { $setting = 'ready'; }
    echo $setting ?? 'not loaded';
    try { echo $setting; }
    catch (Error $error) { echo 'initialize the setting first'; }
}
```

See `examples/strict-initialization/main.php` for a runnable example.

### Checked indexing

`--strict-indexing` makes an ordinary missing array/hash key or an out-of-range
string byte offset throw `OutOfBoundsException`. Initialized null is a present
value. Valid negative string offsets keep PHP byte indexing. The rule applies
to literal source, included files, runtime eval and REPL submissions, independently
of `declare(strict_types=0)`.

Intentional `isset`, `empty`, `??` and supported writable-root probes retain
their absence behavior. A key expression still runs ordinarily and may throw;
receivers and keys are evaluated once. Writes and explicit reference slot
creation retain their existing protocols. Overloaded object dimensions keep
their `ArrayAccess` or native object hooks, without an additional `offsetExists`
call. Key coercion, non-null requirements and mixed-value narrowing remain
independent rules.

```php
$stock = ['pens' => 12, 'paper' => null];
echo $stock['ink'] ?? 'optional';
try { echo $stock['ink']; }
catch (OutOfBoundsException $error) { echo 'unknown item'; }
```

See `examples/strict-indexing/main.php` for a runnable example.

### Exact array keys

`--strict-array-keys` preserves integer and string key identity. Numeric strings
are hashed from their original bytes: `"1"`, `1` and `"01"` are three separate
keys. Strings retain their byte length, embedded NUL bytes and case. No Unicode
normalization is applied. Hash collisions compare both key kind and original
value.

PHP array dimensions and key-producing builtins accept only integer or string
keys. A proven invalid key is a compile error, including in source that an
optimizer would remove. Dynamic invalid keys throw `TypeError` before PHP key
coercion. Reads, writes, probes, aliases and callable forwarding use the same
original-key checks. String offsets and `ArrayAccess` object offsets keep their
own contracts. An optional null column selector in `array_column()` remains
valid.

```php
$values = ["1" => "string", 1 => "integer", "01" => "leading zero"];
echo count($values); // 3 with --strict-array-keys
```

See `examples/strict-array-keys/main.php` for a complete program. Source-known
Reflection calls preserve the same key checks. A Reflection target selected only
at runtime, or lost at a control-flow join, is explicitly refused by the current
adapter; see [Reflection lowering](../internals/the-codegen.md).

### Strict value coercions

`--strict-coercions` requires values to match their declared contract before
implicit adaptation. An integer cannot satisfy a float declaration, and a number
cannot satisfy a string or boolean declaration. Nullable and union declarations
retain their explicitly accepted alternatives. These checks cover parameters,
returns, defaults, typed locals/properties and builtin value inputs, including
named arguments, unpacking, callables, Reflection, eval and reference writes.

Known incompatible source produces a compile diagnostic before folding. Dynamic
incompatibility throws `TypeError` before the callee runs or a failed write
changes its destination. Argument side effects retain source order. A native
write through an alias of an eval-declared property must satisfy every live
property declaration before execution continues after the assignment.

Explicit conversions such as `(float) $value`, `intval` and `strval` remain
intentional conversions. Formatting and concatenation retain their independently
selected contracts; use `--strict-strings` for string-only concatenation. This
option applies regardless of `declare(strict_types=0)` or `strict_types=1`.
The [strict semantics example](../../examples/strict-semantics/main.php)
demonstrates an exact float parameter and an explicit conversion.

### Strict integer overflow

`--strict-overflow` checks integer literal spellings and integer addition,
subtraction, multiplication, power, negation, updates and their numeric builtin
counterparts. Proven overflowing source produces a compile diagnostic. A value
that overflows during execution throws a catchable `ArithmeticError` before a
failed assignment or reference write changes its destination.

Explicit float literals and floating-point operations keep IEEE 754 behavior,
including infinity. This option alone preserves PHP numeric coercions and negative
integer power; combine it with `--strict-arithmetic` for the separate numeric
operand and result-kind rules. The same checks apply inside eval and the REPL.

### Strict comparisons

`--strict-comparisons` rejects loose equality (`==`, `!=` and `<>`). Use `===`
or `!==` for identity. Ordering requires operands of the same scalar kind;
numeric strings use bytewise ordering, and integer/float pairs require an
explicit conversion. Arrays and objects, including native value classes,
cannot use automatic ordering. `switch` matches by identity.

Searches through `in_array` and `array_search` require an explicit true `strict`
argument. Automatic PHP comparison APIs, including `sort`, `max`, `min` and
`array_unique`, are rejected. Use an explicit comparator or an identity-based
loop. User comparators in `usort`, `uasort`, `uksort`, `array_udiff` and
`array_uintersect` must return an actual integer; their results are not cast.

Known violations produce compile diagnostics before folding. Dynamic ordering,
mode and comparator-result failures throw `TypeError`. The same contracts apply
through callables, Reflection, eval and REPL. Casts, arithmetic, boolean
conditions and implicit parameter conversions remain controlled by their own
flags. The [label example](../../examples/strict-comparisons/main.php) shows
bytewise sorting and explicit identity membership.

### Strict casts

`--strict-casts` checks explicit numeric conversions through `(int)`, `(float)`,
`intval`, `floatval` and numeric `settype` targets. Integer conversions truncate
fractions toward zero and require a finite result in the signed 64-bit range.
Decimal strings are checked exactly, including exponents and integer endpoints,
without an intermediate float. Numeric strings must be complete; `intval` with
an explicit base validates that base and the complete digit sequence.

Known invalid conversions produce compile diagnostics before folding. Dynamic
range and string-domain failures throw `ValueError`; unsupported original kinds,
such as arrays and ordinary objects used numerically, throw `TypeError`.
Reviewed native object conversion contracts retain their original input before
checking. Floating results retain IEEE infinity, NaN and signed zero.
A conversion rejected during validation leaves its destination unchanged.

The contract applies through callables, Reflection, eval, REPL and library entry
points. Typed property references retain their live declaration constraints.
Implicit bindings keep their existing rules unless `--strict-coercions` is also
selected. The [strict casts example](../../examples/strict-casts/main.php)
demonstrates exact integer conversion and a caught string-domain error.

### Strict arithmetic

`--strict-arithmetic` accepts int and float operands for numeric operators,
requires integer operands for `%`, bitwise operators and shifts, and makes `/`
return float even for an exact integer division. Integer power requires a
nonnegative exponent; use a float operand for a floating result such as `2.0 ** -1`.
The reviewed native object operator contracts remain available.

Known invalid operands produce a compile diagnostic before constant folding.
Dynamic invalid operands throw `TypeError`; negative integer exponents throw
`ArithmeticError`. These rules also apply inside eval and the REPL, and to the
numeric contracts of `abs`, `pow`, `intdiv`, `array_sum` and `array_product`.

This option alone preserves PHP integer-to-float overflow promotion and the
ordinary PHP binding rules for user function parameters. Each independently
selected guarantee retains its own scope.

### Strict booleans

`--strict-bools` requires boolean values in conditions (`if`, loops, ternaries),
logical operands (`!`, `&&`, `||`, `and`, `or`, `xor`), and predicate callback
results (`array_filter`, `array_any`, `array_all`, `array_find`, `iterator_apply`).
Known incompatible types produce a compile diagnostic. A mixed value with a
nonboolean runtime kind throws a catchable `TypeError`. Lazy operators evaluate
only their selected operand; xor evaluates both operands before checking them.

Use an explicit `(bool)` cast when PHP truthiness is intended. `isset`, `empty`,
null coalescing, nullsafe access, and callback-free `array_filter` keep their
explicit probing or data-filtering contracts. The rule also applies inside eval,
with either interpreter execution engine. The REPL forwards the guarantee to
each submitted fragment. It is independent of
`declare(strict_types=1)` and applies to PHP and LFC user source.

### Strict strings

`--strict-strings` requires original string values for `.` and `.=`. It refuses
implicit conversion of numbers, booleans, null, arrays and Stringable objects in
concatenation. Known violations produce a compile diagnostic before folding;
dynamic violations throw a catchable `TypeError`. A failed compound write leaves
its destination unchanged, and rejected object operands do not invoke `__toString`.

Echo, print and interpolation remain intentional formatting contexts for scalars
and Stringable objects. Arrays require an explicit conversion or formatter.
Use `(string) $value`, interpolation, or a formatter before concatenation when
conversion is intended. Ordinary function argument coercion remains available
unless another independently selected guarantee rejects it.

These rules also apply to literal and runtime eval, native callable entry points
and REPL fragments. PHP and LFC user source share the contract. The
[`strict-strings` example](../../examples/strict-strings/main.php) formats a row
number explicitly and concatenates the resulting text.

### Strict dynamic code

`--strict-dynamic-code` requires source to be verified during compilation.
Ordinary static includes keep their existing compilation path. `eval()` accepts
literal source only, and the fragment must be compilable ahead of time. A literal
fragment that still needs the interpreter is rejected with a diagnostic.
Opaque source and nested runtime includes/eval cannot bypass this restriction
through the eval bridge. Source validation also checks unreachable branches and
nested literal fragments before constant folding.

```php
<?php
// elephc build --strict-dynamic-code main.php
eval('echo "Verified source", PHP_EOL;');
```

The REPL needs runtime source execution, so strict-dynamic-code cannot be enabled
for its generated host. Other independently available flags can be forwarded
without enabling strict-dynamic-code.

## Strict locals mode

| Flag | Values | Default | Description |
|---|---|---|---|
| `--strict-locals` | - | off | Keep local binding types stable, including integer/float changes. |

Assignments preserve scalar, null and nominal object contracts, including writes
through untyped references. A dynamically typed candidate is checked before the
previous value changes. Subclasses and explicitly declared union members remain
valid, and an explicit `mixed` binding remains open. For inferred arrays, this
guarantee preserves the PHP `array` kind; key and element restrictions belong to
their respective strict options. Existing declared array element types remain
authoritative.

By default (permissive mode) an **untyped** local variable is allowed to
change type during its lifetime in three shapes that would otherwise be a
compile error:

- **`unset()` kill.** `unset($a)` KILLS the binding when BOTH the binding's
  creating assignment and the `unset($a)` call itself sit at conditional depth
  0 — each a straight-line statement, not nested inside any
  `if`/loop/`try`/`switch`/…. A `for` loop's initializer counts as a
  statement at the depth of the `for` itself, since it runs exactly once
  whenever the loop does. The creating assignment can occur anywhere in
  the body, not only as its first statement; a CONDITIONAL `unset($a)` (one
  itself nested inside a branch or loop) does not kill, since the branch may
  never run. The name must also be never reference-aliased. A later read of a
  killed `$a` is an `Undefined variable: $a` error, and a later assignment
  binds `$a` fresh, at any type, with no warning. This is
  **mode-independent** for these straight-line bindings. Strict ordinary conditional
  locals additionally track binding presence: an executed `unset` ends their logical
  contract without requiring this physical slot-retirement optimization.
- **Straight-line retype.** A plain statement-form reassignment at the same
  eligibility (`$a = 0; $a = "ciao";`, and a compound form that parses as a
  plain assignment, such as `$x = 1; $x .= "a";`) re-binds the name to a fresh
  slot of the new type and emits a warning instead of failing:
  ```text
  $a changes type from int to string; the previous value is discarded (compile with --strict-locals to make this an error)
  ```
  At the same eligibility, a COMPATIBLE reassignment between two different
  numeric types (`int`, `float`, `int|float`, `mixed`) also starts a fresh
  slot, with no warning, when the assigned value is a raw `int`/`float` or a
  fresh arithmetic result and the name is not a parameter: a counter name
  reused by a later loop
  (`for ($i = $n - 1; …)` after `for ($i = 0; …)`) then keeps one slot per
  loop. Under `--strict-locals`, a storage split must also preserve the original
  numeric binding contract; an integer binding cannot widen to float.
- **Branch-divergent assignment.** `if (…) { $a = 0; } else { $a = "ciao"; }`
  — and the same shape for a single-branch retype of an outer binding, or a
  heterogeneous loop-carried local — compiles instead of failing, as
  whole-frame boxed `Mixed` storage for that local, with a warning:
  ```text
  $a is assigned incompatible types (int and string); it is compiled as boxed mixed storage (compile with --strict-locals to enforce binding contracts)
  ```
  The warning is a performance signal as much as a correctness one: every read
  of a `Mixed`-storage local goes through boxed dispatch instead of a plain
  register/stack slot for the rest of the body.

All three shapes require the name to be **never reference-aliased** — no `=&`
target or source, no `use (&$x)` capture, no by-reference parameter (including
a variadic `&...$xs`), and neither name a by-reference `foreach` touches:
`foreach ($arr as &$v)` permanently aliases **both** `$arr`, the container the
loop holds references into, and `$v`, which *is* one of those references. PHP
leaves `$v` bound to the last element after the loop ends, so a later
`$v = "s"` writes straight into `$arr` — which is why `$v = 0; foreach ($arr as
&$v) {} $v = "s";` stays a hard error in both modes instead of retyping. The
by-VALUE form copies each element and aliases nothing, so `$arr` and `$v` both
stay eligible there.

Passing the name to a call aliases it too, whenever elephc cannot see the
callee's parameter list. An argument bound to a declared `&$p` is the obvious
case, but so is ANY plain-variable argument of a call whose callee has no
resolvable signature: a variable function (`$f = "strlen"; $f($a);`), a
dynamically named method (`$o->$m($a)`), a `call_user_func()` whose target is
picked at run time, a `callable` parameter elephc could not specialize. Such a
callee may bind the argument by reference, and the reference outlives the call,
so the conservative answer is the only sound one. A call elephc CAN resolve
costs the name nothing: `f($a)`, `$c->m($a)`, `call_user_func('var_dump', $a)`
and `$a |> strval(...)` all leave a by-value argument fully eligible.

None of the three applies to a name whose storage this body does not own: a name
this body binds with `global`, a `static` name, or a superglobal or seeded name
(`$argc`, `$argv`, and the extern C globals, seeded into the top-level scope).
A **declared type** always stays strict in both modes: a typed local
(`int $x = 5;`) and a class property never retype or box to `Mixed` —
reassigning one incompatibly is a compile error exactly as before. A
**parameter type hint** in permissive mode constrains the incoming argument,
so a type-hinted parameter is eligible like an untyped one (a by-REFERENCE
parameter stays excluded, by the rule above). With `--strict-locals`, a numeric
parameter also retains its numeric binding contract after entry.

An inferred or declared numeric contract also follows a local passed to an
untyped or `mixed` reference parameter. A dynamic float written through that
parameter raises `TypeError` before replacing an integer occupant. Explicit
numeric unions retain every declared alternative, and an explicit `mixed`
binding remains open. Detaching a binding with `unset()` or leaving its frame
retires its reference contract.

An opaque `eval()` also retains an already initialized native numeric binding's
contract. Incompatible interpreted writes raise `TypeError` before changing the
native value. Future frame slots do not establish an earlier binding contract;
explicit null alternatives, numeric unions, `mixed`, and `unset()` retain their
respective behavior.

Beyond those shared exclusions the shapes are gated differently:

- The **`unset()` kill** and the **straight-line retype** additionally require
  the name's current binding to be **unconditional**: the binding and the
  `unset`/reassignment must both sit at conditional depth 0 — straight-line
  code that dominates everything after it. That is what makes ending the
  binding safe, since the store that replaces it definitely runs.
  Top-level code pulled in with **`require_once`** is not at depth 0: its
  include guard lowers to a runtime branch, so every TOP-LEVEL statement of the
  included file sits at conditional depth ≥ 1 and neither shape fires there (an
  incompatible reassignment among them is the hard error, or the
  branch-divergent boxing if it qualifies). A FUNCTION, method, or closure body
  declared in that same file is unaffected: depth is counted per body, so its
  locals are at depth 0 as usual and both shapes apply to them normally. Plain
  **`require`** splices the file in with no guard, so even its top-level
  statements behave exactly like inline code.
- The **`unset()` kill** additionally stands down at top level for any name
  some OTHER body's `global` statement declares — a name main itself never
  declares `global`, and so is not excluded outright above. Such a variable's
  storage is the program-global symbol other bodies reach, not main's frame
  slot, so the binding is kept and `unset` is a plain typing no-op on it. The
  search covers every other function, method, and top-level statement body —
  exactly the reach the compiler's own lowering has, since both read the same
  walk. Three positions therefore fall outside it on both sides alike: a
  `global` written inside a closure body, inside an assignment prelude, or
  inside an enum method is seen by neither. The straight-line retype is
  unaffected there and still applies.
- The **branch-divergent** shape has no such requirement, and could not: it
  exists precisely for the case where at least one of the two conflicting
  assignments is inside a branch or loop, as its `if`/`else` example is. It
  never ends a binding — the local gets one boxed slot for the whole body —
  so what it requires instead is that every write to the name in the body be
  syntactically exact evidence: a literal, a scalar cast, or a `.` string
  concatenation. Any other write shape (`++`/`--`, a `foreach`/`list()`
  target, an `unset()` mention, `=&`, `global`, or `static`) disqualifies the
  name from boxing and leaves it on today's hard error. The pre-scan does SKIP
  an assignment sitting inside a branch guarded by a **non-negated type test on
  the name itself** (`if (is_string($a)) { $a = "x"; }`): the guard already
  established the type the assignment writes, so it is not evidence of
  divergence and does not mark the name.

  Calls are judged more strictly here than by the two kill shapes. This pre-scan
  runs before inference, so the only callee it can resolve is one it looks up by
  NAME: every argument — **by value included** — of a method call, a `::` static
  call, a `new`, a call through a closure variable or an arbitrary expression, or
  a dynamic `new` disqualifies the local behind it, and so does any argument of a
  plain function call whose name it cannot resolve. Only a plain call to a KNOWN
  by-value function, and a pipe into one (`$a |> strval(...)`), leave the
  argument boxable. So `$c->m($a)` with an ordinary `m(mixed $v)` keeps a
  branch-divergent `$a` on the hard error, where the identical `f($a)` boxes it.

  A **parameter** is never boxed by this shape at all (it is already bound
  when the body starts). A by-value closure **capture** is the one pre-bound
  shape that IS boxed — dropping its mark would strand the value the capture
  owns — though the warning is withheld where the capture's incoming type
  already absorbs every assignment, since the advice to compile with
  `--strict-locals` would be false there.

`--strict-locals` checks ordinary statements in constant top-level branches too,
including branches used to select an autoloader. An unreachable branch cannot
hide a known incompatible write to a live binding:

```text
--strict-locals: cannot reassign $a from int to string
```

Fresh ordinary frame locals can start with different contracts on exclusive paths.
The first producer on the executed path fixes the binding's contract. After a join,
a dynamic write checks that actual contract before changing the value and throws
`TypeError` if it fails. An executed `unset` ends that binding, including inside a
branch or loop; a later assignment creates a fresh contract. Independent copies
retain the source contract after the original name is unset. An explicitly mixed
producer remains open. These source facts also survive constant propagation and
other optimizations; boxed storage alone never makes a binding open.

Numeric bindings also retain their original PHP kinds. `$count = $argc;
$count = 1.5;` is rejected with `--strict-locals`. A dynamic assignment is checked
before storage changes and throws `TypeError` on a wrong kind. The same rule
covers compound assignments and prefix/postfix updates. When integer arithmetic
promotes to float, storing the result in an integer binding throws `TypeError`
and preserves the previous value. A standalone overflowing expression retains
PHP promotion unless `--strict-overflow` is separately enabled.

The same membership rule protects inferred string, boolean, null, object and PHP
array bindings. A conversion with `settype()` validates the converted value before
publication, including direct calls, runtime-selected types and callable aliases.
Native inferred callable bindings require a callable value, including function names
(case-insensitive), valid callable arrays, closures and invokable objects. A
missing name or method fails before the old value changes. Native iterable parameters
retain their array-or-Traversable contract during reassignment. These checks also
apply through reference aliases and assignment expressions.
Resource producers keep their declared alternatives: for example, `fopen()` and
`tmpfile()` produce `resource|false`. Such a binding accepts false and other
resources, and rejects integers or true. Native and interpreted stores preserve
the previous value on failure, including reference aliases, copies and eval.
Resource kinds remain distinct from their integer handle representation; a
successful replacement also retains the resource subtype. This adds no PHP
`resource` type-hint keyword: a class named `resource` keeps its ordinary meaning.
A rejected conversion preserves the original value; explicit `mixed` declarations
remain open. Passing a value through `call_user_func()` uses a separate argument
cell rather than attaching the caller's binding contract to that copy.

Function, closure and method parameters retain their declared binding contract
inside the body, including functions created by runtime eval. Union and nullable
parameters accept every declared alternative; mixed and untyped parameters stay
open. A variadic parameter has an array binding inside the body; its element hint
is checked when arguments enter. Ordinary PHP argument conversion still applies
unless `--strict-coercions` is enabled separately. Inferred closure bindings accept
other callable values without adopting the first closure's incidental signature. By-value
closure captures copy the source binding contract, including union/null alternatives
and open mixed origins. The contract survives the defining activation and closure
rebinding; unsetting the captured local permits a fresh binding.
Static locals keep the successful initializer's producer contract across
calls, including union and mixed alternatives. Initialization completes before an
older local of the same name is detached; failed initialization leaves it intact.
Unsetting or rebinding the local does not replace the persistent static value.
An executed conditional `unset` starts a new activation-local binding with its
replacement producer's contract. The other path keeps the static contract, and
aliases captured before detachment still observe the persistent value.
A reached `global` declaration connects the activation name to the program value.
It replaces the old parameter or local type view with the program source's view,
including when the old binding was a persistent static. A declared mixed program
source stays open even when the displaced parameter was concrete. Detaching an
incoming reference this way leaves the caller's variable intact.
Unsetting or rebinding that local name leaves the program entry intact. References
captured before detachment keep observing the program value; value captures keep
an independent snapshot. A conditional detach affects only its executed path,
including across runtime eval. With `--strict-locals`, the detached path starts a
fresh producer contract, while the attached path keeps the program contract.
Re-declaring `global` reconnects the name to the program value.
Replacing an existing local during `global` can
run its destructor before the alias is published. If that destructor throws, the
local remains null and the program value stays intact.
For ordinary assignments to a global, the replacement is visible before the old
value's destructor runs, and remains valid if that destructor throws.
Reflection snapshots copy ordinary unescaped values and preserve references already
shared with an activation or an escaping alias. Writes through a shared snapshot
validate the same static contract before changing its value.
See the [runtime plugin example](https://github.com/illegalstudio/elephc/blob/main/examples/strict-eval-locals/main.php).

Exclusive first assignments to owned frame locals retain the executed producer
when the variable is passed by reference to a function, callable, method or
constructor. An inferred integer binding stays integer, and an inferred float
binding stays float. A branch initialized from an explicitly mixed producer stays
open. A rejected reference write leaves the current value intact.

An ordinary conditional `unset()` of a native parameter passed by value can start
a new local binding. The path that keeps the parameter retains its declared
contract; the path that unsets it uses the replacement producer's contract.
Parameters without an annotation stay open even when native inference specializes
their input representation. Variadic collectors keep their array contract until
unset, and caller-owned objects, arrays and resources keep their own lifetimes.

Explicit `int|float` declarations accept both numeric kinds, and explicit `mixed`
declarations remain open. Nullable numeric bindings keep their declared null
alternative: an `int|null` binding accepts null and integers, and rejects float.
Prefix/postfix updates validate before changing even a shared nullable reference;
`--strict-locals` reports a promoted result as `TypeError`, while separately enabled
`--strict-overflow` reports arithmetic overflow as `ArithmeticError`. A legitimate `unset` ends the old binding and permits a
new kind. These checks do not enable `--strict-coercions`, `--strict-arithmetic`,
`--strict-casts` or `--strict-comparisons`. See
[`examples/strict-locals/main.php`](https://github.com/illegalstudio/elephc/blob/main/examples/strict-locals/main.php).

Native bindings retain their contracts when literal AOT eval or the optional
Magician interpreter writes through their imported scope entries. Rejected writes
throw `TypeError` before changing the original value or its aliases. Each assignment
is validated in source order: a later compatible assignment cannot cancel an earlier
rejection, and earlier accepted writes remain visible if a later write fails. Scope-only
literal fragments remain compiled code and can compose with `--strict-dynamic-code`.
A variable first created by a literal fragment keeps its first producer's inferred
contract across later literal fragments in that activation. An imported `mixed`
binding or a new binding from an explicitly `mixed` producer remains open. `unset`
ends the inferred binding before a subsequent literal fragment establishes a new
one. Identical fragment bodies retain separate contracts for each activation.
Native reads preserve a literal-created binding's contract across subsequent
literal eval calls. Snapshots follow actual initialization paths: reserved frame
storage and an unexecuted conditional declaration do not establish a binding.
Literal-created bindings retain their contracts in later native assignments and
by-reference calls. Rejected candidates preserve the current value, and valid
writes remain visible to subsequent eval calls. Bindings first established by
runtime-provided source also retain their successful producer contracts across
native re-entry. Interpreter assignments copy producer facts before evaluating
the right-hand side, keep explicit `mixed` producers open, and validate aliases
before mutation. Native copies use the checker-provided binding contract, separately
from the frame representation. Conditional producers and declared function/builtin
returns retain their permitted alternatives. `unset` retires the inferred origin
before rebinding. Conditional native origins apply only on paths that actually
initialized them. A binding first created by eval keeps its own origin on later
calls, including repeated loop iterations and names recreated after eval `unset`.
After eval recreates an inferred native name, later native writes validate the
original candidate against its replacement contract before changing the value.
An independent native copy retains the producer's contract through constant
propagation, later eval calls and source rebinding. The value and binding remain
independent; a producer declared `mixed` keeps the copied binding open.

A body that **calls** `eval()` anywhere is the other side of that coin: the
eval scope reaches the surrounding function's locals BY NAME, while the kill
and the straight-line retype end a binding and give the name a different frame
slot. Both therefore step aside for the whole body: `unset()` is a plain
typing no-op there. An incompatible reassignment before crossing an eval
barrier is a hard error in both modes. After the barrier, `--strict-locals`
checks writes against the surviving runtime binding, including a replacement
created by eval. The branch-divergent
shape is unaffected, because a boxed `Mixed` slot is exactly what the eval
scope wants:

```php
$a = 1; unset($a); eval('$a = 5;'); echo $a;   // prints 5 — the binding survives
$a = "old"; $a = 7; eval('echo $a;');          // Type error: cannot reassign $a
if ($n > 1) { $b = 1; } else { $b = "z"; }     // still boxed Mixed, still a warning
eval('echo $b;');
```

**Two statements at the same position.** elephc files each of these decisions
against the source position of the statement that triggered it, and a position
carries no file identity. So when two statements in the compiled program share a
line *and* column *and* name the same variable — the same line:column in two
different included files, or one retyping file pulled in twice with plain
`require`, which splices its statements in again — elephc cannot tell which of
the two it decided about. Rather than misapply the decision to one of them
silently, it rejects the program:

```text
Cannot re-bind $a here: 2 statements in this program sit at line 2 column 1 and name $a. …
```

The message names both causes because it cannot distinguish them. Keep the two
assignments type-compatible, or move one statement to a different line or column.

Forming a reference to an undeclared local creates a null value. This also applies
to `use (&$value)` after `unset($value)`, to a contextual callback capture and to
`$alias = &$value`. The new reference source has an open producer contract, so
later stores can choose another value kind. Existing bindings keep their contracts:
an explicit `$value = null` still has a null contract under `--strict-locals`.
Escaped aliases retain the old binding after its original name is unset.
Creating an unused closure still creates its reference-captured names, without
running its body.
Passing an undeclared plain local to a known function, method or constructor's
reference parameter creates
an open null binding at that argument's position. Later arguments see the name
and any intervening changes to the same reference, even if the callee has an empty
body. Named arguments and tracked callable signatures follow the same rule.
Nullsafe calls create argument bindings only when the receiver is non-null.
Scope enumeration observes executed bindings, including null values, and excludes
bindings from skipped branches and later statements.
Omitted defaults stay in the callee's scope; unpacked values do not create plain
local names in the caller.

**Migrating.** The `unset()` kill is the one shape that can reject code that
compiled before. Reading a variable after a straight-line `unset()` of it is now
`Undefined variable: $a` — in BOTH modes, since the kill is not gated by
`--strict-locals` — where the read previously saw the nulled slot. That matches
PHP, which warns on the same read and evaluates it as `null`. The idiomatic
probe is `isset()` (or `empty()` / `??`), all of which stay legal on an unbound
name and answer "not set":

```php
$a = "x"; unset($a);
echo $a;                            // Undefined variable: $a — compile error
echo isset($a) ? "set" : "unset";   // fine: prints "unset"
echo $a ?? "dflt";                  // fine: prints "dflt"
```

See [The Type Checker](../internals/the-type-checker.md#local-retyping-and-strict-locals-mode)
for the full mechanism, including which files implement each shape.

## INI directives

An AOT binary has no `php.ini` to read at startup: its INI surface is compiled
in. elephc provides compile-time overrides through `--ini` and OPcache runtime
overrides through environment variables.

| Flag | Values | Default | Description |
|---|---|---|---|
| `--ini KEY=VALUE` / `--ini=KEY=VALUE` | `memory_limit`, `include_path`, `max_execution_time`, `zend.assertions` and `assert.*`, OPcache settings, mbstring startup settings, core encoding and query defaults (`max_input_vars`, `max_input_nesting_level`, `arg_separator.input`, `filter.default`; in a `--web` build the first two bound `$_GET`, `$_POST` and `$_COOKIE`, see [Beyond PHP: web](../beyond-php/web.md#input-limits)) | none | Compile-time override of one INI directive. Repeatable; last wins for a repeated key. Splits on the first `=`, so a value may itself contain `=`. An unknown key is accepted and ignored by the runtime, but `get_cfg_var()` reports every configured key except array entries (`name[]`), the last value of each, like php-src's configuration hash. `include_path` sets the startup value `get_include_path()` answers (`.` by default, which an empty value keeps). `max_execution_time=N` arms a CPU-time limit of `N` seconds before the first statement, which `set_time_limit()` and `ini_set()` move at runtime (`0`, the default, arms none). `memory_limit=8M` lowers the runtime heap ceiling below `--heap-size`; a higher value than an explicitly requested `--heap-size` is a compile-time error. Without an explicit `--heap-size`, a startup value above 1 GiB keeps PHP's reported string but reserves the largest supported 1 GiB arena. Startup quantities follow PHP's INI parser, including hexadecimal/octal/binary prefixes and `K`/`M`/`G` suffixes. A finite startup value below PHP's 2 MiB startup allocation is refused with PHP's warning and keeps the previous limit, exactly like `php -d memory_limit=…`; a malformed quantity warns and uses its PHP overflow result instead of failing the compile. The compiled binary also answers runtime `ini_get('memory_limit')`, honours `ini_set('memory_limit', …)`, restores the startup value with `ini_restore('memory_limit')`, resets the ceiling at each `--web` request boundary, and includes the dynamic row in `ini_get_all()`, with the same raw-string reporting PHP uses. A finite runtime raise above the reserved arena is refused with PHP's `Failed to set memory limit …` warning and leaves both `ini_get()` and the allocator ceiling unchanged; rebuild with a larger `--heap-size` to allow it. |
| `--strict-opcache` | — | off | Throw a `RuntimeException` when `opcache_invalidate($file, true)` targets code compiled into this binary, instead of reporting the success reference PHP reports. Off, the default is byte-identical to reference PHP. See [`--strict-opcache`](../php/opcache.md#--strict-opcache). |

```bash
elephc build --ini opcache.enable_cli=1 --ini opcache.jit=tracing app.php
```

For OPcache, `--ini` moves both `ini_get()` (the raw
INI string, reported verbatim) and `opcache_get_configuration()['directives']`
(the normalized typed value), and a value that does not parse for the
directive's type is ignored, leaving the compiled-in default.

Programs using mbstring, including opaque eval, also apply `mbstring.*` startup
settings through the shared engine. `default_charset`, `internal_encoding`,
`input_encoding`, and `output_encoding` supply its inherited encoding defaults.
Empty individual encodings inherit `default_charset`; an empty charset falls
back to UTF-8. Each web request starts from the compiled configuration, so PHP
setting-function calls in one request do not change the next request's defaults.

```bash
elephc native add pcre2
elephc build --ini default_charset=8bit --ini mbstring.strict_detection=1 app.php
```

The contract-owned default mbstring MIME expression needs no native package.
Custom MIME expressions inside opaque eval require `--with-mbstring` and the
managed PCRE2 package. This dependency does not enable `preg_*` in opaque eval.
Programs without mbstring or eval do not acquire this dependency from an unused
override. Startup diagnostics currently use the runtime stderr path.

Configured static and shared libraries install mbstring settings through
`elephc_init()` or lazily before their first exported PHP call. Repeated
initialization preserves subsequent PHP setting changes. Initialization failures
return `ELEPHC_STATUS_RUNTIME_FAILURE` through the library status API; scalar
exports return zero and owned-string exports leave their outputs null/zero.
The host can inspect `elephc_last_error()` and remains running.

Public `ini_get`, `ini_set`, `ini_restore`, and `ini_get_all` route mbstring
settings through the shared engine in AOT and eval. Startup also retains
`arg_separator.input`, `max_input_vars`, `max_input_nesting_level`, and
`display_errors` for `mb_parse_str`; public INI calls expose these values and
respect each directive's access policy. `parse_str()` keeps the first
`max_input_vars` fields and emits PHP's warning, while `mb_parse_str()` rejects
the whole query when the limit is exceeded. Invalid negative input limits or an
empty separator fall back to their defaults; quantity syntax warnings retain
PHP's parsed fallback value. Runtime mutation of Core response defaults and raw
encoding inheritance remains incomplete. The environment overrides below remain
specific to the documented OPcache keys.

### Assertions

A compiled program reads no `php.ini`, so `zend.assertions` starts from PHP's built-in default,
`1`, as under `php -n`: every `assert()` runs, and a failing one throws `AssertionError`. PHP's
`php.ini-production` sets `-1` instead, which generates no code for `assert()` calls, and code
written for production PHP often relies on it: its assertions may be expensive, or fail on
input production never checks. **Build production binaries with the production value:**

```bash
elephc build --ini zend.assertions=-1 app.php
```

or once for the project, in `elephc.toml` (see [In the project file](#in-the-project-file)):

```toml
[ini]
"zend.assertions" = -1
```

| Value | Effect |
|---|---|
| `1` | The default, and `php.ini-development`'s value: every `assert()` is checked |
| `0` | The calls stay in the binary but are skipped, their arguments included; `ini_set('zend.assertions', 1)` turns them back on |
| `-1` | Every direct `assert()` call compiles to `true` and its arguments are never evaluated, as in PHP; the value cannot change at run time |

At run time `ini_set()` moves the value between `0` and `1` only, as php-src does. The
`assert.*` directives are described with the other
[assertion directives](../php/system-and-io.md#assertions).

### In the project file

A project can state its directives once, in the `[ini]` table of its
`elephc.toml`, instead of on every compile:

```toml
[ini]
"opcache.enable_cli" = true
"opcache.jit" = "tracing"
"opcache.memory_consumption" = 256
```

elephc reads the nearest `elephc.toml` above the compiled PHP file, the same
file [native dependencies](native-dependencies.md#project-discovery-and-files)
use, on every compile. Each entry becomes one `--ini KEY=VALUE`, with the value
spelled as a `php.ini` line would give it: a string as written, a number in
decimal, `true` as `1` and `false` as the empty string. A TOML number is taken
for its value, not its spelling (`0x10` becomes `16`, `1.0` becomes `1`); quote
a value to hand the directive exact text. A dotted name may be quoted, written
bare (`opcache.enable_cli = true`), or split into a sub-table
(`[ini.opcache]` then `enable_cli = true`); all three name the same directive.

These fail the compile, with a message naming the file:

- a directive named twice in the file, under any two spellings;
- a value with no INI equivalent: an array, a date, `inf` or `nan`;
- a file that is not valid TOML, whatever section is broken;
- a file the project search refuses, such as a symlinked `elephc.toml`.

A `--ini` on the command line wins over the file for the same directive. String
values are passed through unchanged, so a relative path means what it means
with `--ini`. `examples/project-ini` is a program compiled this way; it prints
what PHP prints with the same values given as `-d` flags.

The same file holds a project's monitoring: `[monitoring]` and `[apm]` stand for
`--instrument`, `--apm`, `--apm-collector` and `--apm-transaction`,
with route and command `include`/`exclude` patterns and per-entry
`[entry."<path>"]` overrides (see [Transaction monitoring](../beyond-php/apm.md#in-the-project-file)),
and `[budgets]` holds the rules `elephc monitor` checks a run against (see
[Profiling](../beyond-php/profiling.md#a-budget-per-project)). There too the
command line wins.

### Runtime overrides: `ELEPHC_INI_*`

Once a binary is built, a directive can still be re-pointed for a single run
through an environment variable:

```bash
ELEPHC_INI_opcache__save_comments=0 ./app       # primary spelling
env 'ELEPHC_INI_opcache.save_comments=0' ./app  # secondary spelling
```

- **Primary spelling** — `ELEPHC_INI_` + the directive with every `.` replaced
  by `__`. This is the only form a POSIX shell can assign inline: `FOO.BAR=1
  cmd` is a syntax error in `sh`/`bash`/`zsh`.
- **Secondary spelling** — `ELEPHC_INI_` + the literal dotted directive name.
  Consulted only when the primary is unset or empty; reachable through `env`,
  `putenv`, Docker `--env`, and systemd unit files, all of which accept dots.
- The directive part stays verbatim lowercase in both spellings. It is not
  upper-cased, so multi-dot directive names cannot collide.

Precedence is **baked default → `--ini` → `ELEPHC_INI_*`**; the environment
wins. Both surfaces move together, exactly as `-d` moves both in reference PHP:

```php
// with ELEPHC_INI_opcache__save_comments=0
ini_get('opcache.save_comments');                                    // '0'
opcache_get_configuration()['directives']['opcache.save_comments'];  // false
ini_get_all()['opcache.save_comments'];                              // '0'
```

A value that does not parse for the directive's type is **ignored** — the
compile-time value stays, on both surfaces — rather than corrupting the report.
An environment variable set to the empty string is treated as unset. `getenv()`
does distinguish the two — it answers `false` for a name that is not set and `""`
for one set to nothing — but the override reads its value through a string cast,
and both arrive as `""` on the other side of it.

**Which directives are overridable at run time.** Only the ones elephc merely
*reports*. Seventeen `opcache.*` directives are consumed at compile time to bake
code or baked constants, and honoring them on the reporting surface alone would
produce a binary that contradicts itself (`ini_get('opcache.enable_cli') === '1'`
next to an `opcache_get_status()` that still returns `false`). Their environment
variables are ignored; use `--ini` for them instead:

`opcache.enable`, `opcache.enable_cli`, `opcache.memory_consumption`,
`opcache.interned_strings_buffer`, `opcache.max_accelerated_files`,
`opcache.revalidate_freq`, `opcache.jit`, `opcache.jit_buffer_size`,
`opcache.restrict_api`, `opcache.preload`, `opcache.validate_timestamps`,
`opcache.max_file_size`, `opcache.file_update_protection`,
`opcache.blacklist_filename`, `opcache.file_cache`,
`opcache.file_cache_read_only` (8.5 only), `opcache.log_verbosity_level`,
`opcache.error_log`.

The last eight govern the
[runtime script cache](../php/opcache.md#the-runtime-script-cache), the
[blacklist](../php/opcache.md#opcacheblacklist_filename) it consults, and the
[`opcache.file_cache` startup validation](../php/opcache.md#opcachefile_cache),
which can refuse to run — so they bake behavior, not just a report.

The other 36 directives of the PHP 8.5 set are runtime-overridable.

> **Not PHP parity — an elephc extension.** Reference PHP has *no*
> per-directive environment override. Its only environment mechanisms are
> file-granularity (`PHPRC`, `PHP_INI_SCAN_DIR`); `PHP_INI_opcache_jit=…`,
> `opcache_jit=…` and `opcache.jit=…` in the environment all do nothing
> (verified on PHP 8.5.6). `ELEPHC_INI_*` is elephc's answer to `-d` for an AOT
> binary whose `php.ini` is compiled in, and `--php-only` does not reject it
> because it is not a language construct.

## Diagnostics and debugging

On an interactive terminal, an error or warning shows the reported source line
with one line of context on each side and a caret under the reported column,
whether or not color is enabled. Piped output keeps the historical one-line
diagnostic. A failed decorated compile
closes the phase trail with the phase that failed before printing the
diagnostic.

| Flag | Values | Default | Description |
|---|---|---|---|
| `--timings` | — | off | Print per-phase compiler timings to stderr. Decorated colorized runs add a share bar filled in the brand orange; plain and piped runs keep the three-column table. |
| `--report-generics` | — | off | Print a per-template summary of monomorphized generic instantiations to stderr: the total count, then each template's instantiation count and names (e.g. `class x2 Box [Box<int>, Box<string>]`), followed by the shape-oracle section, which lowers every surviving candidate into an isolated emitter and counts the dispatch slots whose emitted bodies are identical — the same comparison the emission-time fold uses to share one body behind a jump. Diagnostic only; it changes nothing in the emitted program. |
| `--quiet` / `-q` | — | off | Suppress live/completed progress lines. Diagnostics stay colorized unless `--color=never` or `NO_COLOR` disables color. |
| `--color WHEN` / `--color=WHEN` | `auto`, `always`, `never` | `auto` | Color policy for help, diagnostics, progress, and timing tables on every command. |
| `--ascii` | — | off | Use ASCII glyphs and table borders instead of Unicode. |
| `--gc-stats` | — | off | Print allocation/free counters at exit. |
| `--counters` | — | off | Embed one BSS call counter per PHP function (a single prologue increment) and print exact `elephc-counters: <name> <count>` lines to stderr at exit. A fully inlined call site keeps its counter at zero, which makes inlining visible by difference. |
| `--instrument` | — | off | Embed the profiling capability: the exact instrumentation runtime (`elephc-instr`), the in-process sampling probe (`elephc-probe`), the symbol table both read, and a 32-byte build key. **Dormant until asked** — a monitored binary run on its own behaves and prints exactly like one built without it, and turns nothing on until `elephc monitor` connects over its control channel or endpoint, or a signed `X-Elephc-Query` header arrives. A launched or `--exact` capture wraps the top-level PHP body as `{main}` and every PHP function with `elephc_instr_enter/exit`, then prints an **exact** (not sampled) profile: `elephc-instr: <name> calls=N incl_ns=X excl_ns=Y incl_allocs=A excl_allocs=B ...` plus caller/callee edges. The `*_allocs` are exact heap allocation counts, `*_io` are exact DB query counts (PDO), `*_ret` are exact signed retained-object counts, and `*_wait` are exact nanoseconds blocked inside DB driver calls. File I/O is not counted or timed, and `wall - recorded DB wait` is not an OS CPU measurement. When DB queries ran it also prints normalized `elephc-instr-query` rows for N+1 analysis. Inclusive is the outermost activation, exclusive is inclusive minus callees, and full-mode exclusive times sum to `{main}` inclusive. Costs about **30 ns per profiled call** and nothing while dormant: on the demo service (135,351 calls in 250 ms) that is +0% dormant, +3% while profiling and +219 KB of binary, while a call-only loop pays +48%. Inlined functions fold into their caller. Exception frames are closed at throw time in all dimensions. State is per-thread and reports the main thread at exit. The build also writes a secret `<binary>.key` sidecar; a configured endpoint serves mutually authenticated, sealed sampled captures by default and one request's table under `--exact`. `ELEPHC_INSTR_TRACE` / `monitor --trace` additionally writes a bounded Chrome/Perfetto call timeline. |
| `--instrument=<names>` | comma list, or `@file` | — | Embed the capability for **only** the named functions; a trailing `*` matches by prefix (`PDOStatement::*`) and `{main}` explicitly selects the top-level root. `@file` reads one name per line, `#` comments allowed. Everything else runs at full speed, which is what makes exact profiling affordable on a service under load. The trade is reported rather than hidden — without `{main}`, or when callees are omitted, self values no longer partition one root and an uninstrumented callee's time lands in its instrumented caller's **self**. The run prints `note: selective instrumentation` saying so. |
| `--apm` | — | off | Embed transaction monitoring alone (`elephc-probe`'s counters and transports, and a build key): no instrumentation and no sampling signal. A `--web` service counts with `--apm`; a library counts every export call from `elephc_init` (`CALL <export>`); Symfony Messenger's `Worker::handleMessage` counts each message (`MSG <class>`). Allowed for `--emit cdylib` and `staticlib`, refused for `phpext`. See [Transaction monitoring](../beyond-php/apm.md#beyond-http-messages-library-calls-named-boundaries). |
| `--apm-collector <host:port>` / `--apm-collector=<host:port>` | `<host:port>` | — | Send the transaction counters to `elephc monitor --apm --listen <host:port>` every five seconds and at exit, after a mutual build-key proof; counting starts with the program. Implies `--apm` unless `--instrument` is given. |
| `--apm-transaction <target>` / `--apm-transaction=<target>` | `<Class::method>` or `<function>` | — | Count each call of the method or function as a transaction of its own, `TXN <name>`, failed when an exception leaves it. An inherited method is named by its declaring class or trait; a generator is refused. Repeatable; implies `--apm`. |
| `--heap-debug` | — | off | Enable runtime heap verification (double-free, bad refcount, free-list corruption). |
| `--help` / `-h` | — | off | Print this build/check reference and exit successfully. |
| `--version` / `-V` | — | off | Print the elephc compiler version and exit successfully. |
| `--print-capabilities` | — | off | List the optional capabilities **this** binary accepts and the bridge archives each one needs, then exit successfully. One tab-separated line per capability: `<kind>\t<name>[\t<archive>...][\tnative:<package>...]`, where `kind` is `bridge` for a capability backed by one archive of its own and `capability` for one that is not — because it needs no archive (`regex`, whose provider is a managed native package) or because it is built out of several (`monitoring`). Each `native:` field names a managed native package the project must declare (`elephc native add <package>`) before `--with-<name>` links, for example `bridge\tgmp\tlibelephc_gmp.a\tnative:gmp`. Every field is derived from the compiler's own bridge and native-package tables, so this is the authoritative answer for the binary you are holding, not for the version the documentation was written against. A bridge archive is resolved from the directory the binary lives in, its sibling `lib/`, `$CARGO_TARGET_DIR/{debug,release}` when that variable is set, and `target/{debug,release}` relative to the current directory, with a per-bridge override that REPLACES all four when it is set — normally `ELEPHC_<NAME>_LIB_DIR`; the GMP and OpenSSL bridges use `ELEPHC_GMP_BRIDGE_DIR` and `ELEPHC_OPENSSL_BRIDGE_LIB_DIR` — see [Where bridge archives are found](linking-and-conditional-compilation.md#where-bridge-archives-are-found) for the full order and what a relocated binary reports when one is missing. `scripts/verify-release-artifact.sh` uses this flag to check a packaged tarball actually carries everything the compiler inside it advertises, adding the reported native packages before each link probe. |
| `--mascotte` | — | off | Print the embedded ASCII mascot and a randomly selected quote before normal output. |

`--instrument` and `--apm` are the primary spellings. `--with-monitoring`,
`--with-monitoring=<names>`, and `--with-apm` remain accepted aliases, and
`--with monitoring` / `--with apm` select the same capabilities.

For include-loaded generic functions, the per-template summary counts each public
specialization once. Private dispatch variant bodies do not add templates or
instantiations to that summary.

Exact monitoring rows also append inclusive/exclusive network operations and
network wait. Curl reports those dimensions through network-specific runtime
slots, separate from PDO query and wait counters, and propagates the active W3C
`traceparent` unless the program supplied that header explicitly. Transfer
operations exclude connection upkeep, and network wait excludes PHP callback
execution nested inside `curl_exec()`. The exclusive network dimensions are
available to `--assert` as `network` and `network_wait_ms`.

See [Output formats and diagnostics](output-and-diagnostics.md).

## Symbol stripping

A linked executable is stripped of its symbol table, which removes roughly a
quarter of the file. Nothing in a compiled program reads those names, so this
changes size only, never behavior.

| Invocation | Symbol table | DWARF |
|---|---|---|
| `elephc build app.php` | stripped | — |
| `elephc build --keep-symbols app.php` | kept | — |
| `elephc build --debug-info app.php` | kept | emitted |

Use `--keep-symbols` when a profiler needs function names but the full DWARF of
`--debug-info` is unwanted. Shared libraries built with `--emit cdylib` are
never stripped, because their exported symbols are their interface.

Details, including what happens when the `strip` tool is unavailable, are in
[Symbol stripping](linking-and-conditional-compilation.md#symbol-stripping).

## Environment variables

Compiler environment variables provide defaults that the matching flag
overrides. Native-package variables select the cache and target C toolchain:

| Variable | Values | Equivalent flag |
|---|---|---|
| `ELEPHC_IR_OPT` | `on`, `off` | `--ir-opt=` |
| `ELEPHC_REGALLOC` | `linear`, `stack` | `--regalloc=` |
| `ELEPHC_NULL_REPR` | `tagged`, `sentinel` | `--null-repr=` |
| `ELEPHC_ASM` | `system` | No flag; forces the system assembler (`as`) on macOS AArch64, where the in-tree assembler is the default |
| `ELEPHC_ASM_VERIFY` | `1` | No flag; assembles with the in-tree and the system assembler and fails the build if the objects differ: byte-identical, or equal after ignoring the order of the symbol table (and the `ltmpN` section symbols). `ELEPHC_ASM_VERIFY_KEEP=1` keeps both objects of an order-only difference for `nm`/`cmp` |
| `ELEPHC_ASM_TRACE` | `1` or a file path | No flag; reports each in-tree assembly and each fallback to `as` with its reason, on stderr or appended to the file |
| `ELEPHC_LIBSYSTEM` | `sdk` | No flag; links macOS arm64 executables against the real SDK `libSystem.tbd` instead of the cached flat stub (see [Tail: assemble and link](compilation-pipeline.md#tail-assemble-and-link)) |
| `ELEPHC_LIBSYSTEM_VERIFY` | `1` | No flag; links against the real SDK and the flat stub and fails the build if the two outputs differ beyond `LC_UUID` and the code-signature blob |
| `ELEPHC_LIBSYSTEM_TRACE` | `1` or a file path | No flag; reports each link that used the flat stub and each fallback to the real SDK with its reason, on stderr or appended to the file |
| `ELEPHC_NATIVE_CACHE` | absolute or invocation-relative directory | Native artifact/source cache root |
| `ELEPHC_RUNTIME_CACHE_DIR` | absolute or invocation-relative directory | Prepared runtime objects only (default `$XDG_CACHE_HOME/elephc`); REPL hosts and `elephc test` outputs stay under the cache root |
| `ELEPHC_BRIDGE_CACHE` | absolute or invocation-relative directory | Bridge bundle cache (default `$XDG_CACHE_HOME/elephc/bridges`) |
| `ELEPHC_BRIDGE_BUNDLE_URL` | `https://` or `file://` location | Where `elephc bridges fetch` and the library download release bundles (default: the version's GitHub release) |
| `ELEPHC_BRIDGE_OFFLINE` | `1` (any non-empty value but `0`) | Refuses bundle downloads |
| `ELEPHC_TOKEN_VIEW` | `text`, `off`, `0` | No flag; forces the legacy text parser view for `TOKEN_PARSE` validation. Supported sources otherwise use the source-spanned token view, with automatic fallback for unsupported shapes. The embedded tokenizer also reads it at runtime in compiled programs. |
| `ELEPHC_NATIVE_CC` | executable | Host or explicit cross C compiler fallback |
| `ELEPHC_NATIVE_AR` | executable | Host or explicit cross archiver fallback |
| `ELEPHC_NATIVE_RANLIB` | executable | Host or explicit cross archive indexer fallback |
| `ELEPHC_NATIVE_CC_<TARGET_ENV>` | executable | Target-specific C compiler; takes precedence over the unsuffixed value |
| `ELEPHC_NATIVE_AR_<TARGET_ENV>` | executable | Target-specific archiver; takes precedence over the unsuffixed value |
| `ELEPHC_NATIVE_RANLIB_<TARGET_ENV>` | executable | Target-specific archive indexer; takes precedence over the unsuffixed value |
| `ELEPHC_CMAKE` | executable file | No flag; the CMake binary the managed libzip recipe runs when the named file exists (default: the first `cmake` on `PATH`). See [Native dependencies](native-dependencies.md) |
| `ELEPHC_WARN_UNREBUILDABLE_BRIDGE` | any non-empty value | None; opts into a diagnostic |

A bridge archive found outside the build's own output directory cannot be
refreshed there, which is normal for a compiler unpacked from a CI archive but
also what a custom `build.target-dir` looks like. Setting
`ELEPHC_WARN_UNREBUILDABLE_BRIDGE` reports each such archive once, and only when
its sources are newer than it.

`TARGET_ENV` is the uppercase target with hyphens replaced by underscores, such
as `LINUX_AARCH64`. All three tool overrides are required for a non-host target.

A build that links the probe (`--instrument`, `--apm`) also reads these. They
have no flag:

| Variable | Values | Effect |
|---|---|---|
| `ELEPHC_PROBE_KEY` | 64 hex characters | The build key, in place of a random one per build |
| `ELEPHC_BUILD_ID` | text, one line | The build's label in what it reports, which marks [deploys](../beyond-php/apm.md#deploys); defaults to the git checkout's short commit |
| `SOURCE_DATE_EPOCH` | Unix seconds | The build's time in that identity, for reproducible builds |

The variables in this table are read by the **compiler**. A separate family,
`ELEPHC_INI_<directive>`, is read by the **compiled binary** at run time — see
[Runtime overrides](#runtime-overrides-elephc_ini_).

`--with-fileinfo` force-links the optional fileinfo bridge and retains its PHP
functions and `finfo` class for dynamic eval. Declare the managed `libmagic`
package first with `elephc native add libmagic`; the package also installs the
managed `pcre2` dependency used for magic regular expressions. Its compiled
database is embedded in the resulting program.

`--with-ftp` force-links the optional FTP bridge and retains the 36 `ftp_*`
functions and the `FTP\Connection` class for dynamic eval. The bridge is pure
Rust and needs no native package. See [FTP](../php/ftp.md).

`--with-readline` force-links the optional readline bridge and retains the 13
`readline*` functions for dynamic eval. The bridge is a pure-Rust line editor and
needs no native package. See [Readline](../php/readline.md).

## PHP extension SDK selection

`--emit phpext` requires a native PHP 8.5 development SDK on Linux x86_64,
Linux aarch64 or macOS aarch64. iOS extension output is rejected. It produces
`<source-stem>.so`, including a Mach-O bundle with that suffix on macOS.
Exported parameters and returns need explicit type declarations; null defaults
need an explicit nullable type such as `?int`. `#[Export] final` classes expose
constructors, public methods, typed properties and public class constants.
Repeat `--export-constant NAME` to select global or namespaced constants; a
constant-only module is valid.

| Environment variable | Default | Meaning |
| --- | --- | --- |
| `ELEPHC_PHPEXT_PHP_CONFIG` | `php-config` on PATH | Selects the real host headers and interpreter. |
| `ELEPHC_PHPEXT_PHP_BINARY` | `php-config --php-binary` | Explicit matching interpreter when the SDK reports `NONE`, or when selecting a particular installation. |
| `ELEPHC_PHPEXT_MODULE_NAME` | source stem | Validated lowercase module identifier. |
| `ELEPHC_PHPEXT_MODULE_VERSION` | compiler version | Validated module version token. |
| `CC` | `cc` | C compiler command and flags, parsed without shell evaluation. |

Headers and interpreter must agree on the complete PHP version, module API,
build ID, ZTS mode, debug mode and integer width. A small generated extension
must load successfully before the compiler uses that SDK. No extension is
installed into PHP's configuration or extension directory.

See [PHP extensions](../beyond-php/phpext.md) for supported signatures,
ownership, request isolation and lifecycle testing.
