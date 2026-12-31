---
title: "Library mode internals"
description: "How the compiler runs inside another Rust program: returned failures, collected diagnostics, one thread per compilation, and the shared option checks."
sidebar:
  order: 22
---

The `elephc` binary and the library API ([Using elephc from Rust](../compiling/rust-library.md))
run the same pipeline. This page explains what makes that pipeline embeddable: it returns its
failures and messages instead of printing them and exiting, and it keeps each compilation's
state apart from the next.

## One pipeline, two front ends

`src/pipeline.rs` compiles one entry. Every stage that can fail returns a
`PipelineResult` (`src/pipeline/outcome.rs`):

- `PipelineFailure::Compile(CompileError)` for a diagnostic tied to the PHP source;
- `PipelineFailure::Message { kind, text, plain, recovery }` for everything else, where `text`
  is exactly what the command line prints, `plain` an optional shorter text for library callers
  (without the command line's usage hint), `kind` the public `FailureKind`, and `recovery` the
  optional command that resolves the failure (the public `Recovery`; the command line prints it
  inside `text`);
- `PipelineOutcome { mode, files, phases, notes }` on success, listing every file written.

The command-line entry points (`pipeline::compile`, `compile_repl`, `compile_test`) pass the
result to `finish_cli_run`, which prints the EIR text of `--emit ir`, or renders the failure
with `PipelineFailure::report_to_terminal` and exits with status 1. Those are the only places on
the compile path that exit the process, and the rendered text is the one each former exit site
printed, so `tests/cli_tests.rs` sees the same output.

The library calls `pipeline::run_for_library`, which uses `EntryKind::Library { text, output }`:
`text` is in-memory source compiled under the entry's logical path, `output` the base path
every output name derives from (the source's file name inside the requested output directory).

The linker helpers follow the same rule. `linker::assemble`, `archive`, `run_tool` and the Apple
SDK lookup return their diagnostic as a `String`, and a failed linker run becomes
`LinkError::Tool { message }`. The backend maps each to a `FailureKind` (`Toolchain`, `Io`,
`MissingBridge`, `NativeDependency`, `Backend`, `Configuration`).

## Collected diagnostics

Warnings and notes do not go to stderr directly. They go through `src/errors/sink.rs`:

- `errors::report_warning` hands structured warnings to `sink::collect_warning`;
- every other compile-path line (profile notes, linker notes, `--report-generics`, the probe
  build fingerprint, manifest warnings) uses `sink::emit_line(severity, text)`.

In terminal mode both print exactly as before. While a `CollectGuard` from
`sink::begin_collecting()` is alive on the thread, they are stored instead, and
`progress` and `CompileTimings::report` stay silent. External tools follow suit:
`linker::run_tool` and `status_capturing_when_collecting` capture the tool's output and attach
it to the failure, or report it as a warning line, instead of forwarding it to stderr.

A new message on the compile path must use the sink. An `eprintln!` there reaches the standard
error of whatever program embeds the compiler.

## One thread per compilation

The compiler keeps much of its per-compilation state in thread-locals: the target, the PHP
profile and INI overrides (`codegen_support::compilation_context`), strict mode, the optimizer's
active contexts, the parser's anonymous-class and namespace state, the source-path registry of
`Span`, and more (about ninety). A command-line run compiles once and exits, so most of them are
set at the start of a compilation and never reset.

`Compiler::compile` therefore starts a thread for every compilation and joins it before
returning. The thread begins with every thread-local at its initial value and drops them all
when it ends, so nothing one compilation sets is visible to the next, and compilations on
different threads never share state. Inside the thread the compilation runs under
`with_compiler_stack` (the stack grows on demand, as on the command line) and `catch_unwind`, so
a compiler panic becomes `FailureKind::Internal` with the messages collected before it.

The process-wide statics that remain are immutable caches (parsed preludes, the builtin
registry), counters that only need to be unique (temporary directory and include temporary
names), and terminal state that is not used while messages are collected (`progress`,
`terminal_style`). The include-temporary counter makes hidden local names differ between two
compilations in one process; the programs behave the same.

## Options shared with the command line

`CompileOptions::to_cli_config` (`src/api/options.rs`) builds the same `CliConfig` the command
line parses, spelling out every field so a new command-line setting does not compile until the
library decides how to expose it. The rules that refuse option combinations live in
`cli::check_build_combination`, the capability names in `cli::try_apply_capability`, the heap
bounds in `cli::check_heap_size`; both front ends call them, so they refuse the same
combinations with the same messages. `every_build_flag_has_an_option` lists each flag of
`elephc build --help` with the option that covers it or the reason it has none.

The project manifest (`elephc.toml`, and the PHP version a project declares) is read by the
library only when `project_manifest(true)` is set; the command line always reads it. Both use
`entry::try_apply_project_ini`, `entry::try_apply_project_monitoring` and
`cli::resolve_project_php_profile`.

## Locating bridge archives

`linker::locator` holds the compilation's `BridgeLocator` in a thread-local the pipeline sets
from `CliConfig::bridge_locator` before any link work. Every lookup in `linker::bridges`
(`BridgeStaticlib::archive_path`, the curl-aware magician archive, `bridge_archive` for hosted
extensions) consults it first:

| Locator | Set by | Lookup |
|---|---|---|
| `Discover` | the command line | the `ELEPHC_<NAME>_LIB_DIR` override, the executable's directory and `lib/`, the build tree, then `cargo build` in a checkout found from `CARGO_MANIFEST_DIR`, the working directory or the executable. An installed bundle of the compilation's target joins the search: first for another target, after the build tree for the host (`locator::command_line_bundle`, looked up once per compilation) |
| `SourceTree` | `Bridges::Auto`, host target, compiler built from a tree with its bridge crates | the tree's `target/{debug,release}` (or `CARGO_TARGET_DIR`), then `cargo build` in that tree only; no environment override, working directory or executable path |
| `Bundle` | `Bridges::Auto` otherwise, `Bridges::Release`, `Bridges::Offline` | the release bundle of the target, installed by `bundles::ensure` on first need and kept for the compilation; a bridge the target's bundle does not carry, or a bundle that cannot be used, is `LinkError::Bundle` |
| `Directories` | `Bridges::Directories` | the given directories in order; no override, no build |
| `Unavailable` | `Bridges::Disabled` | none: `LinkError::MissingBridge` without searching |

The runtime-object directory (`runtime_cache::set_object_dir_override`), the native-package
cache root (`BackendInputs::native_cache_dir`, resolved through
`native_deps::resolve_for_compilation_in_cache`) and the PHP SDK of an extension build
(`BackendInputs::php_config`, resolved by `phpext::php_config_path`) follow the same rule:
`None` on the command line, which keeps the environment-derived defaults.

`Compiler::preflight` (`src/api/preflight.rs`) looks up the tools a build would start, on `PATH`
and without running them: the target's assembler (`clang` for iOS) and link driver, `ar` for a
static library, the Apple SDK through `linker::apple_sdk_path` (the same `xcrun` lookup the link
uses), and `php-config` (the `php_config` option, else the same environment lookup) plus the C compiler
for a PHP extension.
