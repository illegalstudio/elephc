---
title: "Using elephc from Rust"
description: "Compile PHP from a Rust program with the elephc library API: sources, options, artifacts, diagnostics and failures."
sidebar:
  order: 10
---

The `elephc` crate is the compiler itself, usable as a library. A Rust program can compile PHP
from a file or from a string into every artifact the command line produces: an executable, a
static library, a shared library or a PHP extension. It can also stop after checking, after
EIR lowering or after writing the assembly.

A library compilation never prints and never exits the process. Warnings and notes come back
in the result, and a failure comes back as an error value.

## Adding the dependency

Depend on a released version, or on the repository. `<version>` stands for the release you
build against, such as the latest one listed on
[crates.io](https://crates.io/crates/elephc) or on the
[releases page](https://github.com/illegalstudio/elephc/releases):

```toml
[dependencies]
elephc = "<version>"
# or: elephc = { git = "https://github.com/illegalstudio/elephc", tag = "v<version>" }
```

The compiler is published with the nine crates it builds with, all at its own version and
required exactly, so one `elephc` version always compiles with the same parser, contracts and
runtime pieces. The crates.io compiler downloads the
[bridge bundle](../internals/bridge-bundles.md) of its release when a program needs a bridge.
A compiler built from a git checkout builds the host's bridges from that checkout instead, and
takes other targets' bridges from `Bridges::Directories` (see
[Bridge libraries](#bridge-libraries)): a release tag points at the commit before the release's
version bump, so its sources do not name the release's version.

The machine that runs the compilation needs the same tools as the command line: the system
assembler and C toolchain (`as`, `cc`/`ld`, or Xcode's tools on macOS). `Compiler::preflight()`
reports whether they are present for the configured target and artifact kind, without compiling:

```rust
let preflight = elephc::Compiler::new().preflight();
for problem in preflight.problems() {
    eprintln!("{} ({}): {}", problem.role, problem.tool, problem.problem.as_deref().unwrap_or(""));
}
```

A present tool can still be the wrong one (another architecture, a broken install), so a ready
preflight means a build can start, not that it will succeed.

## A first compilation

```rust
use elephc::{ArtifactKind, CompileOptions, Compiler, Source};

fn main() -> Result<(), elephc::CompileFailure> {
    let compiler = Compiler::with_options(
        CompileOptions::new()
            .artifact(ArtifactKind::Executable)
            .output_dir("build"),
    );
    let output = compiler.build(&Source::code("<?php echo 'Hello from PHP', PHP_EOL;"))?;
    for diagnostic in &output.diagnostics {
        eprintln!("{diagnostic}");
    }
    println!("built {}", output.artifact.unwrap().display());
    Ok(())
}
```

## Sources

| Constructor | Meaning |
|---|---|
| `Source::file(path)` | A PHP file on disk, compiled as `elephc build path` compiles it. |
| `Source::code(text)` | PHP text held in memory, compiled as if it were `main.php` in the current directory. |
| `Source::code_at(text, path)` | PHP text compiled as if it were the file at `path`. |

The path of in-memory code decides what a file's location would: relative `include` and
`require` targets, `__FILE__` and `__DIR__`, the project's `elephc.toml` and `composer.json`, and,
without an output directory, where the outputs go. The file itself does not need to exist.

## Where the compilation stops

`Compiler::compile(&source, mode)` takes a `Mode`; each mode also has a shorthand method.

| Mode | Method | Command line | Result |
|---|---|---|---|
| `Mode::Check` | `check` | `elephc check` | Parses and type-checks; writes nothing. |
| `Mode::Ir` | `emit_ir` | `--emit ir` | The EIR text, in `CompileOutput::ir`; writes nothing. |
| `Mode::Assembly` | `emit_assembly` | `--emit asm` | Writes the assembly for the configured artifact kind. |
| `Mode::Build` | `build` | `elephc build` | Assembles and links the configured artifact. |

## Options

`CompileOptions` starts from the defaults of a plain `elephc build` for the host, and each
method sets one option.

| Method | Command line |
|---|---|
| `target(Target::parse("linux-aarch64")?)` | `--target` |
| `artifact(ArtifactKind::StaticLibrary)` | `--emit exe\|staticlib\|cdylib\|phpext` |
| `output_dir(dir)` | (outputs are written into `dir`, named after the source; created when missing) |
| `output_file(path)` | `-o` |
| `php_version("8.4")` | `--php-version` |
| `capability("pdo")` | `--with-<name>` |
| `define("FEATURE")` | `--define` |
| `ini("memory_limit", "256M")` | `--ini` |
| `heap_size(bytes)` | `--heap-size` |
| `php_only(true)` | `--php-only` |
| `semantic_profile(SemanticProfile::all())` | `--strict` |
| `strict_locals(true)` | `--strict-locals` |
| `link_library(name)`, `link_path(dir)`, `framework(name)` | `-l`, `-L`, `--framework` |
| `export_constant(name)` | `--export-constant` |
| `optimize_ir(false)` | `--ir-opt=off` |
| `debug_info(true)`, `keep_symbols(true)` | `--debug-info`, `--keep-symbols` |
| `source_map(true)` | `--source-map` |
| `timings(true)` | `--timings` (durations land in `CompileOutput::timings`) |
| `gc_stats(true)`, `heap_debug(true)` | `--gc-stats`, `--heap-debug` |
| `web(true)` | `--web` |
| `web_isolation(WebIsolation::Pool)` | `--web-isolation` |
| `web_application_lifecycle(true)` | `--web-lifecycle application` |
| `instrument(Instrument::All)`, `instrument(Instrument::Only(names))` | `--instrument`, `--instrument=NAMES` |
| `counters(true)` | `--counters` |
| `apm(true)`, `apm_collector(addr)`, `apm_transaction(name)` | `--apm`, `--apm-collector`, `--apm-transaction` |
| `strict_opcache(true)` | `--strict-opcache` |
| `report_generics(true)` | `--report-generics` (the report lands in `diagnostics` as notes) |
| `project_manifest(true)` | (read the project as the command line does; see below) |
| `bridges(Bridges::...)` | (where bridge libraries are found; see below) |
| `cache_dir(dir)` | `ELEPHC_RUNTIME_CACHE_DIR` (prepared runtime objects) |
| `native_cache_dir(dir)` | `ELEPHC_NATIVE_CACHE` (managed native packages) |
| `bridge_cache_dir(dir)` | `ELEPHC_BRIDGE_CACHE` (bridge bundles) |
| `bridge_bundle_url(url)` | `ELEPHC_BRIDGE_BUNDLE_URL` (where bundles are downloaded from) |
| `php_config(path)` | `ELEPHC_PHPEXT_PHP_CONFIG` (the PHP SDK of a PHP extension build) |

`--null-repr` and `--regalloc` are codegen experiments with no library option, and the
presentation flags (`--quiet`, `--color`, `--ascii`) have nothing to control: a library
compilation prints nothing.

Import `SemanticProfile` and `StrictFeature` from `elephc::semantics` to select
individual guarantees. For example, `SemanticProfile::all().with(StrictFeature::Locals, false)`
matches `--strict --no-strict-locals`.

### The project manifest

The command line reads the project around the source: `elephc.toml` (`[ini]`, `[monitoring]`,
`[apm]`) and the PHP version the project declares in `composer.json` or `.php-version`. A library
compilation reads none of them unless `project_manifest(true)` is set, so its result depends
only on its options. Without it, and without `php_version`, the compiler uses the profile the
command line falls back to when a project declares none.

### Bridge libraries

Programs that use PDO, cURL, XML, hashing and the other `--with-<name>` capabilities link a
bridge library: a Rust static archive (`libelephc_<name>.a`) built for the target. The command
line finds them next to its executable or in its build tree. A library compilation never looks
there, nor at the `ELEPHC_<NAME>_LIB_DIR` variables: the program embedding the compiler is not
the compiler, and what it links must not depend on where it runs from. Instead
`CompileOptions::bridges` chooses:

| Choice | Where archives come from |
|---|---|
| `Bridges::Auto` (default) | When the compiler was built from its source tree (a git or path dependency) and the target is the host: that tree's Cargo output, built on demand like the command line does in a checkout. A missing or stale bridge is built in the tree's `target/elephc-library-bridges`, never in the target directory of a Cargo build that runs the library from a `build.rs`, whose lock that build holds. Otherwise `Bridges::Release`. |
| `Bridges::Release` | The [bridge bundle](../internals/bridge-bundles.md) published with this compiler's release for the target: from the bundle cache, downloaded and verified the first time a program needs it. |
| `Bridges::Offline` | The same bundle, from the cache only. |
| `Bridges::directory(dir)`, `Bridges::Directories(dirs)` | Only these directories, in order. They hold the archives for the compilation's target; nothing is built. |
| `Bridges::Disabled` | None. |

A program that needs a bridge that is not available fails with `FailureKind::MissingBridge`,
naming the archive and the directories searched, or why the bundle could not be used.
Programs that use no bridge never look for one, and never touch the bundle cache.

A bundle exists only for a released compiler: its manifest names the compiler build that
packed it, and a compiler built from other sources (a git dependency on an untagged
commit, a local change) refuses it before downloading. Such a compiler builds the bridges
from its source tree for the host, or takes them from `Bridges::Directories`.

`Compiler::fetch_bridges()` installs the bundle of the configured target ahead of a build
and returns a `BridgeBundle` with its directory and archive paths. A `build.rs` that
builds a static library from PHP uses it to link the bridges the library needs into the
host program:

```rust
let compiler = elephc::Compiler::with_options(
    elephc::CompileOptions::new().artifact(elephc::ArtifactKind::StaticLibrary),
);
let bundle = compiler.fetch_bridges()?;
println!("cargo:rustc-link-search=native={}", bundle.directory.display());
```

The two caches the compiler writes default to the command line's: prepared runtime objects under
`ELEPHC_RUNTIME_CACHE_DIR` or `~/.cache/elephc`, managed native packages (`elephc native`) under
`ELEPHC_NATIVE_CACHE` or `~/.cache/elephc/native`. `cache_dir` and `native_cache_dir` replace
them for one compilation.

### Option checks

Options the command line refuses together are refused here with the same message, as a
`FailureKind::Configuration` failure. The command line's test-harness environment overrides
(`ELEPHC_NULL_REPR`, `ELEPHC_REGALLOC`, `ELEPHC_IR_OPT`) do not apply to library compilations.

## Results

A successful compilation returns a `CompileOutput`:

| Field | Content |
|---|---|
| `artifact` | The executable, library or PHP extension. |
| `header` | The C header of a static or shared library. |
| `assembly` | The assembly file of an assembly-only run. |
| `source_map`, `object`, `build_key` | The source map, the object kept for debug information, the key of a monitored build. |
| `ir` | The EIR text of `Mode::Ir`. |
| `diagnostics` | Warnings, deprecations and notes. |
| `timings` | Phase durations, when `timings(true)` is set. |

A failure is a `CompileFailure` with a `kind` and the `diagnostics` raised before it, the error
first. `failure.error()` returns that error; its `file`, `line` and `column` locate it in the PHP
source, and `rendered()` (or `Display`) gives the text the command line prints.

When the compiler knows the command that fixes the failure, `failure.recovery` carries it as
data: a managed native package the program needs and the project does not declare gives
`Recovery { command: "elephc native add pcre2", directory: Some(<project or source dir>) }`.
Its `Display` is the paste-ready form, `cd -- <directory> && <command>`. A bundle that is
not cached under `Bridges::Offline` gives `elephc bridges fetch --target <target>`.

| `FailureKind` | Cause |
|---|---|
| `Source` | The PHP source is invalid. |
| `Configuration` | The options or the project manifest cannot work together. |
| `Io` | A file could not be read or written. |
| `Toolchain` | The assembler, linker, SDK or another external tool failed or is missing. |
| `MissingBridge` | A bridge library the program needs was not found. |
| `NativeDependency` | A managed native package is missing or unusable. |
| `Backend` | Code generation failed. |
| `Internal` | A compiler bug: the panic was caught and reported instead of unwinding into the caller. |

## Threads and repeated compilations

Every compilation runs on a thread of its own, started by `compile` and joined before it
returns, so nothing one compilation decides (target, PHP profile, strict mode) carries over to
the next. A program can compile from several threads at once; give each compilation its own
output location, as two builds writing the same files would overwrite each other.

## Stability

Only the items exported at the crate root (`Compiler`, `CompileOptions`, `Source`, `Target`,
`ArtifactKind`, `Bridges`, `BridgeBundle`, `WebIsolation`, `Instrument`, `Mode`, `CompileOutput`,
`Diagnostic`, `Severity`, `CompileFailure`, `FailureKind`, `Recovery`, `Preflight`, `ToolCheck`)
follow semantic versioning. The other public modules of the crate are compiler
internals, public for the compiler's own integration tests, and change in any release; they are
hidden from the crate's generated documentation.

To fit the crates.io size limit, the published crate leaves out the comments of those internal
modules and the compiler's unit tests. Every line keeps its number, so a file and line reported
by the published compiler point at the same place in the repository sources of its release tag,
which keep them.

## Examples

Two standalone Cargo projects in the repository use the library:

- `examples/rust-embedding/` runs a toolchain preflight, reports a source error as a value,
  builds and runs an executable from in-memory code, and builds a static library from a file.
- `examples/rust-embedding-staticlib/` compiles a PHP file into a static library from its
  `build.rs` and calls the exported function from Rust through the generated C ABI
  (`elephc_init`, the export, `elephc_shutdown`), with `elephc` only as a build dependency.
