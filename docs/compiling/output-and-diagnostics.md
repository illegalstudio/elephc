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
to PHP source positions. The sidecar is a versioned JSON document with function
ranges, assembly labels, opcode-tagged line mappings, and a PHP-line inverse
index — see [Source maps](source-maps.md) for the schema contract.

```bash
elephc build --emit-asm --source-map hello.php
```

### `--debug-info`

Embeds DWARF debug information in the generated assembly — a line table and one
`DW_TAG_subprogram` per PHP function, derived from the same source markers that
drive `--source-map`. Standard debuggers (lldb, gdb) and profilers then map
compiled code back to PHP lines without any custom tooling. On macOS a `.dSYM`
bundle is produced next to the binary:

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

### Diagnostic stream and `display_errors`

Compiled programs follow PHP's CLI default: `display_errors=1` writes the display
copy of warnings, notices, deprecations, and uncaught reports to **stdout**, while
fatal termination still exits non-zero. Compile-time `--ini display_errors=stderr`
or a runtime `ini_set('display_errors', 'stderr')` routes the display copy to
stderr; `display_errors=0` suppresses it. Under `--web`, the display copy is
written through the response output layer, just as PHP's web SAPI does, so set
`display_errors=0` for production responses. The `--gc-stats` and `--heap-debug`
reports below always use stderr.

The runtime fatals that reproduce a php message follow the same decision: the
uncaught-exception report, the `Allowed memory size ... exhausted` report, the
`ob_start()`-inside-an-output-handler fatal, the call-stack overflow fatal and the
`sprintf()` family's argument-count and format fatals go to
stdout (or the `--web` response body) for `display_errors=1`, to stderr for
`display_errors=stderr`, and are not printed for `display_errors=0`; the exit status
is 255 in every case, and a runtime `ini_set('display_errors', ...)` made before the
fatal is honoured. Except for the call-stack overflow (the stack is already exhausted, so
no user code can run), these fatals record the error for `error_get_last()` (`E_ERROR`,
the message, and the last published file and line) and run the
`register_shutdown_function()` callbacks; what a callback prints is ordinary output, and
the memory-exhaustion report discards the open output buffers first, as php does. The
`sprintf()` fatals are not yet catchable `ValueError` / `ArgumentCountError` throwables and
print a fixed message rather than php's per-call text. elephc-specific
internal fatals (heap debug, buffer bounds, null pointer, unhandled `match`, ...) are
not php messages and always write to stderr.

### `log_errors` and `error_log`

`log_errors` (default `0`, as php's CLI without an ini file) writes one log line per
warning, notice, deprecation and fatal, independently of `display_errors`, in php's format:
`PHP Warning:  msg in FILE on line N` (two spaces after the colon, no leading blank line).
A fatal's line carries the whole report, including the `Stack trace:` block and the
`  thrown in ...` line, for the uncaught-exception, memory-exhaustion, synthesised and
call-stack-overflow fatals alike. `error_reporting()` and `@` silence the log exactly like the
display copy. When both copies go to stderr (`display_errors=stderr`), the log line comes first.

`error_log` picks the destination: empty (the default) is stderr (never the stdout or `--web`
response body); a path appends each message to that file behind php's
`[12-Dec-2026 13:12:39 UTC] ` prefix (the zone is the default timezone id; stderr is used
if the file cannot be opened); the literal `syslog` calls `syslog(3)` with ident `php`,
`LOG_PID` and `LOG_USER`, and priorities `LOG_ERR` (fatals), `LOG_WARNING`, `LOG_NOTICE`
and `LOG_INFO` (deprecations). Both settings can be given at compile time (`--ini
log_errors=1 --ini error_log=/var/log/app.log`, or `[ini]` in `elephc.toml`) and changed at run
time with `ini_set()` / `ini_restore()`; `ini_get()` reports them. Under `--web` each request
starts from the compiled values again, and an uncaught exception that reaches the `--web`
catch-all is logged (`PHP Fatal error:  Uncaught ...`) before the 500 is answered. Messages are
never truncated (php 8 has no `log_errors_max_len`), and a newline inside a message does not end
the record early. `ini_restore('display_errors')` republishes the runtime display mode like
`ini_set()`. php's CLI shows no duplicate suppression when stderr is a terminal (measured with
`php -n` on a pty), so none is emulated. Known difference: the web catch-all's log copy carries
`#0 {main}` as its trace, not the frames of the throw site.

### Locations inside `eval()`

A diagnostic raised by code the eval interpreter runs reports php's eval location: the file is
`FILE(N) : eval()'d code` (`N` is the line of the `eval()` call, nested evals chain as
`FILE(2) : eval()'d code(3) : eval()'d code`) and the line is the one inside the evaluated
string. This applies to warnings (undefined variable, undefined array key, `trigger_error`),
`error_get_last()` and the arguments of a user error handler. The interpreter publishes the line
once per source line, and the previous location is restored when the eval returns or throws.
The default display of an eval diagnostic starts with the same blank line as php's. Known
Exceptions created by eval code carry the same file and line (`getFile()`, `getLine()`, the
uncaught report). `debug_print_backtrace()`, `debug_backtrace()` and the fatal reports that walk
the live call chain list `FILE(N) : eval()'d code(LINE): f()` frames and the `FILE(N): eval()`
frame like php. Known differences: `getTrace()`/`getTraceAsString()` are empty and an uncaught
exception that escapes an eval no longer has its frames (the chain is unwound before the report),
and a builtin that fails inside eval does not get its own synthetic `#0` frame.

### `--gc-stats`

Compiles the program so it prints allocation and free counters to stderr when it
exits — useful when debugging reference-counting and ownership behavior.

```bash
elephc build --gc-stats heavy.php
./heavy
```

Combined with `--web`, the server never reaches the process-exit report, so the
counters are printed to stderr after every handled request instead. In default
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
