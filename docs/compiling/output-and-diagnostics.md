---
title: "Output formats and diagnostics"
description: "Choosing what the compiler produces (executable, PHP module, C library, assembly, IR) and the flags that inspect or instrument a compile."
sidebar:
  order: 6
---

By default `elephc` produces a native executable. These flags change the output
artifact or stop the pipeline early to inspect an intermediate stage, plus the
diagnostics that instrument a compile or the resulting program.

## Output artifacts

### `--emit`

Selects the kind of artifact to produce.

```bash
elephc build --emit executable app.php   # default: a native binary
elephc build --emit phpext module.php    # a module loaded by real PHP 8.5
elephc build --emit cdylib lib.php       # a C-ABI shared library
elephc build --emit staticlib lib.php    # a C-ABI static archive
```

Accepted values and aliases:

| Value | Aliases | Produces |
|---|---|---|
| `executable` | `exe`, `bin` | A standalone native binary. |
| `phpext` | - | A PHP 8.5 module (`.so`) loaded with `extension=...`. |
| `cdylib` | `dylib`, `shared` | A C-ABI shared library (`.dylib`/`.so`). |
| `staticlib` | `static`, `lib` | A C-ABI static archive (`.a`). |

The inline forms such as `--emit=cdylib` also work. `--emit lib` is an alias of
`staticlib`, not `cdylib`. The `cdylib` and `staticlib` forms emit the same
C-ABI exports and generated header; see
[Shared Libraries (cdylib)](../beyond-php/cdylib.md) for the boundary contract
and the static-linking distinction. `phpext` instead emits Zend handlers and no
header; see [PHP extensions](../beyond-php/phpext.md) for its host SDK and type
contract.

### `--emit-asm`

Writes the generated assembly next to the source and stops before runtime-object
preparation, native assembly, or linking. No assembler for the selected target
is required. Useful for inspecting exactly what the backend produced.

```bash
elephc build --emit-asm hello.php
```

### `--emit-ir`

Prints the EIR (elephc's intermediate representation) textual form to stdout and
stops before code generation. Because it runs after the
[EIR optimization passes](optimization.md#eir-optimization-passes), it reflects
the optimized IR; combine with [`--no-ir-opt`](optimization.md#eir-optimization-passes)
to see the unoptimized form.

```bash
elephc build --emit-ir hello.php
elephc build --emit-ir --no-ir-opt hello.php
```

See [The EIR Design](../internals/the-ir.md) for how to read the output.

### `elephc check` and `--check`

Runs lexing, parsing, name resolution, and type checking, then reports errors
and warnings without writing assembly or a binary. When the source contains
`#[Export]`, it additionally lowers EIR and runs the cdylib call-graph safety
validator, so `--check` cannot report a false success for a library whose
export reaches a fatal or opaque path.

```bash
elephc check hello.php
elephc build --check hello.php   # same analysis
```

`elephc check` is `build` in analysis-only mode: it accepts the same options, and the
same combinations are refused.

`--emit-ir`, `--emit-asm`, and `--check` are mutually exclusive.

### `--source-map`

Emits a `.map` sidecar file next to the generated assembly, mapping assembly back
to PHP source positions. The version 3 JSON document carries the physical
`sources` table, function ranges, assembly labels, opcode-tagged line mappings,
and a per-source PHP-line inverse index — see [Source maps](source-maps.md) for
the schema contract. Included and autoloaded files keep their own source id and
path.

```bash
elephc build --emit-asm --source-map hello.php
```

### `--debug`

Builds the artifact half of the native debugger preset:

```bash
elephc --debug hello.php
```

It implies `--debug-info`, keeps the symbol table, disables EIR optimization,
and skips the AST passes that can erase source-mapped statements (constant
folding, propagation, dead-code elimination and unreachable-declaration
pruning). Library emits are refused: a process entry point is required.

It writes `hello.edbg.json`, a versioned source/function/site/local metadata
document, and embeds the same JSON behind `elephc_debug_metadata` /
`elephc_debug_metadata_len` (see [Debug metadata](debug-metadata.md)).

The generated code checks a one-byte flag per source-line transition and calls
the preserving `elephc_debug_site` hook only when that site is armed. Set
`ELEPHC_DEBUG_SITES=1` when running the debug binary to arm every site and dump
the per-site counters to stderr:

```text
elephc-debug-site: 12 1
elephc-debug-sites: total=36 sites=36 frame=0xffffda55dab0
```

Without the environment variable the flags stay zero: the hook is not called,
the dump is silent, and the program behaves normally.

`elephc debug <source>` builds and launches the interactive session: without
`--break` it stops at the first executed site; with `--break FILE:LINE` it stops
at that line. `bt` walks the activation stack from the current frame through its
callers, and `frame <index>` selects a caller for `locals` and `p`. `next` steps
over calls, `step` enters them, and `finish` returns to the caller. Locals are
read from the selected frame and formatted read-only: scalars, strings,
indexed/associative arrays and reference cells are displayed with their children.

`elephc debug --dap <source>` serves the Debug Adapter Protocol on stdio for IDE
clients; the program's stdout is redirected to stderr so the protocol stream
stays clean. `elephc debug --attach <socket>` connects to a debug binary that
was started with `ELEPHC_DEBUG_DAP_LISTEN`. Breakpoints verify the on-disk source
hash, and launch-mode `pause` stops at the next executed site. See
[DAP adapter](dap.md). Monitor call capture is a later stage.
`--debug` remains the correct artifact to inspect with `lldb`/`gdb`.

### `--debug-info`

Embeds DWARF debug information in the generated assembly — a line table, one
`.file` per physical source (including included and autoloaded files), and one
`DW_TAG_subprogram` per PHP function, derived from the same source markers that
drive `--source-map`. Standard debuggers (lldb, gdb) and profilers then map
compiled code back to the correct PHP file and line without any custom tooling.
On macOS a `.dSYM` bundle is produced next to the binary:

```bash
elephc build --debug-info hello.php
lldb ./hello   # breakpoints and backtraces resolve to hello.php lines
```

`--debug-info` and `--source-map` compose: the first serves standard DWARF
consumers, the second serves tools that want the richer JSON schema.
PHP function ranges exclude native exception-cleanup callbacks. Generator source
locations describe the coroutine body; its allocation constructor and entry
wrapper are compiler-generated helpers, not additional PHP debug subprograms.
Inline eval registration helpers preserve the enclosing PHP function's text
section, including when emitting native callable invokers on Linux.

## Compile-time diagnostics

On an interactive terminal, each compilation phase starts as a spinner. When
the phase finishes, elephc keeps its action-oriented label with a checkmark and
elapsed time, then starts the next phase on a new line. Non-interactive output
and `--quiet` keep the compact plain output without progress lines.

### Diagnostic locations

Errors and warnings name the physical file, line and column they come from:

```text
error[main.php:3:1]: Undefined variable: $x
error[main.php:2:1]: Required file not found: 'missing.php'
warning[src/Helpers.php:14:9]: Unreachable code
```

The file is the entry file as given on the command line, or the included or
autoloaded file that holds the statement, so a diagnostic in a large autoloaded
tree points at the right file. The entry path is registered before frontend and
autoload processing, so early autoload warnings name it too. A position whose
source file is not known (a compiler-synthesized node) prints `kind[line:col]`,
and a diagnostic with no source position at all (some whole-program checks)
prints `kind: message`.
Profile `note[…]` lines keep their `note[line:col]` form.

### `--quiet` / `-q`

Disables live and completed progress lines and forces unstyled plain output. It
does not suppress compiler errors, warnings, or the final success line. Timing
tables requested with `--timings` still print, using ASCII borders.

```bash
elephc build --quiet hello.php
```

### `--timings`

Prints a bordered timing table to stderr in addition to the interactive
completed-phase lines. It uses friendly phase labels, adaptive millisecond or
second durations, percentage shares, and a total row. Interactive terminals
use Unicode box drawing; non-interactive output and `--quiet` use ASCII borders
without styling.

```bash
elephc build --timings hello.php
```

```text
Compiler timings
┌────────────────────────────────┬───────────┬────────┐
│ Phase                          │  Duration │  Share │
├────────────────────────────────┼───────────┼────────┤
│ Reading source                 │   0.54 ms │   0.0% │
│ Checking types                 │ 155.70 ms │   1.4% │
│ ...                            │       ... │    ... │
│ Optimizing EIR                 │    2.78 s │  25.1% │
│ Generating native code         │    6.66 s │  60.1% │
├────────────────────────────────┼───────────┼────────┤
│ Total                          │   11.08 s │ 100.0% │
└────────────────────────────────┴───────────┴────────┘
```

### `--mascotte`

Prints elephc's built-in ASCII mascot and one randomly selected quote before
normal help, diagnostic, or compilation output.

```bash
elephc build --mascotte hello.php
```

## Runtime diagnostics

These flags instrument the **compiled program**, not the compiler.

### `--gc-stats`

Compiles the program so it prints allocation and free counters to stderr when it
exits — useful when debugging reference-counting and ownership behavior.

```bash
elephc build --gc-stats heavy.php
./heavy
GC: allocs=120 frees=120
GC collector: runs=2 collected=7 live=0 peak=4096 last_collected=3 last_duration_ns=18420 last_before=4096 last_after=1024 last_trigger=explicit
GC runs: 2
GC run 1: collected=4 duration_ns=12000 before=4096 after=2048 trigger=automatic
GC run 2: collected=3 duration_ns=18420 before=4096 after=1024 trigger=explicit
```

The `GC:` line is the allocation/free contract used by existing tooling. The
separate `GC collector:` line reports the cycle collector: total productive
`runs`, cumulative reclaimed graph nodes, live/peak heap bytes, and the most
recent productive pass (`last_collected`, duration in nanoseconds, live memory
before/after, and whether PHP called `gc_collect_cycles()` explicitly or an
automatic safe point ran it). `GC runs:` then prints one row per productive run
in execution order, with the same fields plus the row index; up to 256 rows are
retained and excess runs are counted on a `GC runs dropped:` line. Empty passes
do not replace the last productive run.

Combined with `--web`, the server never reaches the process-exit report, so the
counters are printed to stderr after every handled request instead. The
per-run `GC runs:` table is omitted for web sessions; the aggregate line and
`last_*` fields remain process-wide, so under `--web` they describe the most
recent productive pass, not a per-request slice. In default
`worker` isolation, a growing `allocs - frees` gap across requests handled by the
same worker indicates a per-request leak. In `pool`, the counters belong to each
persistent handler child and lines from several children may interleave. In
`request`, each disposable child exits after one response, so compare the
single-request result rather than looking for a cross-request trend.

### `--heap-debug`

Enables runtime heap verification in the compiled program: double-free
detection, bad-refcount checks, and free-list corruption checks. Slower, but
invaluable when chasing memory bugs.

```bash
elephc build --heap-debug heavy.php
./heavy
```

See [Memory Model](../internals/memory-model.md) and
[The Runtime](../internals/the-runtime.md) for what these report on.
