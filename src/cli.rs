//! Purpose:
//! Owns exact top-level command dispatch plus compiler-option parsing and target selection.
//! Routes `elephc build` and `elephc check` to the compiler and requires an explicit command.
//!
//! Called from:
//! - `crate::entry::run()` before invoking `crate::pipeline::compile()`.
//!
//! Key details:
//! - Only an exact `args[1]` of `build`, `check`, `native`, `extension`, `repl`, `monitor`,
//!   `test`, or `help` selects a command; a bare invocation prints the command summary,
//!   and anything else besides the global information flags is rejected, with the
//!   rewritten `elephc build` command for a legacy compile invocation.
//! - Exits immediately on invalid CLI state so later stages receive normalized options.

use std::collections::HashSet;
use std::process;

pub(crate) use crate::codegen::Emit;
use crate::codegen::WebIsolation;
use crate::codegen::platform::Target;
use crate::native_deps::{native_help, parse_native_args, NativeCommand, NativeParseOutcome};

/// The bridge crates `--with-monitoring` turns on.
///
/// They are also the two the `--with-<name>` surface must not offer by name.
/// Both are ordinary bridges, so the accepted set — derived from the bridge
/// table — would list `instrument` and `probe` for free, and the error text for
/// a mistyped capability would advertise the two names this whole flag exists to
/// retire. Naming them once here keeps the flag and its exclusion from drifting
/// apart.
pub(crate) const MONITORING_BRIDGES: [&str; 2] = ["instrument", "probe"];

/// Non-bridge runtime capabilities accepted by `--with-<name>`. `mysqli` is not
/// a bridge of its own: it force-injects the mysqli prelude, which links the
/// shared `elephc_pdo` archive (and never injects the PDO classes).
const RUNTIME_CAPABILITY_FLAGS: &[&str] = &["regex", "mysqli"];

/// Short usage line shown after build/check parameter errors, alongside the scoped help hint.
/// The full categorized reference lives in `COMPILE_HELP`.
pub(crate) const USAGE: &str = "Usage: elephc build|check [OPTIONS] <source-file>";

/// Compiler package version embedded into the binary by Cargo.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// ASCII mascot printed by `--mascotte`, embedded at compile time (not read
/// from a filesystem path — the original source file lives outside this
/// repo, on one contributor's machine, and wouldn't exist anywhere else).
const MASCOTTE_ART: &str = "        _ooOoo_
       o8888888o
       (| -_- |)
       0\\  =  /0
     ___/`---'\\___
  .'  \\\\|     |//  '.
  / \\\\|||  :  |||// \\
  \\  '-.\\\\___//.-'  /
   '-._   '-'   _.-'
     `-.______.-'
        `=---='";

/// Fixed pool of zen/developer quotes `--mascotte` picks from at random.
const ZEN_QUOTES: &[&str] = &[
    "There is no cloud, just someone else's computer.",
    "It works on my machine.",
    "The best code is no code at all.",
    "Premature optimization is the root of all evil.",
    "Simplicity is the ultimate sophistication.",
    "The obstacle is the path.",
    "First, solve the problem. Then, write the code.",
    "A bug in production is worth two in the backlog.",
    "When in doubt, print it out.",
    "Silence is also an answer — usually a segfault.",
];

/// Returns true if `--mascotte` appears anywhere in the argument list.
pub(crate) fn wants_mascotte(args: &[String]) -> bool {
    args.iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--mascotte")
}

/// Prints the ASCII mascot and a randomly chosen quote. The index comes from
/// the current time's sub-second microseconds — good enough for a cosmetic
/// banner, no `rand` dependency needed.
///
/// `run` sends its own stdout to the launched program, so the banner moves to
/// stderr there; every other command keeps the historical stdout banner.
pub(crate) fn print_mascotte(to_stderr: bool) {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_micros())
        .unwrap_or(0);
    let quote = ZEN_QUOTES[(micros as usize) % ZEN_QUOTES.len()];
    let paint = |role, text: &str| {
        if to_stderr {
            crate::terminal_style::paint_err(role, text)
        } else {
            crate::terminal_style::paint(role, text)
        }
    };
    let banner = format!(
        "{}\n\n  {}\n",
        paint(crate::terminal_style::Role::Brand, MASCOTTE_ART),
        paint(crate::terminal_style::Role::Muted, &format!("\"{quote}\""))
    );
    if to_stderr {
        eprint!("{banner}");
    } else {
        print!("{banner}");
    }
}

/// Returns true if `-h` or `--help` appears on elephc's own arguments, before
/// any standalone `--` that separates a launched program's arguments. Help wins
/// regardless of position or what else was passed alongside it (e.g.
/// `elephc build --check --help app.php` still shows help).
fn wants_help(args: &[String]) -> bool {
    args.iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| a == "-h" || a == "--help")
}

/// Returns true if `-V` or `--version` appears before a standalone `--`.
fn wants_version(args: &[String]) -> bool {
    args.iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| a == "-V" || a == "--version")
}

/// Returns true if `--print-capabilities` appears before a standalone `--`.
fn wants_capabilities(args: &[String]) -> bool {
    args.iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| a == "--print-capabilities")
}

/// Short command summary shown by a bare `elephc`, `elephc --help`, or
/// `elephc help`.
///
/// This answers "what can elephc do?" and deliberately omits per-command flags:
/// the full `build`/`check` reference lives in [`COMPILE_HELP`], and every other
/// command owns its help text.
pub(crate) const HELP: &str = concat!("Usage: elephc <COMMAND> [OPTIONS]
       elephc help [COMMAND]
       elephc build [OPTIONS] <source-file>
       elephc check [OPTIONS] <source-file>

A PHP-to-native AOT compiler
Version: ", env!("CARGO_PKG_VERSION"), "

BUILD:
  build <source-file>     Compile a tagged .php or tagless .lfc source file
  run <source-file>       Build, then run with arguments after `--`
  check <source-file>     Analyze a source file only, no codegen
  test [PATH]             Compile and run the test suite under PATH, default `tests`
  repl                    Interactive PHP through eval

OBSERVE:
  monitor <TARGET>        Profile a program built with --instrument, a binary,
                          or a running service's address
  apm <TARGET>            Monitor per-route transactions (monitor --apm)
  trace stitch <LOG>...   Correlate service logs into distributed traces

MANAGE:
  native <COMMAND>        Native dependency management
  extension <COMMAND>     Hosted PHP extension management
  bridges <COMMAND>       Fetch, locate and prune bridge bundles
  capabilities            List the optional capabilities this binary can link
  doctor                  Diagnose the toolchain and nearest project manifest
  init [PATH]             Write an elephc.toml template (`--force` to overwrite)
  help [COMMAND]          Show this help, or the full reference for one command

GLOBAL:
  --color WHEN            Color output: auto (default), always, never
  --ascii                 Use ASCII glyphs and table borders instead of Unicode
  -h, --help              Show this help
  -V, --version           Print the version
  --print-capabilities    List the optional capabilities this binary can link

Examples:
  elephc build app.php
  elephc run app.php -- --verbose
  elephc build --with pdo,crypto app.php
  elephc capabilities
  elephc apm 127.0.0.1:9411 --key shop.key

Run `elephc help <command>` for the full reference of one command.
");

/// Scoped help for the top-level `apm` shorthand.
pub(crate) const APM_HELP: &str = "Usage: elephc apm <target> [OPTIONS]
       elephc apm --listen <host:port> --key <file> [OPTIONS]

Monitor transactions instead of profiling. This is shorthand for
`elephc monitor --apm ...`; every monitor option is accepted.

Options:
  --live                  Refresh the table until interrupted
  --duration SECONDS      Stop after SECONDS
  --store DIR             Persist counters between runs
  --serve HOST:PORT       Serve the dashboard
  --key FILE              Build key for a remote service
  --route LABEL           Label the local run's route
  --alert RULE            Alert rule (repeatable)
  -h, --help              Show this help

Run `elephc monitor --help` for the full monitor reference.
";

/// Scoped help for the top-level `run` shorthand.
pub(crate) const RUN_HELP: &str = "Usage: elephc run [OPTIONS] <source-file> [-- <program-args>...]

Compile an executable and run it immediately. Build options are the same as
`elephc build`; arguments after the standalone `--` are passed to the program
as `$argv` entries (with the executable as `$argv[0]`).

The process exit status is the program's own. A web, library, phpext, analysis
or inspection build is rejected because there is no standalone program to run.

Examples:
  elephc run app.php
  elephc run app.php -- --verbose input.txt
  elephc run -o build/app app.php -- serve 8080
";

/// Scoped help for the top-level `trace` shorthand.
pub(crate) const TRACE_HELP: &str = "Usage: elephc trace stitch [OPTIONS] <LOG>...

Correlate the per-request logs of services built with `--web --instrument`
into distributed traces. This is shorthand for
`elephc monitor --stitch <LOG> ...`.

Options:
  --html FILE             Write a self-contained waterfall
  --otlp URL              Post spans to an OTLP/HTTP collector
  --prometheus FILE       Write per-service stats in text exposition format
  -h, --help              Show this help

Run `elephc monitor --help` for every trace and export option.
";

/// Scoped help for the `capabilities` command.
pub(crate) const CAPABILITIES_HELP: &str = "Usage: elephc capabilities

List the optional capabilities this binary can link, one tab-separated line
per capability: `<kind>\\t<name>[\\t<archive>...][\\tnative:<package>...]`.
`--print-capabilities` is the flag spelling of the same report.
";

/// Scoped help for `elephc doctor`.
pub(crate) const DOCTOR_HELP: &str = "Usage: elephc doctor

Check the host toolchain (assembler, linker, C compiler), then report whether the
nearest elephc.toml was found. A missing tool exits 1; a missing project
manifest is an optional note because one-off builds do not need one.
";

/// Scoped help for `elephc init`.
pub(crate) const INIT_HELP: &str = "Usage: elephc init [PATH] [--force]

Write an elephc.toml template to PATH (default: ./elephc.toml). An existing
file is protected unless --force is passed.
";

/// Full `build`/`check` option reference shown by `elephc build --help`,
/// `elephc check --help`, and `elephc help build`.
///
/// `{CAPABILITIES}` is substituted by `compile_help_text()` from the capability
/// tables rather than written out here. The list used to be literal, and it was
/// wrong: it never gained `iconv`, so help advertised a smaller compiler than the
/// one the user had, while the typo error beside it — derived from the table —
/// listed it correctly. Print this const directly and that comes back.
pub(crate) const COMPILE_HELP: &str = concat!("Usage: elephc build [OPTIONS] <source-file>
       elephc check [OPTIONS] <source-file>

Compile a tagged .php or tagless .lfc source file to a native artifact.
The binary is placed next to the source file, named after the source without
its extension. `elephc check` runs the same analysis and writes nothing.

Arguments:
  <source-file>           Tagged .php or tagless .lfc source file

Modes:
  --web                   Compile as a prefork HTTP server
  --web-isolation MODE    worker (default) | pool | request; requires --web
  --web-lifecycle MODE    request (default) | application; application requires worker isolation
  --strict-php            Reject elephc extensions in tagged PHP source; .lfc remains extension-enabled
  --strict-locals         Make an incompatible local retype (e.g. int then string) a compile error instead of a warning

Output:
  --check                 Type-check only, no codegen; `elephc check` is the same
                          (mutually exclusive with --emit ir/asm and --emit-ir/--emit-asm)
  --emit-ir               Alias for --emit ir
  --emit-asm              Alias for --emit asm
  --emit KIND             Output kind: executable (default) | cdylib | staticlib | phpext |
                          ir (print EIR) | asm (write assembly)
                          Aliases: exe/bin | dylib/shared | static/lib (`lib` is staticlib)
  -o, --output PATH       Write the final artifact to PATH (not valid with --check/ir/asm)
  --export-constant NAME  Export a declared constant in phpext output (repeatable)

Target:
  --target TARGET         macos-aarch64 | ios-arm64 | ios-sim-arm64 |
                          linux-aarch64 | linux-x86_64 (default: host)
  --php-version VERSION   8.0 through 8.6 (detected; fallback: 8.5)

Codegen:
  --heap-size BYTES       Fixed heap size in bytes (default: 134217728)
  --null-repr MODE        tagged (default) | sentinel
  --regalloc MODE         linear (default) | stack
  --ir-opt on|off         EIR optimization passes (default: on; --no-ir-opt is an alias for --ir-opt=off)
  --gc-stats              Print GC statistics at exit
  --counters              Embed per-function call counters (BSS) and print exact call
                          counts to stderr at exit
  --instrument            Embed the profiling capability, dormant until `elephc monitor`
                          asks. Local/--exact captures report exact wall time,
                          allocations, retained objects, DB queries/wait, outgoing
                          network operations/wait and calls, rooted at {main}; file
                          I/O is not measured. A service's
                          default answer is sampled CPU time. Inlined functions
                          fold into their caller (as with --counters).
  --instrument=NAMES      Embed it for the named functions only (comma list; trailing
                          `*` matches by prefix; name `{main}` for the top-level root;
                          or use @file with one name per line)
  --apm                   Embed transaction monitoring alone, without the profiler: a
                          --web service counts with --apm, a library or a program
                          built with --apm-collector counts from its start. Also
                          allowed for a library --emit kind
  --with-monitoring       Alias for --instrument (all functions)
  --with-monitoring=NAMES Alias for --instrument=NAMES
  --with-apm              Alias for --apm
  --apm-collector HOST:PORT
                          Send the transaction counters to `elephc monitor --apm
                          --listen HOST:PORT` (implies --apm unless
                          --instrument is given)
  --apm-transaction CLASS::METHOD
                          Count each call of a method as a transaction of its own,
                          named after it (repeatable; FUNCTION for a function)
  --heap-debug            Enable heap debug instrumentation
  --define SYMBOL         Define a symbol for `ifdef` conditional compilation (also -D SYMBOL, -DSYMBOL)
  --ini KEY=VALUE         Bake an INI directive override (memory_limit, OPcache, mbstring startup)
  --strict-opcache        Throw when opcache_invalidate() targets AOT-frozen code

Linking:
  --link LIB, -l LIB      Extra library to link
  --link-path DIR, -L DIR Extra library search path
  --framework NAME        macOS framework to link
  --with CAP[,CAP...]     Force optional capabilities (comma list; repeatable)
  --with-NAME             Force one optional capability (repeatable)
                          Accepted: {CAPABILITIES}

Diagnostics:
  --timings               Show a per-phase timing table on stderr
  --report-generics       Summarize monomorphized generic instantiations per
                          template on stderr
  --quiet, -q             Suppress progress lines (diagnostics stay colorized)
  --color WHEN            Color output: auto (default), always, never
  --ascii                 Use ASCII glyphs and table borders instead of Unicode
  --source-map            Emit a .map source map alongside the assembly
  --debug-info            Embed DWARF line info for debuggers
  --keep-symbols          Keep the symbol table (stripped by default; for profilers)

Information:
  -h, --help              Print this build/check reference and exit
  -V, --version           Print version and exit
  --print-capabilities    List the optional capabilities this binary can link, and
                          the bridge archives each needs, as tab-separated lines
  --mascotte              Print an ASCII mascot and a random quote before output
");

/// Configuration derived from command-line arguments, passed to the compile pipeline.
/// Controls heap allocation size, debug output, code generation options, and linking behavior.
pub(crate) struct CliConfig {
    pub(crate) filename: String,
    pub(crate) heap_size: usize,
    /// Whether `--heap-size` was supplied explicitly, so a later project `[ini]`
    /// `memory_limit` may grow the arena but must not silently exceed an explicit cap.
    pub(crate) heap_size_explicit: bool,
    pub(crate) gc_stats: bool,
    /// Embed per-function call counters and print exact counts to stderr at exit.
    pub(crate) counters: bool,
    /// Embed exact per-function instrumentation (enter/exit timing + edges);
    /// prints an exact profile to stderr at exit. Inlined functions fold into
    /// their caller, exactly as with `--counters`.
    pub(crate) instrument: crate::codegen::Instrumentation,
    pub(crate) heap_debug: bool,
    /// Opt-in: make the one documented OPcache divergence (D5) LOUD instead of silent.
    ///
    /// Code compiled into the binary cannot be evicted, so `opcache_invalidate()` on a
    /// manifest member can never do what the caller is asking for. Off (the default) it
    /// reports success exactly as reference PHP does; on, it throws so a program that
    /// RELIES on invalidation fails loudly rather than silently running stale code.
    pub(crate) strict_opcache: bool,
    pub(crate) emit_ir: bool,
    pub(crate) null_repr: crate::codegen::NullRepr,
    pub(crate) emit_asm: bool,
    pub(crate) emit: Emit,
    /// Exact final-artifact path from `-o`/`--output`, when supplied.
    pub(crate) output: Option<String>,
    /// Case-sensitive source constants explicitly selected for a PHP extension.
    pub(crate) export_constants: Vec<String>,
    pub(crate) check_only: bool,
    pub(crate) emit_timings: bool,
    pub(crate) emit_source_map: bool,
    /// Print a per-template summary of monomorphized generic instantiations on stderr.
    pub(crate) report_generics: bool,
    pub(crate) emit_debug_info: bool,
    /// Keep the symbol table in the linked executable; it is stripped by default.
    pub(crate) keep_symbols: bool,
    pub(crate) regalloc_linear: bool,
    pub(crate) ir_opt: bool,
    pub(crate) target: Target,
    /// PHP compatibility profile used by version-dependent language/runtime
    /// surfaces. Session behavior under `--web` currently consumes it.
    pub(crate) php_version: crate::web_prelude::PhpVersion,
    /// Where [`Self::php_version`] came from, so the compiler can distinguish a profile the
    /// user chose from one it assumed. Reported by `php_profile::report`.
    pub(crate) php_version_provenance: crate::php_profile::Provenance,
    pub(crate) extra_link_libs: Vec<String>,
    pub(crate) extra_link_paths: Vec<String>,
    pub(crate) extra_frameworks: Vec<String>,
    pub(crate) defines: HashSet<String>,
    /// Accept only PHP-compatible constructs: elephc extensions (`ptr`, `buffer<T>`,
    /// `packed class`, `extern`, `ifdef`, extension builtins) become compile errors.
    pub(crate) strict_php: bool,
    /// Make an incompatible local retype (e.g. a variable assigned `int` then
    /// later `string`) a compile error instead of a warning.
    pub(crate) strict_locals: bool,
    pub(crate) web: bool,
    /// Process-isolation architecture baked into a `--web` executable.
    pub(crate) web_isolation: WebIsolation,
    /// Retain a typed application between requests in worker isolation.
    pub(crate) web_application: bool,
    /// Optional capabilities the user force-enabled with `--with-<name>` (short
    /// names such as `"pdo"` or `"regex"`). Bridge names force-link their
    /// staticlib; runtime capabilities enable their helper/native requirements.
    /// Crates with a PHP-surface prelude also force that prelude's injection.
    /// `--with-web` is folded into `web` instead, since it aliases `--web`.
    pub(crate) with_crates: HashSet<String>,
    /// Where the transaction counters are sent (`--apm-collector host:port`).
    pub(crate) apm_collector: Option<String>,
    /// Methods and functions counted as transactions (`--apm-transaction`).
    pub(crate) apm_transactions: Vec<String>,
    /// Route and command patterns counted, and only them (`[apm] include` in `elephc.toml`).
    pub(crate) apm_include: Vec<String>,
    /// Route and command patterns never counted (`[apm] exclude` in `elephc.toml`).
    pub(crate) apm_exclude: Vec<String>,
    /// Suppresses live/completed progress and bridge-library "Linking" event lines,
    /// forcing plain output regardless of whether stderr is a terminal.
    /// Errors, warnings, and the final success line are unaffected.
    pub(crate) quiet: bool,
    /// Compile-time INI directive overrides from repeated `--ini <key>=<value>` flags, in
    /// the order supplied (last-wins per key is resolved downstream). OPcache settings feed
    /// its compatibility surface. Programs using mbstring also initialize its shared engine
    /// from mbstring directives and effective core encoding defaults. General INI routing
    /// remains separate; unknown keys are retained without becoming compiler errors.
    pub(crate) ini_overrides: Vec<(String, String)>,
    /// Where bridge archives are looked for. The command line always discovers them; the
    /// library API chooses from its options.
    pub(crate) bridge_locator: crate::linker::BridgeLocator,
    /// The runtime-object cache directory, replacing `ELEPHC_RUNTIME_CACHE_DIR` and the user
    /// cache. Only the library API sets it.
    pub(crate) runtime_cache_dir: Option<std::path::PathBuf>,
    /// The managed native-package cache root, replacing `ELEPHC_NATIVE_CACHE` and the user
    /// cache. Only the library API sets it.
    pub(crate) native_cache_dir: Option<std::path::PathBuf>,
    /// The `php-config` of a PHP extension build, replacing `ELEPHC_PHPEXT_PHP_CONFIG` and
    /// `PATH`. Only the library API sets it.
    pub(crate) php_config: Option<std::path::PathBuf>,
}

/// One `elephc run` invocation: a build configuration plus the launched program's arguments.
pub(crate) struct RunCommand {
    pub(crate) config: CliConfig,
    pub(crate) program_args: Vec<String>,
}

/// One `elephc init` invocation.
pub(crate) struct InitCommand {
    pub(crate) path: String,
    pub(crate) force: bool,
}

/// A fully parsed build, run, REPL, test, monitoring, extension, native package, or help invocation.
pub(crate) enum Command {
    /// Text to print on stdout, produced by `elephc` with no command or `elephc help`.
    Help(String),
    /// One interactive eval session, or its isolated host build subprocess.
    Repl(crate::repl::ReplCommand),
    /// A source build selected by `elephc build`, or analysis only through `elephc check`.
    Build(CliConfig),
    /// A build followed immediately by running the produced executable.
    Run(RunCommand),
    /// One validated `elephc native` subcommand.
    Native(NativeCommand),
    /// One validated `elephc extension` hosted-extension command.
    PhpExt(crate::php_ext::cli::PhpExtCommand),
    /// One validated `elephc monitor` sampling invocation.
    Monitor(crate::monitor::MonitorCommand),
    /// One `elephc test` run: compile the suite under a path and run it.
    Test(crate::test_command::TestCommand),
    /// One `elephc doctor` toolchain/project report.
    Doctor,
    /// One validated `elephc bridges` bundle command.
    Bridges(crate::bundles::command::BridgesCommand),
    /// One `elephc init` manifest write.
    Init(InitCommand),
}

/// Dispatches exact top-level command names, `help` topics, a bare invocation's
/// command summary, and global information flags.
pub(crate) fn parse_args(args: &[String]) -> Command {
    // These two answers do not depend on the command, so they win in any position —
    // including over a malformed `--color` that a strict strip would reject.
    if wants_version(args) {
        println!("elephc {VERSION}");
        process::exit(0);
    }
    if wants_capabilities(args) {
        print!("{}", capability_report());
        process::exit(0);
    }
    // Global presentation flags are accepted on every command and parsed by
    // `terminal_style` before dispatch, so remove them before a command parser
    // can reject them as unknown. A help request keeps its reference even when
    // the presentation flags around it are malformed.
    let help_requested =
        wants_help(args) || args.get(1).map(String::as_str) == Some("help");
    let args = &strip_global_style_flags(args, !help_requested);
    if args.get(1).map(String::as_str) == Some("capabilities") {
        if wants_help(&args[2..]) {
            print_help_for("capabilities", &args[2..]);
        }
        if args.len() > 2 {
            eprint!("error: `elephc capabilities` takes no arguments.\n\n{CAPABILITIES_HELP}");
            process::exit(1);
        }
        print!("{}", capability_report());
        process::exit(0);
    }
    if args.get(1).map(String::as_str) == Some("help") {
        let allowed_trailing = |extra: &str| matches!(extra, "--all" | "-h" | "--help");
        if args.len() > 3 && !(args.len() == 4 && allowed_trailing(&args[3])) {
            eprintln!(
                "error: `elephc help` takes one command name, optionally followed by --all.\n\n\
                 Run 'elephc --help' to list commands."
            );
            process::exit(1);
        }
        let all = args[2..].iter().any(|arg| arg == "--all");
        let topic = if args.get(2).map(String::as_str) == Some("--all") {
            None
        } else {
            args.get(2).map(String::as_str)
        };
        return match help_for_with(topic, all) {
            Some(text) => Command::Help(text),
            None => {
                eprintln!(
                    "error: Unknown help topic '{}'.\n\nRun 'elephc --help' to list commands.",
                    topic.unwrap_or("")
                );
                process::exit(1);
            }
        };
    }
    if args.get(1).map(String::as_str) == Some("repl") {
        return match crate::repl::parse_args(&args[2..]) {
            Ok(command) => Command::Repl(command),
            Err(error) => {
                eprintln!("{error}\n\n{}", crate::repl::HELP);
                process::exit(1);
            }
        };
    }
    if args.get(1).map(String::as_str) == Some("test") {
        return match crate::test_command::parse_args(&args[2..]) {
            Ok(command) => Command::Test(command),
            Err(error) => {
                eprintln!("{error}\n\n{}", crate::test_command::HELP);
                process::exit(1);
            }
        };
    }
    if let Some(command @ ("build" | "check")) = args.get(1).map(String::as_str) {
        let mut build_args = Vec::with_capacity(args.len());
        build_args.push(args[0].clone());
        // `check` is `build` in analysis-only mode, so both share one parser and its validation.
        if command == "check" {
            build_args.push("--check".to_string());
        }
        build_args.extend_from_slice(&args[2..]);
        return Command::Build(parse_compile_args(&build_args));
    }
    if args.get(1).map(String::as_str) == Some("run") {
        if wants_help(&args[2..]) {
            print_help_for("run", &args[2..]);
        }
        if args.len() == 2 {
            fail_run("no source file given");
        }
        let split = args.iter().position(|arg| arg == "--");
        let build_end = split.unwrap_or(args.len());
        let mut build_args = vec!["elephc".to_string()];
        build_args.extend_from_slice(&args[2..build_end]);
        set_fail_context(Some("run"));
        let config = parse_compile_args(&build_args);
        set_fail_context(None);
        validate_run_config(&config);
        let program_args = split
            .map(|index| args[index + 1..].to_vec())
            .unwrap_or_default();
        return Command::Run(RunCommand {
            config,
            program_args,
        });
    }
    if args.get(1).map(String::as_str) == Some("bridges") {
        use crate::bundles::command::{parse_bridges_args, BridgesParseOutcome, BRIDGES_HELP};
        return match parse_bridges_args(&args[2..]) {
            Ok(BridgesParseOutcome::Command(command)) => Command::Bridges(command),
            Ok(BridgesParseOutcome::Help) => print_help_for("bridges", &args[2..]),
            Err(error) => {
                eprint!("{error}\n\n{BRIDGES_HELP}");
                process::exit(1);
            }
        };
    }
    if args.get(1).map(String::as_str) == Some("doctor") {
        if wants_help(&args[2..]) {
            print_help_for("doctor", &args[2..]);
        }
        if args.len() > 2 {
            eprint!("error: `elephc doctor` takes no arguments.\n\n{DOCTOR_HELP}");
            process::exit(1);
        }
        return Command::Doctor;
    }
    if args.get(1).map(String::as_str) == Some("init") {
        if wants_help(&args[2..]) {
            print_help_for("init", &args[2..]);
        }
        let mut path = crate::init::DEFAULT_MANIFEST.to_string();
        let mut force = false;
        let mut path_seen = false;
        for arg in &args[2..] {
            match arg.as_str() {
                "--force" => force = true,
                value if value.starts_with('-') => {
                    eprint!("error: unknown init option '{value}'.\n\n{INIT_HELP}");
                    process::exit(1);
                }
                _value if path_seen => {
                    eprint!("error: `elephc init` takes one optional path.\n\n{INIT_HELP}");
                    process::exit(1);
                }
                value => {
                    path = value.to_string();
                    path_seen = true;
                }
            }
        }
        return Command::Init(InitCommand { path, force });
    }
    if args.get(1).map(String::as_str) == Some("apm") {
        if wants_help(&args[2..]) {
            print_help_for("apm", &args[2..]);
        }
        let mut monitor_args = vec!["--apm".to_string()];
        monitor_args.extend_from_slice(&args[2..]);
        return match crate::monitor::parse_monitor_args(&monitor_args) {
            Ok(command) => Command::Monitor(command),
            Err(error) => {
                eprint!("{error}\n\n{APM_HELP}");
                process::exit(1);
            }
        };
    }
    if args.get(1).map(String::as_str) == Some("trace") {
        if wants_help(&args[2..]) {
            print_help_for("trace", &args[2..]);
        }
        if args.get(2).map(String::as_str) != Some("stitch") {
            eprint!(
                "error: `elephc trace` requires the `stitch` subcommand.\n\n{TRACE_HELP}"
            );
            process::exit(1);
        }
        let mut monitor_args = Vec::new();
        let mut logs = Vec::new();
        let mut index = 3;
        while index < args.len() {
            let arg = &args[index];
            if arg.starts_with('-') {
                let known = matches!(arg.as_str(), "--html" | "--otlp" | "--prometheus")
                    || ["--html=", "--otlp=", "--prometheus="]
                        .iter()
                        .any(|prefix| arg.starts_with(prefix));
                if !known {
                    eprint!("error: unknown trace option '{arg}'.\n\n{TRACE_HELP}");
                    process::exit(1);
                }
                monitor_args.push(arg.clone());
                if trace_option_takes_value(arg) {
                    index += 1;
                    let value = args.get(index).unwrap_or_else(|| {
                        eprint!("error: {arg} needs a value.\n\n{TRACE_HELP}");
                        process::exit(1);
                    });
                    if value.starts_with('-') {
                        eprint!("error: {arg} needs a value.\n\n{TRACE_HELP}");
                        process::exit(1);
                    }
                    monitor_args.push(value.clone());
                }
            } else {
                logs.push(arg.clone());
            }
            index += 1;
        }
        if logs.is_empty() {
            eprint!("error: `elephc trace stitch` needs at least one log file.\n\n{TRACE_HELP}");
            process::exit(1);
        }
        for log in logs {
            monitor_args.push("--stitch".to_string());
            monitor_args.push(log);
        }
        return match crate::monitor::parse_monitor_args(&monitor_args) {
            Ok(command) => Command::Monitor(command),
            Err(error) => {
                eprint!("{error}\n\n{TRACE_HELP}");
                process::exit(1);
            }
        };
    }
    if args.get(1).map(String::as_str) == Some("monitor") {
        return match crate::monitor::parse_monitor_args(&args[2..]) {
            Ok(command) => Command::Monitor(command),
            Err(error) => {
                eprint!("{error}\n\n{}", crate::monitor::MONITOR_USAGE);
                process::exit(1);
            }
        };
    }
    if args.get(1).map(String::as_str) == Some("extension") {
        use crate::php_ext::cli::{parse_php_ext_args, php_ext_help, PhpExtParseOutcome};
        return match parse_php_ext_args(&args[2..]) {
            Ok(PhpExtParseOutcome::Command(command)) => Command::PhpExt(command),
            Ok(PhpExtParseOutcome::Help(help)) => {
                crate::terminal_style::print_help(&help);
                process::exit(0);
            }
            Err(error) => {
                eprintln!("{error}\n\n{}", php_ext_help());
                process::exit(1);
            }
        };
    }
    if args.get(1).map(String::as_str) != Some("native") {
        // Information flags win in any position, as they do after `build`.
        if wants_help(args) {
            let all = args
                .iter()
                .take_while(|arg| arg.as_str() != "--")
                .any(|arg| arg == "--all");
            let text = if all {
                help_for_with(None, true).expect("global help is registered")
            } else {
                help_text()
            };
            crate::terminal_style::print_help(&text);
            process::exit(0);
        }
        match args.get(1) {
            Some(_) => fail_unknown_command(&unknown_command_message(args)),
            None => return Command::Help(help_text()),
        }
    }

    match parse_native_args(&args[2..]) {
        Ok(NativeParseOutcome::Command(command)) => Command::Native(command),
        Ok(NativeParseOutcome::Help(help)) => {
            crate::terminal_style::print_help(&help);
            process::exit(0);
        }
        Err(error) => {
            eprintln!("{error}\n\n{}", native_help());
            process::exit(1);
        }
    }
}

/// Parses compilation arguments (`args[0]` program name, options and source after it)
/// into a normalized configuration. `elephc build` strips its command word first;
/// `repl` and `test` build the same layout for their host compilations.
pub(crate) fn parse_compile_args(args: &[String]) -> CliConfig {
    if args.len() < 2 {
        fail("no source file given");
    }
    if wants_help(args) {
        let all = args
            .iter()
            .take_while(|arg| arg.as_str() != "--")
            .any(|arg| arg == "--all");
        let text = if all {
            compile_help_text_all()
        } else {
            compile_help_text()
        };
        crate::terminal_style::print_help(&text);
        process::exit(0);
    }
    if wants_version(args) {
        println!("elephc {VERSION}");
        process::exit(0);
    }
    if wants_capabilities(args) {
        print!("{}", capability_report());
        process::exit(0);
    }

    let mut heap_size: usize = 134_217_728; // 128 MB, PHP's default memory_limit
    let mut heap_size_explicit = false;
    let mut gc_stats = false;
    let mut counters = false;
    let mut instrument = crate::codegen::Instrumentation::Off;
    let mut apm_collector: Option<String> = None;
    let mut apm_transactions: Vec<String> = Vec::new();
    let mut heap_debug = false;
    let mut strict_opcache = false;
    let mut emit_ir = false;
    let mut emit_asm = false;
    let mut emit = Emit::Executable;
    let mut output: Option<String> = None;
    let mut export_constants = Vec::new();
    let mut check_only = false;
    let mut emit_timings = false;
    let mut emit_source_map = false;
    let mut report_generics = false;
    let mut emit_debug_info = false;
    let mut keep_symbols = false;
    let mut filename_arg = None;
    let mut target = Target::detect_host();
    let mut php_version = crate::web_prelude::PhpVersion::default();
    let mut php_version_provenance = crate::php_profile::Provenance::Default;
    let mut extra_link_libs: Vec<String> = Vec::new();
    let mut extra_link_paths: Vec<String> = Vec::new();
    let mut extra_frameworks: Vec<String> = Vec::new();
    let mut defines: HashSet<String> = HashSet::new();
    let mut strict_php = false;
    let mut strict_locals = false;
    let mut web = false;
    let mut web_isolation = WebIsolation::default();
    let mut web_isolation_explicit = false;
    let mut web_application = false;
    let mut web_lifecycle_explicit = false;
    let mut quiet = false;
    let mut with_crates: HashSet<String> = HashSet::new();
    let mut ini_overrides: Vec<(String, String)> = Vec::new();
    let mut null_repr = match std::env::var("ELEPHC_NULL_REPR").as_deref() {
        Ok("tagged") => crate::codegen::NullRepr::Tagged,
        Ok("sentinel") => crate::codegen::NullRepr::Sentinel,
        _ => crate::codegen::NullRepr::default(),
    };
    // The register allocator is on by default; an env override lets the test
    // harness compile the whole suite under the stack fallback for comparison.
    let mut regalloc_linear = match std::env::var("ELEPHC_REGALLOC").as_deref() {
        Ok("stack") => false,
        Ok("linear") => true,
        _ => true,
    };
    // EIR optimization passes are on by default; an env override lets the test
    // harness or a benchmark compile with the IR pass driver disabled.
    let mut ir_opt = match std::env::var("ELEPHC_IR_OPT").as_deref() {
        Ok("off") => false,
        Ok("on") => true,
        _ => true,
    };

    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--heap-size" {
            i += 1;
            heap_size = parse_heap_size(&required_value(args, i, "Missing bytes after --heap-size"));
            heap_size_explicit = true;
        } else if let Some(val) = arg.strip_prefix("--heap-size=") {
            heap_size = parse_heap_size(val);
            heap_size_explicit = true;
        } else if arg == "--target" {
            i += 1;
            target = parse_required_target(args, i);
        } else if let Some(value) = arg.strip_prefix("--target=") {
            target = parse_target(value);
        } else if arg == "--php-version" {
            i += 1;
            php_version = parse_required_php_version(args, i);
            php_version_provenance = crate::php_profile::Provenance::Flag;
        } else if let Some(value) = arg.strip_prefix("--php-version=") {
            php_version = parse_php_version(value);
            php_version_provenance = crate::php_profile::Provenance::Flag;
        } else if arg == "--gc-stats" {
            gc_stats = true;
        } else if arg == "--counters" {
            counters = true;
        } else if let Some(spec) = arg.strip_prefix("--with-monitoring=") {
            apply_selective_instrumentation(
                spec,
                "--with-monitoring",
                &mut instrument,
                &mut with_crates,
            );
        } else if let Some(spec) = arg.strip_prefix("--instrument=") {
            apply_selective_instrumentation(spec, "--instrument", &mut instrument, &mut with_crates);
        } else if arg == "--apm-collector" || arg.starts_with("--apm-collector=") {
            let value = match arg.strip_prefix("--apm-collector=") {
                Some(value) => value.to_string(),
                None => {
                    i += 1;
                    args.get(i).cloned().unwrap_or_default()
                }
            };
            if let Err(error) = check_collector_address(&value) {
                fail(&format!("--apm-collector {value}: {error}"));
            }
            apm_collector = Some(value);
        } else if arg == "--apm-transaction" || arg.starts_with("--apm-transaction=") {
            let value = match arg.strip_prefix("--apm-transaction=") {
                Some(value) => value.to_string(),
                None => {
                    i += 1;
                    args.get(i).cloned().unwrap_or_default()
                }
            };
            if let Err(error) = crate::apm_prelude::check_transaction_target(&value) {
                fail(&format!("--apm-transaction {value}: {error}"));
            }
            apm_transactions.push(value);
        } else if arg == "--heap-debug" {
            heap_debug = true;
        } else if arg == "--strict-opcache" {
            strict_opcache = true;
        } else if arg == "--emit-ir" {
            emit_ir = true;
        } else if arg == "--emit-asm" {
            emit_asm = true;
        } else if arg == "--emit" {
            i += 1;
            apply_emit_choice(
                parse_required_emit(args, i),
                &mut emit,
                &mut emit_ir,
                &mut emit_asm,
            );
        } else if let Some(value) = arg.strip_prefix("--emit=") {
            apply_emit_choice(
                parse_emit_choice(value),
                &mut emit,
                &mut emit_ir,
                &mut emit_asm,
            );
        } else if arg == "-o" || arg == "--output" {
            i += 1;
            let path = required_value(args, i, &format!("Missing path after {arg}"));
            if path.is_empty() || path.starts_with('-') {
                fail(&format!("Missing path after {arg}"));
            }
            output = Some(path);
        } else if let Some(path) = arg.strip_prefix("--output=") {
            if path.is_empty() || path.starts_with('-') {
                fail("Missing path after --output");
            }
            output = Some(path.to_string());
        } else if arg == "--export-constant" {
            i += 1;
            let name = args.get(i).filter(|name| !name.is_empty() && !name.starts_with('-'))
                .unwrap_or_else(|| fail("--export-constant requires a constant name"));
            export_constants.push(name.clone());
        } else if let Some(name) = arg.strip_prefix("--export-constant=") {
            if name.is_empty() || name.starts_with('-') {
                fail("--export-constant requires a constant name");
            }
            export_constants.push(name.to_string());
        } else if arg == "--check" {
            check_only = true;
        } else if arg == "--timings" {
            emit_timings = true;
        } else if arg == "--source-map" {
            emit_source_map = true;
        } else if arg == "--report-generics" {
            report_generics = true;
        } else if arg == "--debug-info" {
            emit_debug_info = true;
        } else if arg == "--keep-symbols" {
            keep_symbols = true;
        } else if arg == "--quiet" || arg == "-q" {
            quiet = true;
        } else if arg == "--mascotte" {
            // Already handled in entry::run() before parse_args ran (so the banner
            // prints before --help/errors/compilation); recognized here only
            // so it isn't mistaken for an unknown flag.
        } else if arg == "--null-repr" {
            i += 1;
            null_repr = parse_null_repr(&required_value(args, i, "Missing mode after --null-repr"));
        } else if let Some(value) = arg.strip_prefix("--null-repr=") {
            null_repr = parse_null_repr(value);
        } else if arg == "--regalloc" {
            i += 1;
            regalloc_linear = parse_regalloc(&required_value(args, i, "Missing mode after --regalloc"));
        } else if let Some(value) = arg.strip_prefix("--regalloc=") {
            regalloc_linear = parse_regalloc(value);
        } else if arg == "--ir-opt" {
            i += 1;
            ir_opt = parse_ir_opt(&required_value(args, i, "Missing mode after --ir-opt"));
        } else if let Some(value) = arg.strip_prefix("--ir-opt=") {
            ir_opt = parse_ir_opt(value);
        } else if arg == "--no-ir-opt" {
            ir_opt = false;
        } else if arg == "--define" || arg == "-D" {
            i += 1;
            let symbol = required_value(args, i, &format!("Missing symbol after {arg}"));
            if symbol.starts_with('-') {
                fail(&format!("Missing symbol after {arg}"));
            }
            if let Err(message) = validate_define_symbol(&symbol) {
                fail(message);
            }
            defines.insert(symbol);
        } else if let Some(symbol) = arg.strip_prefix("-D") {
            if let Err(message) = validate_define_symbol(symbol) {
                fail(message);
            }
            defines.insert(symbol.to_string());
        } else if let Some(symbol) = arg.strip_prefix("--define=") {
            if let Err(message) = validate_define_symbol(symbol) {
                fail(message);
            }
            defines.insert(symbol.to_string());
        } else if arg == "--ini" {
            i += 1;
            let assignment = required_value(args, i, "Missing key=value after --ini");
            match parse_ini_assignment(&assignment) {
                Ok(entry) => ini_overrides.push(entry),
                Err(message) => fail(&message),
            }
        } else if let Some(assignment) = arg.strip_prefix("--ini=") {
            match parse_ini_assignment(assignment) {
                Ok(entry) => ini_overrides.push(entry),
                Err(message) => fail(&message),
            }
        } else if arg == "--link" || arg == "-l" {
            i += 1;
            extra_link_libs.push(required_value(
                args,
                i,
                &format!("Missing library name after {}", arg),
            ));
        } else if let Some(lib) = arg.strip_prefix("-l") {
            extra_link_libs.push(lib.to_string());
        } else if arg == "--link-path" || arg == "-L" {
            i += 1;
            extra_link_paths.push(required_value(args, i, &format!("Missing path after {}", arg)));
        } else if let Some(path) = arg.strip_prefix("-L") {
            extra_link_paths.push(path.to_string());
        } else if arg == "--framework" {
            i += 1;
            extra_frameworks.push(required_value(
                args,
                i,
                "Missing framework name after --framework",
            ));
        } else if arg == "--strict-php" {
            strict_php = true;
        } else if arg == "--strict-locals" {
            strict_locals = true;
        } else if arg == "--web" {
            web = true;
        } else if arg == "--web-lifecycle" {
            i += 1;
            web_application = parse_web_lifecycle(&required_value(
                &args, i, "Missing mode after --web-lifecycle (expected request|application)",
            ));
            web_lifecycle_explicit = true;
        } else if let Some(value) = arg.strip_prefix("--web-lifecycle=") {
            web_application = parse_web_lifecycle(value);
            web_lifecycle_explicit = true;
        } else if arg == "--web-isolation" {
            i += 1;
            web_isolation = parse_web_isolation(&required_value(
                args,
                i,
                "Missing mode after --web-isolation (expected: worker, pool, request)",
            ));
            web_isolation_explicit = true;
        } else if let Some(value) = arg.strip_prefix("--web-isolation=") {
            web_isolation = parse_web_isolation(value);
            web_isolation_explicit = true;
        } else if let Some(name) = arg.strip_prefix("--with-") {
            apply_capability(name, &mut web, &mut instrument, &mut with_crates);
        } else if arg == "--with" {
            i += 1;
            let value = required_value(args, i, "Missing capability after --with");
            if value.starts_with('-') {
                fail("Missing capability after --with");
            }
            apply_capability_list(&value, &mut web, &mut instrument, &mut with_crates);
        } else if let Some(value) = arg.strip_prefix("--with=") {
            apply_capability_list(value, &mut web, &mut instrument, &mut with_crates);
        } else if arg == "--instrument" {
            instrument = crate::codegen::Instrumentation::All;
            with_crates.extend(MONITORING_BRIDGES.iter().map(|s| s.to_string()));
        } else if arg == "--apm" {
            with_crates.insert("probe".to_string());
        } else if arg.starts_with('-') && arg != "-" {
            fail(&format!("Unknown flag: {}", arg));
        } else if filename_arg.is_some() {
            fail(&format!(
                "Unexpected argument '{}': exactly one source file is accepted",
                arg
            ));
        } else {
            filename_arg = Some(arg.clone());
        }
        i += 1;
    }

    let filename = match filename_arg {
        Some(filename) => filename,
        None => fail("no source file given"),
    };
    // A collector to send to, or transactions to count, need the counters.
    if apm_collector.is_some() || !apm_transactions.is_empty() {
        with_crates.insert("probe".to_string());
    }
    if let Err(message) = check_build_combination(&BuildCombination {
        emit_ir,
        emit_asm,
        check_only,
        has_output: output.is_some(),
        target,
        emit,
        has_export_constants: !export_constants.is_empty(),
        web,
        probe: with_crates.contains("probe"),
        instrumented: !matches!(instrument, crate::codegen::Instrumentation::Off),
        web_isolation,
        web_isolation_explicit,
        web_lifecycle_explicit,
        web_application,
    }) {
        fail(&message);
    }

    // With no explicit `--php-version`, take the profile the project already declares. Every
    // source is optional at every level, so a lone `.php` file still resolves to the default
    // without needing a manifest — see `php_profile::resolve`.
    if php_version_provenance == crate::php_profile::Provenance::Default {
        (php_version, php_version_provenance) = resolve_project_php_profile(&filename);
    }

    let mut config = CliConfig {
        filename,
        heap_size,
        heap_size_explicit,
        gc_stats,
        counters,
        instrument,
        heap_debug,
        strict_opcache,
        emit_ir,
        null_repr,
        emit_asm,
        emit,
        output,
        export_constants,
        check_only,
        emit_timings,
        emit_source_map,
        report_generics,
        emit_debug_info,
        keep_symbols,
        regalloc_linear,
        ir_opt,
        target,
        php_version,
        php_version_provenance,
        extra_link_libs,
        extra_link_paths,
        extra_frameworks,
        defines,
        strict_php,
        strict_locals,
        web,
        web_isolation,
        web_application,
        with_crates,
        apm_collector,
        apm_transactions,
        apm_include: Vec::new(),
        apm_exclude: Vec::new(),
        quiet,
        ini_overrides,
        bridge_locator: crate::linker::BridgeLocator::Discover,
        runtime_cache_dir: None,
        native_cache_dir: None,
        php_config: None,
    };
    apply_startup_memory_limit(&mut config, false);
    config
}

/// Rejects build modes that do not produce a standalone program `run` can launch.
fn validate_run_config(config: &CliConfig) {
    if config.check_only || config.emit_ir || config.emit_asm {
        fail_run("elephc run needs an executable; --check, --emit ir and --emit asm are not valid");
    }
    if config.emit != Emit::Executable {
        fail_run("elephc run needs an executable; library and PHP extension emits are not valid");
    }
    if config.web {
        fail_run("elephc run cannot launch a web server; use `elephc build --web`");
    }
    if config.target != Target::detect_host() {
        fail_run("elephc run executes on the host; use `elephc build --target` for another target");
    }
}

/// Reports an invalid `run` build configuration with its scoped help.
fn fail_run(message: &str) -> ! {
    eprint!("error: {message}\n\n{RUN_HELP}");
    process::exit(1);
}

/// Parses a selective instrumentation spec (`NAMES` or `@file`) and enables the
/// monitoring capability for exactly those functions.
fn apply_selective_instrumentation(
    spec: &str,
    flag: &str,
    instrument: &mut crate::codegen::Instrumentation,
    with_crates: &mut HashSet<String>,
) {
    // Selective instrumentation: exactness where it was asked for, full speed
    // everywhere else. `@file` reads one name per line, because a useful set
    // outgrows a command line quickly — and a set produced by a previous
    // sampled run is exactly how you would build one.
    let names = match spec.strip_prefix('@') {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .map(str::to_string)
                .collect::<Vec<_>>(),
            Err(error) => fail(&format!("{flag}=@{path}: {error}")),
        },
        None => spec
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>(),
    };
    if names.is_empty() {
        fail(&format!("{flag}=<names> needs at least one function name"));
    }
    *instrument = crate::codegen::Instrumentation::Only(names);
    with_crates.extend(MONITORING_BRIDGES.iter().map(|s| s.to_string()));
}

/// Applies one capability name from `--with`/`--with-<name>`.
///
/// `web` aliases the full web mode; `apm` and `monitoring` select the two
/// monitoring surfaces; every other known bridge or runtime capability is
/// recorded for pipeline forcing. An unknown name is a hard error so a typo
/// never silently no-ops.
fn apply_capability(
    name: &str,
    web: &mut bool,
    instrument: &mut crate::codegen::Instrumentation,
    with_crates: &mut HashSet<String>,
) {
    if let Err(message) = try_apply_capability(name, web, instrument, with_crates) {
        fail(&message);
    }
}

/// Applies one `--with-<name>` capability, returning the unknown-capability message instead
/// of exiting, for the command line and the library API alike.
pub(crate) fn try_apply_capability(
    name: &str,
    web: &mut bool,
    instrument: &mut crate::codegen::Instrumentation,
    with_crates: &mut HashSet<String>,
) -> Result<(), String> {
    if name == "web" {
        *web = true;
    } else if name == "apm" {
        // Transaction monitoring without the profiler: the probe's counters
        // and transports, no instrumentation and no sampler.
        with_crates.insert("probe".to_string());
    } else if name == "monitoring" {
        // One flag for the whole capability. The binary carries both
        // mechanisms and stays dormant; `monitor` decides at run time what to
        // collect.
        *instrument = crate::codegen::Instrumentation::All;
        with_crates.extend(MONITORING_BRIDGES.iter().map(|s| s.to_string()));
    } else if with_flag_is_known(name) {
        with_crates.insert(name.to_string());
    } else {
        return Err(format!(
            "Unknown capability '{name}': expected one of: {}",
            with_flag_names().join(", ")
        ));
    }
    Ok(())
}

/// The option values whose combinations a build checks before it starts.
pub(crate) struct BuildCombination {
    pub(crate) emit_ir: bool,
    pub(crate) emit_asm: bool,
    pub(crate) check_only: bool,
    /// Whether an exact final-artifact path was requested.
    pub(crate) has_output: bool,
    pub(crate) target: Target,
    pub(crate) emit: Emit,
    /// Whether constants were selected for a PHP extension.
    pub(crate) has_export_constants: bool,
    pub(crate) web: bool,
    /// Whether transaction monitoring (the probe bridge) is linked.
    pub(crate) probe: bool,
    /// Whether exact instrumentation is embedded.
    pub(crate) instrumented: bool,
    pub(crate) web_isolation: WebIsolation,
    /// Whether a web isolation mode was chosen explicitly.
    pub(crate) web_isolation_explicit: bool,
    /// Whether a web lifecycle was chosen explicitly.
    pub(crate) web_lifecycle_explicit: bool,
    pub(crate) web_application: bool,
}

/// Rejects option combinations a build cannot honour, in the order the command line reports
/// them, and returns the first refusal. Shared by the command line and the library API.
pub(crate) fn check_build_combination(options: &BuildCombination) -> Result<(), String> {
    let refuse = |message: &str| Err(message.to_string());
    let output_modes = usize::from(options.emit_ir)
        + usize::from(options.emit_asm)
        + usize::from(options.check_only);
    if output_modes > 1 {
        return refuse("--emit-ir, --emit-asm, and --check are mutually exclusive");
    }
    if options.has_output && output_modes > 0 {
        return refuse(
            "-o/--output is only supported for final artifacts \
             (executable, cdylib, staticlib, phpext)",
        );
    }
    validate_target_output(options.target, options.emit, options.check_only, options.emit_ir)
        .or_else(|message| refuse(message))?;
    if options.has_export_constants && options.emit != Emit::Phpext {
        return refuse("--export-constant requires --emit phpext");
    }
    if options.web && options.check_only {
        return refuse("--web cannot be combined with --check");
    }
    // --web restructures the process entry point, which a library artifact does
    // not have: both library kinds are incompatible with it for the same reason.
    if options.web && options.emit.is_library() {
        return refuse(
            "--web cannot be combined with a library --emit kind (cdylib, staticlib, phpext)",
        );
    }
    if options.emit == Emit::Phpext && options.probe {
        return refuse(
            "transaction monitoring (--apm) cannot be combined with --emit phpext: PHP itself \
             runs the extension, and its requests are PHP's to count",
        );
    }
    // A library has no `main`, and `main` is where the profiling runtimes are
    // initialized. Accepting this produced a library carrying an enter/exit hook
    // at every call site with nothing able to arm them — the cost of the
    // capability without the capability. Turning a library on would need an
    // initialization ABI the host calls, which does not exist.
    if options.emit.is_library() && options.instrumented {
        return refuse(
            "instrumentation (--instrument) cannot be combined with a library --emit kind: a \
             library has no main, so the profiling runtime is never initialized and the hooks it \
             embeds can never be activated",
        );
    }
    if options.web && options.emit_asm {
        return refuse("--web cannot be combined with --emit-asm");
    }
    if options.web && options.emit_ir {
        return refuse("--web cannot be combined with --emit-ir");
    }
    if options.web_isolation_explicit && !options.web {
        return refuse("--web-isolation requires --web (or --with-web)");
    }
    if options.web_lifecycle_explicit && !options.web {
        return refuse("--web-lifecycle requires --web (or --with-web)");
    }
    if options.web_application && options.web_isolation != WebIsolation::Worker {
        return refuse("--web-lifecycle=application requires --web-isolation=worker");
    }
    Ok(())
}

/// Applies a comma-separated `--with` capability list.
fn apply_capability_list(
    value: &str,
    web: &mut bool,
    instrument: &mut crate::codegen::Instrumentation,
    with_crates: &mut HashSet<String>,
) {
    for name in value.split(',') {
        let name = name.trim();
        if name.is_empty() {
            fail("--with needs a non-empty capability name");
        }
        apply_capability(name, web, instrument, with_crates);
    }
}

/// Applies the startup `memory_limit` floor and arena sizing to the merged INI list.
///
/// Called once after CLI parsing and again after the project manifest's `[ini]` entries are
/// prepended, because those entries can add a `memory_limit` that the CLI-only heap-sizing
/// pass never saw. The explicit `--heap-size` cap is carried through, so a project limit above
/// it fails instead of being silently clamped.
pub(crate) fn apply_startup_memory_limit(config: &mut CliConfig, warn: bool) {
    if let Err(message) = try_apply_startup_memory_limit(config, warn) {
        fail(&message);
    }
}

/// Does what [`apply_startup_memory_limit`] does, but returns the refusal message instead of
/// printing it and exiting, for the pipeline and the library API.
pub(crate) fn try_apply_startup_memory_limit(config: &mut CliConfig, warn: bool) -> Result<(), String> {
    refuse_startup_memory_limit_below_floor(&mut config.ini_overrides);
    let Some((_, value)) = config
        .ini_overrides
        .iter()
        .rev()
        .find(|(key, _)| key.eq_ignore_ascii_case("memory_limit"))
    else {
        return Ok(());
    };
    // The final pipeline call owns php-src's one startup quantity diagnostic; earlier sizing
    // passes (CLI parse, project merge, direct callers) stay silent.
    let limit = if warn {
        crate::codegen_support::parse_startup_memory_limit_bytes(value)
            .ok()
            .flatten()
    } else {
        crate::codegen_support::startup_memory_limit_value(value)
    };
    if let Some(limit) = limit {
        if config.heap_size_explicit && limit > config.heap_size {
            return Err(format!(
                "--ini memory_limit={value} exceeds --heap-size={}",
                config.heap_size
            ));
        }
        if !config.heap_size_explicit && limit > config.heap_size {
            // The runtime layout cannot address more than `MAX_HEAP_SIZE` of arena on
            // AArch64. Keep PHP's reported limit but reserve the largest supported arena,
            // so `--ini memory_limit=2G` links instead of failing in the linker.
            config.heap_size = limit.min(MAX_HEAP_SIZE);
        }
    }
    Ok(())
}

/// Drops every startup `memory_limit` below PHP's 2 MiB startup floor.
///
/// php-src refuses each setting with `Failed to set memory limit …` and keeps the value that
/// was already installed, so an invalid attempt must not become the reported value or the
/// emitted `_heap_limit`. Later valid overrides still win in list order, and a manifest value
/// that is shadowed by a CLI value still follows PHP's attempt-then-replace order.
pub(crate) fn refuse_startup_memory_limit_below_floor(overrides: &mut Vec<(String, String)>) {
    const STARTUP_MEMORY_FLOOR: usize = 2_097_152;
    let mut index = overrides.len();
    while index > 0 {
        index -= 1;
        if !overrides[index].0.eq_ignore_ascii_case("memory_limit") {
            continue;
        }
        let value = overrides[index].1.clone();
        // Sizing runs again after the project manifest merges and at compilation start, so it
        // uses the silent parser; the CLI's one warning pass owns the diagnostic text.
        let limit = crate::codegen_support::startup_memory_limit_value(&value);
        if let Some(limit) = limit {
            if limit < STARTUP_MEMORY_FLOOR {
                // A malformed spelling can parse below the floor ("oops" -> 0). PHP still
                // reports its quantity diagnostic before the failed-set warning, and removing
                // the override here means the later one-warning pass can no longer see it.
                let _ = crate::codegen_support::parse_startup_memory_limit_bytes(&value);
                crate::errors::sink::emit_line(
                    crate::errors::sink::LineSeverity::Warning,
                    format!(
                        "Warning: Failed to set memory limit to {limit} bytes (Current memory usage is {STARTUP_MEMORY_FLOOR} bytes)"
                    ),
                );
                overrides.remove(index);
            }
        }
    }
}

/// Checks a `--apm-collector` address: `host:port`, with a port a program
/// can connect to. Resolution is the program's, at run time.
pub(crate) fn check_collector_address(address: &str) -> Result<(), String> {
    let Some((host, port)) = address.rsplit_once(':') else {
        return Err("expected HOST:PORT".to_string());
    };
    if host.is_empty() {
        return Err("expected HOST:PORT, the host is missing".to_string());
    }
    match port.parse::<u16>() {
        Ok(0) | Err(_) => Err(format!("`{port}` is not a port")),
        Ok(_) => Ok(()),
    }
}

/// Resolves the PHP profile a project declares for `filename` when none was pinned, and
/// reports how it was reached.
///
/// The notes are emitted here rather than carried into the config: they report how the ANSWER
/// was reached (a clamped pin, an unreadable manifest), so they belong with the decision and
/// are silent whenever it was unambiguous.
pub(crate) fn resolve_project_php_profile(
    filename: &str,
) -> (crate::web_prelude::PhpVersion, crate::php_profile::Provenance) {
    let resolved = crate::php_profile::resolve::resolve(std::path::Path::new(filename));
    for note in resolved.notes {
        crate::errors::sink::emit_line(crate::errors::sink::LineSeverity::Note, format!("  note: {note}"));
    }
    (resolved.profile, resolved.provenance)
}

/// Returns whether a `--with-<name>` suffix selects a bridge or runtime capability.
///
/// The monitoring bridges are excluded: they are how `--with-monitoring` is
/// built, not something to ask for by mechanism.
pub(crate) fn with_flag_is_known(name: &str) -> bool {
    if MONITORING_BRIDGES.contains(&name) {
        return false;
    }
    crate::linker::bridge_lib_for_flag(name).is_some()
        || RUNTIME_CAPABILITY_FLAGS.contains(&name)
}

/// Returns accepted `--with-<name>` suffixes in stable help/error order.
fn with_flag_names() -> Vec<&'static str> {
    crate::linker::crate_flag_names()
        .into_iter()
        .filter(|name| !MONITORING_BRIDGES.contains(name))
        .chain(RUNTIME_CAPABILITY_FLAGS.iter().copied())
        .chain(["apm", "monitoring"])
        .collect()
}

/// Returns the short command summary shown by `elephc`, `elephc --help`, and
/// `elephc help`.
pub(crate) fn help_text() -> String {
    HELP.to_string()
}

/// Renders the full build/check reference with the accepted `--with-<name>`
/// list substituted in.
pub(crate) fn compile_help_text() -> String {
    COMPILE_HELP.replace("{CAPABILITIES}", &wrap_capability_names(&with_flag_names()))
}

/// Renders the full build/check reference plus the advanced appendix.
pub(crate) fn compile_help_text_all() -> String {
    format!("{}\n{ADVANCED_HELP}", compile_help_text())
}

/// Advanced build/check details shown only by `--all`.
pub(crate) const ADVANCED_HELP: &str = "Advanced:
  Environment overrides:
    ELEPHC_IR_OPT=on|off       Disable/force EIR optimization passes
    ELEPHC_REGALLOC=linear|stack
    ELEPHC_NULL_REPR=tagged|sentinel
  Target matrix: macos-aarch64, ios-arm64, ios-sim-arm64, linux-aarch64, linux-x86_64
  `--emit` aliases: exe/bin, dylib/shared, static/lib (`lib` is staticlib)
  `--with-NAME` is the single-capability spelling of the same force-link table as `--with`.
  Run `elephc --print-capabilities` for the exact capabilities this binary accepts.
";

/// Returns the command-specific appendix shown by `help <command> --all`.
fn advanced_help(topic: Option<&str>) -> Option<&'static str> {
    match topic {
        Some("build" | "check") => Some(ADVANCED_HELP),
        Some("run") => Some(
            "Advanced:\n  run accepts every build option before `--`; the program receives the rest verbatim.\n  The executable stays on disk and the process status is propagated as the command's status.\n  Web, library, PHP-extension and inspection modes are refused because there is no program to launch.\n",
        ),
        Some("test") => Some(
            "Advanced:\n  --filter is a case-sensitive substring over Class::method; timeouts are per forked test.\n  --no-isolation runs every test in the runner process, which is faster for debuggers and fatal on a crash.\n  Ordinary compile options are forwarded; --target and artifact modes are refused.\n",
        ),
        Some("repl") => Some(
            "Advanced:\n  The host is cached per user and rebuilt when compiler inputs or --with/--php-version change.\n  Piped input keeps session semantics but drops prompts, banner and history.\n  Web and monitoring capabilities are unavailable inside the eval host.\n",
        ),
        Some("monitor") => Some(
            "Advanced:\n  A launched source/binary is measured exactly; a service answers from its sample ring unless --exact.\n  --attach reads a local process from outside; --live refreshes until the target exits.\n  --assert/--assert-file gate a run, --save/--baseline diff captures, and --trace writes Perfetto JSON.\n",
        ),
        Some("apm") => Some(
            "Advanced:\n  Counting starts at boot for a --web service or a --apm build; monitor only reads the counters.\n  --listen receives --apm-collector streams and verifies the build key before accepting a source.\n  --retention/--retention-full/--retention-minute control daily, full and minute history tiers.\n",
        ),
        Some("trace") => Some(
            "Advanced:\n  Correlation uses W3C Trace Context, not timestamp proximity.\n  A span whose parent is absent is rendered as a root, so partial collections stay visible.\n  --html writes a self-contained waterfall; --otlp and --prometheus export the same spans.\n",
        ),
        Some("native") => Some(
            "Advanced:\n  elephc.toml records intent; install materializes the pinned package for a target.\n  --offline refuses network access and is intended for locked CI reproduction.\n  doctor and prune inspect or clean the cache without changing project declarations.\n",
        ),
        Some("extension") => Some(
            "Advanced:\n  A declared extension links the elephc Zend host and keeps real PHP request lifecycle semantics.\n  The extension manifest declares classes, functions and constants; the host supplies the bridge.\n  install builds for the selected target; list reports declaration and build state.\n",
        ),
        Some("capabilities") => Some(
            "Advanced:\n  Output is stable TSV: kind, name, archives, then native package fields.\n  Archives resolve from the binary directory, sibling lib/, CARGO_TARGET_DIR or target/ relocations.\n  A capability with no archive still names the managed native package the project must declare.\n",
        ),
        Some("doctor") => Some(
            "Advanced:\n  Probes run `<tool> --version`, falling back to `<tool> -v` for older linkers.\n  A missing assembler, linker or C compiler exits 1; a missing manifest is only a note.\n  Doctor is read-only and never creates the cache or the project file.\n",
        ),
        Some("init") => Some(
            "Advanced:\n  The template documents [ini], [monitoring], [apm] and [budgets] as commented tables.\n  Parent directories are created for an explicit PATH.\n  An existing file is never changed without --force.\n",
        ),
        Some("bridges") => Some(
            "Advanced:\n  A bundle matches one compiler build: the release index names it, and a compiler built from other sources refuses the download.\n  build looks in the bundle cache for a target whose archives are not installed beside the binary.\n  Installation is locked per version and target and published by an atomic rename.\n",
        ),
        None | Some("-h" | "--help" | "help") => Some(
            "Advanced:\n  Global presentation flags are accepted by every command and stop at a standalone `--`.\n  --version beats --print-capabilities, which beats --help.\n  --color/--ascii apply to help, diagnostics, progress and timing output.\n",
        ),
        Some(_) => None,
    }
}

/// Wraps the accepted capability list under the `--with-NAME` entry so a
/// terminal never has to render one several-hundred-column line.
fn wrap_capability_names(names: &[&str]) -> String {
    const INDENT: &str = "                          ";
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for name in names {
        let piece = if current.is_empty() {
            name.to_string()
        } else {
            format!(", {name}")
        };
        let limit = if lines.is_empty() { 40 } else { 54 };
        if !current.is_empty() && current.chars().count() + piece.chars().count() > limit {
            current.push(',');
            lines.push(current);
            current = name.to_string();
        } else if current.is_empty() {
            current.push_str(name);
        } else {
            current.push_str(&piece);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines.join(&format!("\n{INDENT}"))
}

/// Returns the help text for one command topic, or `None` when the topic is unknown.
#[cfg(test)]
fn help_for(topic: Option<&str>) -> Option<String> {
    help_for_with(topic, false)
}

/// Prints one command's scoped reference, honoring a trailing `--all`.
fn print_help_for(topic: &str, args: &[String]) -> ! {
    let all = args
        .iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--all");
    let text = help_for_with(Some(topic), all).expect("registered help topic");
    crate::terminal_style::print_help(&text);
    process::exit(0);
}

/// Returns one command's reference, optionally with its advanced appendix.
fn help_for_with(topic: Option<&str>, all: bool) -> Option<String> {
    let base = match topic {
        None | Some("-h" | "--help" | "help") => Some(help_text()),
        Some("build" | "check") => Some(compile_help_text()),
        Some("native") => Some(crate::native_deps::native_help()),
        Some("extension") => Some(crate::php_ext::cli::php_ext_help()),
        Some("repl") => Some(crate::repl::HELP.to_string()),
        Some("test") => Some(crate::test_command::HELP.to_string()),
        Some("monitor") => Some(crate::monitor::MONITOR_USAGE.to_string()),
        Some("run") => Some(RUN_HELP.to_string()),
        Some("apm") => Some(APM_HELP.to_string()),
        Some("trace") => Some(TRACE_HELP.to_string()),
        Some("capabilities") => Some(CAPABILITIES_HELP.to_string()),
        Some("doctor") => Some(DOCTOR_HELP.to_string()),
        Some("init") => Some(INIT_HELP.to_string()),
        Some("bridges") => Some(crate::bundles::command::BRIDGES_HELP.to_string()),
        Some(_) => None,
    }?;
    if all {
        let appendix = advanced_help(topic)?;
        Some(format!("{base}\n{appendix}"))
    } else {
        Some(base)
    }
}

/// Returns the bridge mechanisms a composite capability is built from:
/// `monitoring` both mechanisms, `apm` the probe alone.
fn capability_bridges(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "monitoring" => Some(&MONITORING_BRIDGES),
        "apm" => Some(&["probe"]),
        _ => None,
    }
}

/// Reports every optional capability this binary accepts, and the bridge
/// archives each one needs, as tab-separated lines on stdout.
///
/// This exists so an INSTALLED compiler can be asked what it can do, rather
/// than the question being answered by a list kept somewhere else. A bridge is
/// resolved from the directory the binary lives in (or its sibling `lib/`), so
/// a compiler can advertise a capability whose archive was never packed beside
/// it — which is how released tarballs shipped without `libelephc_magician.a`
/// from 0.26.3 to 0.26.5, refusing `--with-eval` and any `eval()` the compiler
/// could not fold. Nothing inside a checkout can see that, because `target/`
/// always holds every archive; only the shipped artifact is short.
///
/// The release probe unpacks a tarball, asks the binary inside it this
/// question, and holds it to the answer. Every field is a projection of
/// `BRIDGES`, `RUNTIME_CAPABILITY_FLAGS` and `MONITORING_BRIDGES`, so a
/// thirteenth bridge is carried into that check by the edit that declares it
/// and there is no second list for anyone to forget.
///
/// Each line is `<kind>\t<name>[\t<archive>...][\tnative:<package>...]`:
/// `bridge` for a capability backed by one archive of its own, `capability` for
/// one that is not — either because it needs no archive (`regex`, whose provider
/// is a managed native package) or because it is built out of several
/// (`monitoring`). A capability listed with no archive is still a capability the
/// binary must be able to link; the archives are what can be checked without
/// compiling anything. Each `native:` field names a managed native package the
/// project must declare (`elephc native add <package>`) before `--with-<name>`
/// links, so the release probe prepares exactly what the binary will ask for.
pub(crate) fn capability_report() -> String {
    let mut report = String::new();
    for name in with_flag_names() {
        if let Some(archive) = crate::linker::archive_filename_for_flag(name) {
            report.push_str(&format!("bridge\t{name}\t{archive}"));
        } else {
            report.push_str(&format!("capability\t{name}"));
            if let Some(mechanisms) = capability_bridges(name) {
                for mechanism in mechanisms {
                    if let Some(archive) = crate::linker::archive_filename_for_flag(mechanism) {
                        report.push_str(&format!("\t{archive}"));
                    }
                }
            }
        }
        for package in native_packages_for_flag(name) {
            report.push_str(&format!("\tnative:{package}"));
        }
        report.push('\n');
    }
    report
}

/// Returns the managed native packages a project must declare before `--with-<name>` links.
///
/// Mirrors what the backend asks the native resolver for when the flag is the
/// only reason a capability is linked: the packages of the runtime features the
/// flag forces first, then those of every bridge it plans, in the linker table's
/// link order.
fn native_packages_for_flag(name: &str) -> Vec<&'static str> {
    use crate::codegen_support::LinkRequirement;

    let mut forced = crate::codegen_support::RuntimeFeatures::none();
    crate::codegen_support::force_runtime_features_for_flag(&mut forced, name);
    let mut packages = Vec::new();
    let mut libraries = Vec::new();
    for requirement in crate::codegen_support::link_requirements_for_runtime_features(forced) {
        match requirement {
            LinkRequirement::NativePackage(package) => packages.push(package),
            LinkRequirement::Bridge(library) => libraries.push(library.to_string()),
            LinkRequirement::SystemLibrary(_) => {}
        }
    }
    let flags: Vec<&str> = capability_bridges(name).map_or_else(|| vec![name], <[&str]>::to_vec);
    libraries.extend(
        flags
            .into_iter()
            .filter_map(crate::linker::bridge_lib_for_flag)
            .map(str::to_string),
    );
    for package in crate::linker::native_packages_for_libraries(&libraries) {
        if !packages.contains(&package) {
            packages.push(package);
        }
    }
    packages
}

/// Parses a single `--ini KEY=VALUE` assignment into a `(key, value)` pair, splitting on the
/// FIRST `=` so an INI value that itself contains `=` is preserved intact. The key is trimmed
/// (a stray CLI space is not part of a directive name) and must be non-empty; the value is taken
/// verbatim (INI values are used exactly as supplied — e.g. `opcache.memory_consumption=256`
/// must report `"256"`). Kept pure (no IO/exit) so the split rule is unit-testable.
fn parse_ini_assignment(assignment: &str) -> Result<(String, String), String> {
    let (key, value) = assignment
        .split_once('=')
        .ok_or_else(|| format!("Invalid --ini '{assignment}': expected KEY=VALUE"))?;
    let key = key.trim();
    if key.is_empty() {
        return Err(format!("Invalid --ini '{assignment}': empty key"));
    }
    // PHP's INI scanner strips one pair of surrounding double quotes from a directive
    // value (`--INI-- open_basedir="/tmp"` in the fixtures reads back as `/tmp`), so the
    // flag's value is normalized the same way before any start-up application.
    let value = value
        .strip_prefix('"')
        .and_then(|stripped| stripped.strip_suffix('"'))
        .unwrap_or(value);
    Ok((key.to_string(), value.to_string()))
}

/// Parses the required PHP compatibility version after `--php-version`.
fn parse_required_php_version(
    args: &[String],
    index: usize,
) -> crate::web_prelude::PhpVersion {
    if index < args.len() {
        parse_php_version(&args[index])
    } else {
        fail("Missing version after --php-version (expected 8.0 through 8.6)")
    }
}

/// Parses a supported PHP compatibility version or exits with a focused diagnostic.
fn parse_php_version(value: &str) -> crate::web_prelude::PhpVersion {
    crate::web_prelude::PhpVersion::parse(value).unwrap_or_else(|| {
        fail(&format!(
            "Unsupported PHP version '{}': expected one of: {}",
            value,
            crate::web_prelude::PhpVersion::accepted_values()
        ))
    })
}

/// The output selected by `--emit`: a final artifact or an inspection stage.
enum EmitChoice {
    Artifact(Emit),
    Ir,
    Asm,
}

/// Parse the required emit-kind argument at the given index, or fail if missing.
fn parse_required_emit(args: &[String], index: usize) -> EmitChoice {
    if index < args.len() {
        parse_emit_choice(&args[index])
    } else {
        fail(
            "Missing emit kind after --emit (expected: executable, cdylib, staticlib, \
             phpext, ir, asm)",
        )
    }
}

/// Parse an emit-kind string into an artifact or an inspection stage.
fn parse_emit_choice(value: &str) -> EmitChoice {
    match value {
        "ir" => EmitChoice::Ir,
        "asm" => EmitChoice::Asm,
        other => EmitChoice::Artifact(parse_emit(other)),
    }
}

/// Apply an emit choice to the artifact kind and inspection flags.
fn apply_emit_choice(
    choice: EmitChoice,
    emit: &mut Emit,
    emit_ir: &mut bool,
    emit_asm: &mut bool,
) {
    match choice {
        EmitChoice::Artifact(kind) => *emit = kind,
        EmitChoice::Ir => *emit_ir = true,
        EmitChoice::Asm => *emit_asm = true,
    }
}

/// Parse an artifact emit-kind string into an `Emit` value, or fail with an error message.
fn parse_emit(value: &str) -> Emit {
    match value {
        "executable" | "exe" | "bin" => Emit::Executable,
        "cdylib" | "dylib" | "shared" => Emit::Cdylib,
        "staticlib" | "static" | "lib" => Emit::Staticlib,
        "phpext" => Emit::Phpext,
        other => fail(&format!(
            "Invalid --emit kind '{}': expected one of: executable, cdylib, staticlib, \
             phpext, ir, asm",
            other
        )),
    }
}

/// Largest heap arena the emitted data layout can address on every supported target.
///
/// The runtime reserves the heap, the concat scratch arena and the object-handle side
/// tables as one common block, and compiled code reaches every one of those symbols with
/// a single AArch64 `ADRP` (±4 GiB). A larger arena pushes later symbols out of that
/// window and the linker fails with a raw `ADRP out of range` fixup, so the ceiling is
/// enforced here instead.
pub(crate) const MAX_HEAP_SIZE: usize = 1 << 30;

/// Parse a heap size value, returning a value >= 65536 or exit with an error.
fn parse_heap_size(value: &str) -> usize {
    match value.parse::<usize>() {
        Ok(n) => check_heap_size(n).unwrap_or_else(|message| fail(&message)),
        Err(_) => fail("Invalid --heap-size: must be a number >= 65536"),
    }
}

/// Accepts a heap size between 64 KiB and the largest supported heap, or returns the
/// `--heap-size` diagnostic. Shared by the command line and the library API.
pub(crate) fn check_heap_size(bytes: usize) -> Result<usize, String> {
    if bytes > MAX_HEAP_SIZE {
        return Err(format!(
            "Invalid --heap-size: {} exceeds the maximum supported heap of {} bytes",
            bytes, MAX_HEAP_SIZE
        ));
    }
    if bytes < 65_536 {
        return Err("Invalid --heap-size: must be a number >= 65536".to_string());
    }
    Ok(bytes)
}

/// Parse the required target argument at the given index, or fail if missing.
fn parse_required_target(args: &[String], index: usize) -> Target {
    if index < args.len() {
        parse_target(&args[index])
    } else {
        fail("Missing target after --target")
    }
}

/// Parse a `--null-repr=` value into a NullRepr, or fail with an error message.
fn parse_null_repr(value: &str) -> crate::codegen::NullRepr {
    match value {
        "sentinel" => crate::codegen::NullRepr::Sentinel,
        "tagged" => crate::codegen::NullRepr::Tagged,
        other => fail(&format!("Unknown null representation: {}", other)),
    }
}

/// Parse a `--regalloc=` value into the linear-scan toggle, or fail.
fn parse_regalloc(value: &str) -> bool {
    match value {
        "linear" => true,
        "stack" => false,
        other => fail(&format!("Unknown register allocator: {}", other)),
    }
}

/// Parse an `--ir-opt=` value into the EIR optimization-pass toggle, or fail.
fn parse_ir_opt(value: &str) -> bool {
    match value {
        "on" => true,
        "off" => false,
        other => fail(&format!("Unknown --ir-opt value: {} (expected on|off)", other)),
    }
}

/// Parses the compile-time web process-isolation model.
fn parse_web_isolation(value: &str) -> WebIsolation {
    match value {
        "worker" => WebIsolation::Worker,
        "pool" => WebIsolation::Pool,
        "request" => WebIsolation::Request,
        other => fail(&format!(
            "Unknown --web-isolation value: {} (expected worker|pool|request)",
            other
        )),
    }
}

/// Parses the independent PHP application lifetime selection.
fn parse_web_lifecycle(value: &str) -> bool {
    match value {
        "request" => false,
        "application" => true,
        _ => fail("Unknown --web-lifecycle value (expected request|application)"),
    }
}

/// Parse a target string to a Target enum, or fail with an error message.
fn parse_target(value: &str) -> Target {
    match Target::parse(value) {
        Ok(target) => target,
        Err(err) => fail(&err),
    }
}

/// Validates artifact kinds that depend on the selected target.
///
/// iOS source can still be checked or lowered to EIR with the default emit kind,
/// but actual code generation must use a library boundary: an Elephc executable
/// is a CLI process, not a complete signed iOS application bundle.
fn validate_target_output(
    target: Target,
    emit: Emit,
    check_only: bool,
    emit_ir: bool,
) -> Result<(), &'static str> {
    if emit == Emit::Phpext && target.is_ios() {
        return Err("PHP extension output is unsupported for iOS targets");
    }
    if target.is_ios() && emit == Emit::Executable && !check_only && !emit_ir {
        return Err(
            "iOS targets do not emit standalone executables; use --emit staticlib (or --emit \
             cdylib) and link the library into an iOS app host",
        );
    }
    Ok(())
}

/// Retrieve a required argument at index, or fail with the given message.
fn required_value(args: &[String], index: usize, message: &str) -> String {
    if index < args.len() {
        args[index].clone()
    } else {
        fail(message)
    }
}

/// Validates an ifdef symbol supplied via `--define`, rejecting an empty symbol
/// or one that starts with `-` (which would otherwise look like a flag value).
///
/// Kept pure (no IO/exit) so both the `--define SYMBOL` and `--define=SYMBOL` forms
/// can share one consistent rule and the rejection can be unit-tested.
fn validate_define_symbol(symbol: &str) -> Result<(), &'static str> {
    if symbol.is_empty() {
        return Err("Invalid --define: symbol cannot be empty");
    }
    if symbol.starts_with('-') {
        return Err("Invalid --define: symbol cannot start with '-'");
    }
    if symbol.starts_with('=') {
        return Err("Invalid --define: symbol cannot start with '='");
    }
    Ok(())
}

/// Builds the full parameter-error text: an `error: ` prefix, the short usage
/// line, and a hint to run `--help` for the full reference. Kept pure (no
/// IO/exit) so the format can be unit-tested without spawning a process.
#[cfg(test)]
fn format_fail_message(message: &str) -> String {
    format_fail_message_for(None, message)
}

/// Formats `message` the way [`fail`] prints it for the command currently being parsed.
pub(crate) fn render_fail_message(message: &str) -> String {
    format_fail_message_for(fail_context(), message)
}

/// Formats a compile/run usage error for the active command context.
fn format_fail_message_for(context: Option<&'static str>, message: &str) -> String {
    if context == Some("run") {
        return format!(
            "error: {}\n\nUsage: elephc run [OPTIONS] <source-file> [-- <program-args>...]\n\nRun 'elephc run --help' for more information.",
            message
        );
    }
    format!(
        "error: {}\n\n{}\n\nRun 'elephc build --help' for more information.",
        message, USAGE
    )
}

thread_local! {
    /// Remembers which command's parser is running so `fail()` can print its usage hint.
    static FAIL_CONTEXT: std::cell::Cell<Option<&'static str>> = const {
        std::cell::Cell::new(None)
    };
}

/// Sets the command context for subsequent parser failures.
fn set_fail_context(context: Option<&'static str>) {
    FAIL_CONTEXT.with(|slot| slot.set(context));
}

/// Returns the active parser failure context.
fn fail_context() -> Option<&'static str> {
    FAIL_CONTEXT.with(|slot| slot.get())
}

/// Removes the global `--color`/`--ascii` presentation flags before dispatch.
///
/// `validate_color` is false while a help request is being rendered: a malformed
/// `--color` is dropped rather than stopping the reference from printing. Everything
/// else validates `--color` so every command accepts the same values.
///
/// Flags after a standalone `--` belong to the launched program and are kept.
fn strip_global_style_flags(args: &[String], validate_color: bool) -> Vec<String> {
    let mut filtered = Vec::with_capacity(args.len());
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--" {
            filtered.extend(args[index..].iter().cloned());
            break;
        }
        if crate::terminal_style::previous_flag_takes_value(args, index) {
            filtered.push(arg.clone());
            index += 1;
            continue;
        }
        if arg == "--ascii" {
            index += 1;
            continue;
        }
        if arg == "--color" {
            index += 1;
            let Some(value) = args.get(index) else {
                if validate_color {
                    fail_global("Missing value after --color");
                }
                continue;
            };
            if validate_color {
                if let Err(message) = crate::terminal_style::ColorChoice::parse(value) {
                    fail_global(&message);
                }
            }
            index += 1;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--color=") {
            if validate_color {
                if let Err(message) = crate::terminal_style::ColorChoice::parse(value) {
                    fail_global(&message);
                }
            }
            index += 1;
            continue;
        }
        filtered.push(arg.clone());
        index += 1;
    }
    filtered
}

/// Returns whether a `trace stitch` option consumes the following argument.
fn trace_option_takes_value(arg: &str) -> bool {
    matches!(arg, "--html" | "--otlp" | "--prometheus")
}

/// Reports a malformed global presentation flag with the top-level help hint.
fn fail_global(message: &str) -> ! {
    eprintln!("error: {message}\n\nRun 'elephc --help' to list commands.");
    process::exit(1);
}

/// Explains an unrecognized first argument. A legacy compile invocation (an option or a
/// `.php`/`.lfc` source in first position) gets the full rewritten `elephc build` command.
fn unknown_command_message(args: &[String]) -> String {
    let command = &args[1];
    let legacy = command.starts_with('-') || command.ends_with(".php") || command.ends_with(".lfc");
    if !legacy {
        return format!("Unknown command: {command}. Build a source file with `elephc build <source-file>`");
    }
    let rewritten: Vec<String> = args[1..].iter().map(|arg| shell_quote(arg)).collect();
    format!(
        "Unknown command: {command}. Source compilation now requires the `build` command; \
         did you mean `elephc build {}`?",
        rewritten.join(" ")
    )
}

/// Quotes one argument for display in a POSIX shell command line when it needs it.
fn shell_quote(arg: &str) -> String {
    let plain = !arg.is_empty() && arg.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '=' | ',' | ':' | '@' | '+' | '%')
    });
    if plain { arg.to_string() } else { format!("'{}'", arg.replace('\'', "'\\''")) }
}

/// Prints a formatted parameter-error message to stderr and exits the
/// process with code 1. Never returns.
fn fail(message: &str) -> ! {
    eprintln!("{}", format_fail_message_for(fail_context(), message));
    process::exit(1);
}

/// Prints an unknown-command error with the global command-list hint.
fn fail_unknown_command(message: &str) -> ! {
    eprintln!("error: {message}\n\nRun 'elephc --help' to list commands.");
    process::exit(1);
}

#[cfg(test)]
mod tests {
    /// `--with-<name>` must not offer the two mechanism names by another door.
    ///
    /// `instrument` and `probe` are ordinary bridges, and the accepted set is
    /// derived from the bridge table — so without an explicit exclusion the CLI
    /// keeps accepting `--with-instrument` and, worse, *advertises* both names in
    /// the error text every user sees after a typo. That is the surface the
    /// single `--with-monitoring` flag exists to replace, reachable by a route
    /// nobody thought to check.
    #[test]
    fn the_with_surface_offers_the_capability_not_its_mechanisms() {
        let names = super::with_flag_names();
        for hidden in super::MONITORING_BRIDGES {
            assert!(
                !names.contains(&hidden),
                "--with-{hidden} is still offered; the accepted set is what the \
                 error text advertises"
            );
            assert!(
                !super::with_flag_is_known(hidden),
                "--with-{hidden} is still accepted"
            );
        }
        assert!(
            names.contains(&"monitoring"),
            "the capability that replaced them must be listed"
        );
        // The exclusion must be surgical: every other bridge stays offered.
        assert!(names.contains(&"pdo") && names.contains(&"tls"));
    }

    use super::*;
    use crate::codegen::platform::{AppleVariant, Arch, Platform};

    /// Preserves repeated constant names and both CLI spellings for producer selection.
    #[test]
    fn phpext_constant_selection_accepts_repeated_flags() {
        let args = ["elephc", "--emit", "phpext", "--export-constant", "Demo\\VERSION",
            "--export-constant=LIMIT", "module.php"].map(str::to_string);
        let config = compile_config(&args);
        assert_eq!(config.export_constants, ["Demo\\VERSION", "LIMIT"]);
        assert_eq!(config.emit, Emit::Phpext);
    }

    /// Extracts the compile configuration returned for an explicit build.
    fn compile_config(args: &[String]) -> CliConfig {
        let mut build_args = vec![args[0].clone(), "build".into()];
        build_args.extend_from_slice(&args[1..]);
        let Command::Build(config) = parse_args(&build_args) else {
            panic!("expected build command");
        };
        config
    }

    /// Verifies the symbol table is stripped unless the invocation asks to keep it.
    ///
    /// The default is the load-bearing part: stripping removes about a quarter of every linked
    /// executable, so a regression that silently flipped this back would cost that on every build
    /// while breaking nothing a test would otherwise notice.
    #[test]
    fn symbols_are_stripped_unless_kept() {
        let default = compile_config(&["elephc".to_string(), "app.php".to_string()]);
        assert!(!default.keep_symbols, "stripping is the default");

        let kept = compile_config(&[
            "elephc".to_string(),
            "--keep-symbols".to_string(),
            "app.php".to_string(),
        ]);
        assert!(kept.keep_symbols, "--keep-symbols must keep the symbol table");
    }

    /// Verifies `--debug-info` and `--keep-symbols` are independent flags.
    ///
    /// They are consumed together at link time — either one keeps the names — but each must parse
    /// on its own, so that reading one out of the config cannot be mistaken for the other.
    #[test]
    fn debug_info_and_keep_symbols_parse_independently() {
        let debug = compile_config(&[
            "elephc".to_string(),
            "--debug-info".to_string(),
            "app.php".to_string(),
        ]);
        assert!(debug.emit_debug_info);
        assert!(!debug.keep_symbols, "--debug-info is not --keep-symbols");

        let both = compile_config(&[
            "elephc".to_string(),
            "--debug-info".to_string(),
            "--keep-symbols".to_string(),
            "app.php".to_string(),
        ]);
        assert!(both.emit_debug_info && both.keep_symbols);
    }

    /// Verifies `--keep-symbols` appears in the help text.
    ///
    /// `docs/compiling/cli-reference.md` is authoritative and must stay in sync with this file; a
    /// flag missing from `--help` is the first way those two drift apart.
    #[test]
    fn keep_symbols_is_documented_in_help() {
        assert!(HELP.contains("--keep-symbols"));
    }

    /// Verifies an empty `--define` symbol is rejected, matching the `--define=` form,
    /// so the two spellings no longer behave inconsistently.
    #[test]
    fn empty_define_symbol_is_rejected() {
        assert!(validate_define_symbol("").is_err());
    }

    /// Verifies a normal `--define` symbol is accepted.
    #[test]
    fn non_empty_define_symbol_is_accepted() {
        assert!(validate_define_symbol("FEATURE").is_ok());
    }

    /// Verifies the canonical `--emit` spellings parse to the expected `Emit` variants.
    #[test]
    fn emit_kind_parses_canonical_spellings() {
        assert_eq!(parse_emit("executable"), Emit::Executable);
        assert_eq!(parse_emit("cdylib"), Emit::Cdylib);
        assert_eq!(parse_emit("staticlib"), Emit::Staticlib);
        assert_eq!(parse_emit("phpext"), Emit::Phpext);
    }

    /// Verifies the accepted aliases map to their canonical variants so users coming
    /// from cargo (`cdylib`/`dylib`) and unix toolchains (`shared`, `bin`) all work.
    #[test]
    fn emit_kind_accepts_aliases() {
        assert_eq!(parse_emit("exe"), Emit::Executable);
        assert_eq!(parse_emit("bin"), Emit::Executable);
        assert_eq!(parse_emit("dylib"), Emit::Cdylib);
        assert_eq!(parse_emit("shared"), Emit::Cdylib);
        assert_eq!(parse_emit("static"), Emit::Staticlib);
        assert_eq!(parse_emit("lib"), Emit::Staticlib);
    }

    /// Verifies `lib` is advertised as a static-library alias rather than being
    /// mistaken for the dynamic-library family.
    #[test]
    fn help_identifies_lib_as_a_staticlib_alias() {
        assert!(HELP.contains("static/lib (`lib` is staticlib)"));
    }

    /// Verifies iOS code generation produces host-consumable libraries rather
    /// than a CLI executable that cannot be installed as an iOS application.
    #[test]
    fn ios_rejects_executable_artifacts_but_allows_analysis_and_libraries() {
        for target in [
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
        ] {
            assert!(validate_target_output(target, Emit::Executable, false, false).is_err());
            assert!(validate_target_output(target, Emit::Staticlib, false, false).is_ok());
            assert!(validate_target_output(target, Emit::Cdylib, false, false).is_ok());
            assert!(validate_target_output(target, Emit::Phpext, false, false).is_err());
            assert!(validate_target_output(target, Emit::Executable, true, false).is_ok());
            assert!(validate_target_output(target, Emit::Executable, false, true).is_ok());
        }
        assert!(
            validate_target_output(
                Target::new(Platform::MacOS, Arch::AArch64),
                Emit::Executable,
                false,
                false,
            )
            .is_ok()
        );
    }

    /// Verifies the canonical `--ir-opt=` spellings toggle the EIR optimization
    /// pass driver, with `on` enabling it and `off` disabling it.
    #[test]
    fn ir_opt_parses_on_and_off() {
        assert!(parse_ir_opt("on"));
        assert!(!parse_ir_opt("off"));
    }

    /// Verifies the register-allocator toggle parses its canonical spellings.
    #[test]
    fn regalloc_parses_linear_and_stack() {
        assert!(parse_regalloc("linear"));
        assert!(!parse_regalloc("stack"));
    }

    /// Verifies `--web` sets the web flag on the parsed config.
    #[test]
    fn web_flag_sets_web() {
        let args = vec!["elephc".into(), "--web".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.web);
        assert_eq!(config.web_isolation, WebIsolation::Worker);
        assert!(!config.web_application);
    }

    /// Both lifecycle spellings retain request semantics unless application is explicit.
    #[test]
    fn web_lifecycle_selects_application_explicitly() {
        for (value, expected) in [("request", false), ("application", true)] {
            for flags in [vec![format!("--web-lifecycle={value}")], vec!["--web-lifecycle".into(), value.into()]] {
                let mut args = vec!["elephc".into(), "--web".into()];
                args.extend(flags);
                args.push("app.php".into());
                assert_eq!(compile_config(&args).web_application, expected);
            }
        }
    }

    /// Verifies all explicit web-isolation spellings select their compile-time model.
    #[test]
    fn web_isolation_parses_all_modes() {
        for (value, expected) in [
            ("worker", WebIsolation::Worker),
            ("pool", WebIsolation::Pool),
            ("request", WebIsolation::Request),
        ] {
            let args = vec![
                "elephc".into(),
                "--web".into(),
                format!("--web-isolation={value}"),
                "app.php".into(),
            ];
            assert_eq!(compile_config(&args).web_isolation, expected);
        }
    }

    /// Verifies the split spelling selects the same mode as the equals spelling.
    #[test]
    fn web_isolation_accepts_split_form() {
        let args = vec![
            "elephc".into(),
            "--web".into(),
            "--web-isolation".into(),
            "pool".into(),
            "app.php".into(),
        ];
        assert_eq!(compile_config(&args).web_isolation, WebIsolation::Pool);
    }

    /// Verifies the absence of `--web` leaves the web flag off.
    #[test]
    fn no_web_flag_defaults_off() {
        let args = vec!["elephc".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(!config.web);
        assert_eq!(config.web_isolation, WebIsolation::Worker);
    }

    /// Verifies every maintained PHP minor maps to its exact compatibility profile.
    #[test]
    fn maintained_php_versions_parse() {
        assert_eq!(parse_php_version("8.0").version_id(), 80000);
        assert_eq!(parse_php_version("8.1").version_id(), 80100);
        assert_eq!(parse_php_version("8.2").version_id(), 80200);
        assert_eq!(parse_php_version("8.3").version_id(), 80300);
        assert_eq!(parse_php_version("8.4").version_id(), 80400);
        assert_eq!(parse_php_version("8.5").version_id(), 80500);
        assert_eq!(parse_php_version("8.6").version_id(), 80600);
    }

    /// Verifies both CLI spellings store the selected PHP compatibility profile.
    #[test]
    fn php_version_flag_accepts_split_and_equals_forms() {
        let split = vec![
            "elephc".into(),
            "--php-version".into(),
            "8.3".into(),
            "app.php".into(),
        ];
        let equals = vec![
            "elephc".into(),
            "--php-version=8.4".into(),
            "app.php".into(),
        ];
        assert_eq!(compile_config(&split).php_version, crate::web_prelude::PhpVersion::Php83);
        assert_eq!(compile_config(&equals).php_version, crate::web_prelude::PhpVersion::Php84);
    }

    /// Verifies the compatibility profile defaults to the newest maintained PHP minor.
    #[test]
    fn php_version_defaults_to_85() {
        let args = vec!["elephc".into(), "app.php".into()];
        let config = compile_config(&args);
        assert_eq!(config.php_version, crate::web_prelude::PhpVersion::Php85);
    }

    /// Verifies `--with-pdo` records the crate for force-link/prelude forcing
    /// without touching the web mode.
    #[test]
    fn with_pdo_records_forced_crate() {
        let args = vec!["elephc".into(), "--with-pdo".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.with_crates.contains("pdo"));
        assert!(!config.web);
    }

    /// Verifies `--with-iconv` records the charset bridge for force-linking.
    #[test]
    fn with_iconv_records_forced_crate() {
        let args = vec!["elephc".into(), "--with-iconv".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.with_crates.contains("iconv"));
        assert!(!config.web);
    }

    /// Retains the standalone native reference bridge without enabling eval or web modes.
    #[test]
    fn with_reference_records_forced_crate() {
        let args = vec!["elephc".into(), "--with-reference".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.with_crates.contains("reference"));
        assert!(!config.with_crates.contains("eval"));
        assert!(!config.web);
    }

    /// Verifies `--with-zip` records the archive bridge for force-linking and prelude forcing.
    #[test]
    fn with_zip_records_forced_crate() {
        let args = vec!["elephc".into(), "--with-zip".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.with_crates.contains("zip"));
        assert!(!config.web);
    }

    /// Verifies `--with-regex` records the dynamic-code regex capability without web mode.
    #[test]
    fn with_regex_records_runtime_capability() {
        let args = vec![
            "elephc".into(),
            "--with-regex".into(),
            "app.php".into(),
        ];
        let config = compile_config(&args);
        assert!(config.with_crates.contains("regex"));
        assert!(!config.web);
    }

    /// Verifies `--with-mysqli` records the runtime capability that force-injects
    /// the mysqli prelude (which links the shared `elephc_pdo` archive), without
    /// touching web mode.
    #[test]
    fn with_mysqli_records_runtime_capability() {
        let args = vec![
            "elephc".into(),
            "--with-mysqli".into(),
            "app.php".into(),
        ];
        let config = compile_config(&args);
        assert!(config.with_crates.contains("mysqli"));
        assert!(!config.web);
    }

    /// Verifies a project `[ini]` memory_limit added after CLI parsing still grows the
    /// default arena, and that a hexadecimal startup quantity is accepted by the same pass.
    #[test]
    fn merged_project_memory_limit_sizes_the_arena() {
        let args = ["elephc", "app.php"].map(str::to_string);
        let mut config = compile_config(&args);
        config.ini_overrides = vec![("memory_limit".into(), "256M".into())];
        config.heap_size = 134_217_728;
        config.heap_size_explicit = false;
        super::apply_startup_memory_limit(&mut config, false);
        assert_eq!(config.heap_size, 256 * 1024 * 1024);

        config.ini_overrides = vec![("memory_limit".into(), "0x800000".into())];
        config.heap_size = 134_217_728;
        super::apply_startup_memory_limit(&mut config, false);
        assert_eq!(config.heap_size, 134_217_728);
        assert_eq!(
            crate::codegen_support::startup_memory_limit_value("0x800000"),
            Some(8 * 1024 * 1024)
        );
    }

    /// Verifies multiple `--with-<name>` flags accumulate into the forced set.
    #[test]
    fn multiple_with_crates_accumulate() {
        let args = vec![
            "elephc".into(),
            "--with-pdo".into(),
            "--with-tls".into(),
            "--with-pcntl".into(),
            "app.php".into(),
        ];
        let config = compile_config(&args);
        assert!(config.with_crates.contains("pdo"));
        assert!(config.with_crates.contains("tls"));
        assert!(config.with_crates.contains("pcntl"));
    }

    /// Verifies `--with-web` aliases `--web` (full web mode) instead of being
    /// recorded as a plain force-link crate, since elephc_web owns the entry point.
    #[test]
    fn with_web_aliases_web_mode() {
        let args = vec!["elephc".into(), "--with-web".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.web);
        assert!(config.with_crates.is_empty());
    }

    /// Verifies the default has no forced crates so non-`--with` builds are unaffected.
    #[test]
    fn no_with_flag_defaults_empty() {
        let args = vec!["elephc".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.with_crates.is_empty());
    }

    /// Verifies `--ini KEY=VALUE` splits on the first `=`, trims the key, and preserves a value
    /// that itself contains `=`; an empty or `=`-less assignment is rejected.
    #[test]
    fn ini_assignment_splits_on_first_equals() {
        assert_eq!(
            parse_ini_assignment("opcache.enable_cli=1").unwrap(),
            ("opcache.enable_cli".to_string(), "1".to_string())
        );
        // Value keeps later `=` intact (split on FIRST `=`).
        assert_eq!(
            parse_ini_assignment("opcache.blacklist_filename=a=b").unwrap(),
            ("opcache.blacklist_filename".to_string(), "a=b".to_string())
        );
        // A stray space around the key is trimmed.
        assert_eq!(
            parse_ini_assignment(" opcache.jit =tracing").unwrap(),
            ("opcache.jit".to_string(), "tracing".to_string())
        );
        assert!(parse_ini_assignment("no_equals_here").is_err());
        assert!(parse_ini_assignment("=value").is_err());
    }

    /// Verifies repeated `--ini` flags (both split and `=` spellings) accumulate in order, and
    /// the default is an empty override list.
    #[test]
    fn ini_flags_accumulate_in_order() {
        let args = vec![
            "elephc".into(),
            "--ini".into(),
            "opcache.enable_cli=1".into(),
            "--ini=opcache.jit=tracing".into(),
            "app.php".into(),
        ];
        let config = compile_config(&args);
        assert_eq!(
            config.ini_overrides,
            vec![
                ("opcache.enable_cli".to_string(), "1".to_string()),
                ("opcache.jit".to_string(), "tracing".to_string()),
            ]
        );

        let no_ini = compile_config(&["elephc".into(), "app.php".into()]);
        assert!(no_ini.ini_overrides.is_empty());
    }

    /// Verifies `--strict-php` sets the strict-PHP flag on the parsed config.
    #[test]
    fn strict_php_flag_sets_strict() {
        let args = vec!["elephc".into(), "--strict-php".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.strict_php);
    }

    /// Verifies the absence of `--strict-php` leaves strict mode off.
    #[test]
    fn no_strict_php_flag_defaults_off() {
        let args = vec!["elephc".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(!config.strict_php);
    }

    /// Verifies strict mode and conditional symbols may coexist for mixed PHP/LFC projects.
    #[test]
    fn strict_php_with_define_is_accepted() {
        let args = vec![
            "elephc".into(),
            "--strict-php".into(),
            "--define".into(),
            "FEATURE".into(),
            "app.lfc".into(),
        ];
        let config = compile_config(&args);
        assert!(config.strict_php);
        assert!(config.defines.contains("FEATURE"));
    }

    /// Verifies `--strict-locals` sets the strict_locals flag on the parsed config.
    #[test]
    fn strict_locals_flag_sets_strict_locals() {
        let args = vec!["elephc".into(), "--strict-locals".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.strict_locals);
    }

    /// Verifies the absence of `--strict-locals` defaults to permissive local retyping.
    #[test]
    fn no_strict_locals_flag_defaults_off() {
        let args = vec!["elephc".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(!config.strict_locals);
    }

    /// Verifies `--quiet` sets the quiet flag.
    #[test]
    fn quiet_flag_sets_quiet() {
        let args = vec!["elephc".into(), "--quiet".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.quiet);
    }

    /// Verifies `-q` is accepted as a short alias for `--quiet`.
    #[test]
    fn short_quiet_flag_sets_quiet() {
        let args = vec!["elephc".into(), "-q".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(config.quiet);
    }

    /// Verifies quiet defaults to false when not passed.
    #[test]
    fn quiet_defaults_to_false() {
        let args = vec!["elephc".into(), "app.php".into()];
        let config = compile_config(&args);
        assert!(!config.quiet);
    }

    /// Verifies `--help` is detected anywhere in the argument list.
    #[test]
    fn wants_help_detects_long_flag_anywhere() {
        let args = vec![
            "elephc".into(),
            "--check".into(),
            "--help".into(),
            "app.php".into(),
        ];
        assert!(wants_help(&args));
    }

    /// Verifies `-h` is detected as the short alias for `--help`.
    #[test]
    fn wants_help_detects_short_flag() {
        let args = vec!["elephc".into(), "-h".into()];
        assert!(wants_help(&args));
    }

    /// Verifies a normal argument list without `--help`/`-h` is not mistaken for a help request.
    #[test]
    fn wants_help_false_without_help_flag() {
        let args = vec!["elephc".into(), "app.php".into()];
        assert!(!wants_help(&args));
    }

    /// Verifies `--version` is detected anywhere in the argument list.
    #[test]
    fn wants_version_detects_long_flag_anywhere() {
        let args = vec![
            "elephc".into(),
            "--check".into(),
            "--version".into(),
            "app.php".into(),
        ];
        assert!(wants_version(&args));
    }

    /// Verifies `-V` is detected as the short alias for `--version`.
    #[test]
    fn wants_version_detects_short_flag() {
        let args = vec!["elephc".into(), "-V".into()];
        assert!(wants_version(&args));
    }

    /// Verifies normal arguments are not mistaken for a version request.
    #[test]
    fn wants_version_false_without_version_flag() {
        let args = vec!["elephc".into(), "app.php".into()];
        assert!(!wants_version(&args));
    }

    /// The report a release probe reads must name every bridge in the table.
    ///
    /// This is the whole mechanism: the probe unpacks a tarball and asks the
    /// binary inside it which archives it needs, so a bridge the report omits
    /// is a bridge the probe cannot check was packed — silently, and only in
    /// the shipped artifact, which is the one place no in-repo test can look.
    /// Derived from `crate_flag_names()` so the next bridge is covered by the
    /// edit that declares it rather than by anyone remembering this test.
    #[test]
    fn the_capability_report_names_every_bridge_archive() {
        let report = super::capability_report();
        for flag in crate::linker::crate_flag_names() {
            let archive = crate::linker::archive_filename_for_flag(flag)
                .expect("every bridge flag resolves to an archive");
            assert!(
                report.contains(&archive),
                "--print-capabilities never names `{archive}`, so the release \
                 probe cannot check that it was packed beside the binary"
            );
        }
    }

    /// Returns the tab-separated fields after `<kind>\t<name>` for one capability line.
    fn capability_fields(report: &str, name: &str) -> Vec<String> {
        report
            .lines()
            .map(|line| line.split('\t').collect::<Vec<_>>())
            .find(|fields| fields.get(1) == Some(&name))
            .unwrap_or_else(|| panic!("no capability line for {name} in:\n{report}"))
            .into_iter()
            .skip(2)
            .map(str::to_string)
            .collect()
    }

    /// Every bridge's managed native packages appear as `native:` fields on its line.
    ///
    /// The release probe adds exactly these packages before `--with-<name>`, so a
    /// bridge that gains a package in the linker table is prepared by the probe
    /// without anyone editing the script.
    #[test]
    fn the_capability_report_names_every_bridge_native_package() {
        let report = super::capability_report();
        for flag in super::with_flag_names() {
            let Some(library) = crate::linker::bridge_lib_for_flag(flag) else { continue };
            let fields = capability_fields(&report, flag);
            for package in crate::linker::native_packages_for_libraries(&[library.to_string()]) {
                assert!(
                    fields.contains(&format!("native:{package}")),
                    "--print-capabilities omits native:{package} for {flag}; fields: {fields:?}"
                );
            }
        }
        assert!(capability_fields(&report, "openssl").contains(&"native:openssl-crypto".to_string()));
        assert!(!capability_fields(&report, "tls").iter().any(|field| field.starts_with("native:")));
    }

    /// Packages from the runtime features a flag forces are reported, after archives.
    #[test]
    fn the_capability_report_names_forced_feature_native_packages() {
        let report = super::capability_report();
        let mbstring = capability_fields(&report, "mbstring");
        assert_eq!(
            mbstring,
            ["libelephc_mbstring.a", "native:pcre2", "native:oniguruma"],
            "mbstring line: {mbstring:?}"
        );
        assert_eq!(capability_fields(&report, "regex"), ["native:pcre2"]);
        assert!(capability_fields(&report, "mysqli").is_empty());
    }

    /// Every accepted `--with-<name>` must be advertised on the `--help` line.
    ///
    /// The list was literal once and drifted: `iconv` was accepted by the
    /// parser and absent from `--help`, so the reference text described a
    /// smaller compiler than the binary printing it.
    #[test]
    fn help_advertises_every_accepted_capability() {
        let help = super::help_text();
        assert!(
            !help.contains("{CAPABILITIES}"),
            "the capability placeholder reached the user unsubstituted"
        );
        let line = help
            .lines()
            .find(|line| line.contains("--with-NAME"))
            .expect("--help documents --with-NAME");
        for name in super::with_flag_names() {
            assert!(
                line.contains(name),
                "--help never advertises --with-{name}, which the parser accepts"
            );
        }
    }

    /// Verifies `--print-capabilities` is detected anywhere in the argument list.
    #[test]
    fn wants_capabilities_detects_the_flag_anywhere() {
        let args = vec![
            "elephc".into(),
            "app.php".into(),
            "--print-capabilities".into(),
        ];
        assert!(super::wants_capabilities(&args));
        assert!(!super::wants_capabilities(&["elephc".into(), "app.php".into()]));
    }

    /// Verifies help exposes both the current compiler version and its version flags.
    #[test]
    fn help_includes_version_and_version_flags() {
        assert!(HELP.contains(&format!("Version: {VERSION}")));
        assert!(HELP.contains("-V, --version"));
    }

    /// Verifies `--mascotte` is detected anywhere in the argument list.
    #[test]
    fn wants_mascotte_detects_flag_anywhere() {
        let args = vec![
            "elephc".into(),
            "--check".into(),
            "--mascotte".into(),
            "app.php".into(),
        ];
        assert!(wants_mascotte(&args));
    }

    /// Verifies a normal argument list without `--mascotte` is not mistaken for one.
    #[test]
    fn wants_mascotte_false_without_flag() {
        let args = vec!["elephc".into(), "app.php".into()];
        assert!(!wants_mascotte(&args));
    }

    /// Verifies a parameter-error message is formatted as `error: <message>`
    /// followed by the short usage line and the `--help` hint, so every
    /// parsing failure (unknown flag, bad value, missing file) reads the same way.
    #[test]
    fn format_fail_message_has_error_prefix_usage_and_hint() {
        let msg = format_fail_message("Unknown flag: --bogus");
        assert!(msg.starts_with("error: Unknown flag: --bogus"));
        assert!(msg.contains(USAGE));
        assert!(msg.contains("Run 'elephc --help' for more information."));
    }

    /// Verifies only an exact first positional `native` selects the package command family.
    #[test]
    fn exact_first_native_token_selects_native_command() {
        let args = vec!["elephc".into(), "native".into(), "list".into()];
        assert!(matches!(
            parse_args(&args),
            Command::Native(NativeCommand::List { .. })
        ));

        let explicit_source = vec!["elephc".into(), "build".into(), "./native".into()];
        let Command::Build(config) = parse_args(&explicit_source) else {
            panic!("explicit source path must remain a compile command");
        };
        assert_eq!(config.filename, "./native");
    }

    /// `build` uses the normal compilation pipeline and accepts its options.
    #[test]
    fn build_command_parses_source_and_options() {
        let args = vec![
            "elephc".into(),
            "build".into(),
            "--quiet".into(),
            "app.php".into(),
        ];
        let Command::Build(config) = parse_args(&args) else {
            panic!("expected explicit build command");
        };
        assert_eq!(config.filename, "app.php");
        assert!(config.quiet);
        assert!(!config.check_only);
        assert_eq!(config.emit, Emit::Executable);
    }

    /// Explicit relative paths preserve access to source files named `build`.
    #[test]
    fn explicit_build_path_remains_a_source_file() {
        let args = vec!["elephc".into(), "build".into(), "./build".into()];
        let Command::Build(config) = parse_args(&args) else {
            panic!("expected a source file");
        };
        assert_eq!(config.filename, "./build");
    }

    /// Verifies that help lists the explicit build command.
    #[test]
    fn help_documents_build_command() {
        assert!(help_text().contains("build <source-file>"));
        assert!(help_text().contains("check <source-file>"));
        assert!(help_text().starts_with("Usage: elephc <COMMAND> [OPTIONS]"));
    }

    /// `check` reuses the build parser with analysis-only mode enabled.
    #[test]
    fn check_command_enables_check_only() {
        let args = vec!["elephc".into(), "check".into(), "--quiet".into(), "app.php".into()];
        let Command::Build(config) = parse_args(&args) else {
            panic!("expected a check build");
        };
        assert_eq!(config.filename, "app.php");
        assert!(config.check_only);
        assert!(config.quiet);
    }

    /// A legacy compile invocation is answered with the full rewritten `build` command.
    #[test]
    fn legacy_invocation_suggests_the_build_command() {
        let args: Vec<String> = ["elephc", "--check", "my app.php"].map(str::to_string).to_vec();
        assert!(unknown_command_message(&args)
            .contains("did you mean `elephc build --check 'my app.php'`?"));
        let source: Vec<String> = ["elephc", "main.lfc", "--web"].map(str::to_string).to_vec();
        assert!(unknown_command_message(&source).contains("`elephc build main.lfc --web`"));
        let typo: Vec<String> = ["elephc", "buidl", "app.php"].map(str::to_string).to_vec();
        assert!(!unknown_command_message(&typo).contains("did you mean"));
    }
}

#[cfg(test)]
mod memoir_tests {
    /// Memoir remains a compiler library with no generated-program bridge or opt-in flag.
    #[test]
    fn memoir_remains_a_compiler_only_library() {
        let manifest: toml::Value = toml::from_str(include_str!(
            "../crates/elephc-memoir/Cargo.toml"
        )).unwrap();
        let crate_types = manifest["lib"]["crate-type"].as_array().unwrap();
        assert_eq!(crate_types.len(), 1);
        assert_eq!(crate_types[0].as_str(), Some("rlib"));
        for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
            assert!(manifest.get(section).is_none_or(|value| value.as_table().is_some_and(|table| table.is_empty())),
                "Memoir must remain dependency-free: {section}");
        }
        assert!(manifest.get("target").is_none(), "target-specific dependencies belong in the compiler adapter");
        assert!(manifest["package"].get("links").is_none(), "Memoir must not own native linkage");
        assert_eq!(crate::linker::bridge_lib_for_flag("memoir"), None);
        assert_eq!(crate::linker::archive_filename_for_flag("memoir"), None);
        assert!(!crate::linker::crate_flag_names().contains(&"memoir"));
        assert!(!super::with_flag_names().contains(&"memoir"));
        let report = super::capability_report();
        assert!(!report.split_whitespace().any(|field| {
            matches!(field, "memoir" | "libelephc_memoir.a" | "native:memoir")
        }), "unexpected Memoir capability in:\n{report}");
    }
}
