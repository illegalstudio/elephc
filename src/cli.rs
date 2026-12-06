//! Purpose:
//! Owns exact top-level command dispatch plus compiler-option parsing and target selection.
//! Routes `elephc build` and `elephc check` to the compiler and requires an explicit command.
//!
//! Called from:
//! - `crate::entry::run()` before invoking `crate::pipeline::compile()`.
//!
//! Key details:
//! - Only an exact `args[1]` of `build`, `check`, `native`, `extension`, `repl`, `monitor`,
//!   or `test` selects a command; anything else besides the global information flags is
//!   rejected, with the rewritten `elephc build` command for a legacy compile invocation.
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

/// Short usage line shown after every parameter error, alongside the `--help` hint.
/// The full categorized reference lives in `HELP`.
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
    args.iter().any(|a| a == "--mascotte")
}

/// Prints the ASCII mascot and a randomly chosen quote to stdout. The index
/// comes from the current time's sub-second microseconds — good enough for a
/// cosmetic banner, no `rand` dependency needed.
pub(crate) fn print_mascotte() {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_micros())
        .unwrap_or(0);
    let quote = ZEN_QUOTES[(micros as usize) % ZEN_QUOTES.len()];
    println!("{}\n\n  \"{}\"\n", MASCOTTE_ART, quote);
}

/// Returns true if `-h` or `--help` appears anywhere in the argument list, so
/// help always wins regardless of position or what else was passed alongside
/// it (e.g. `elephc build --check --help app.php` still shows help).
fn wants_help(args: &[String]) -> bool {
    args.iter().any(|a| a == "-h" || a == "--help")
}

/// Returns true if `-V` or `--version` appears anywhere in the argument list.
fn wants_version(args: &[String]) -> bool {
    args.iter().any(|a| a == "-V" || a == "--version")
}

/// Returns true if `--print-capabilities` appears anywhere in the argument list.
fn wants_capabilities(args: &[String]) -> bool {
    args.iter().any(|a| a == "--print-capabilities")
}

/// Full `--help` reference text, categorized by section. Printed to stdout
/// with exit code 0 — this is a successful, requested action, not an error.
///
/// `{CAPABILITIES}` is substituted by `help_text()` from the capability tables
/// rather than written out here. The list used to be literal, and it was wrong:
/// it never gained `iconv`, so `--help` advertised a smaller compiler than the
/// one the user had, while the typo error beside it — derived from the table —
/// listed it correctly. Print this const directly and that comes back.
pub(crate) const HELP: &str = concat!("Usage: elephc <COMMAND> [OPTIONS]
       elephc build [OPTIONS] <source-file>
       elephc check [OPTIONS] <source-file>

A PHP-to-native AOT compiler
Version: ", env!("CARGO_PKG_VERSION"), "

Commands:
  build <source-file>     Compile a tagged .php or tagless .lfc source file (native
                          executable by default) with the options below
  check <source-file>     Analyze a source file only, no codegen (same as `build --check`)
  help [COMMAND]          Print this help, or keygen/attest/verify help
  keygen [OPTIONS]        Generate an ML-DSA-87 key pair (see `elephc keygen --help`)
  attest <binary>         Sign a final artifact with a build record (see `elephc attest --help`)
  verify <binary>         Verify a build attestation offline (see `elephc verify --help`)
  verify-statement <json> Verify a detached external signature (see `elephc verify-statement --help`)
  native <COMMAND>        Native dependency management (see `elephc native --help`)
  repl                    Interactive PHP through eval (see `elephc repl --help`)
  test [PATH]             Compile and run the test suite under PATH, default `tests`
                          (see `elephc test --help`)
  monitor <TARGET>        Profile a program built with --with-monitoring: a .php
                          source, a binary, or a running service's address;
                          with --apm, a --web service's per-route transactions
                          (see `elephc monitor --help`)

Modes:
  --web                   Compile as a prefork HTTP server
  --web-isolation MODE    worker (default) | pool | request; requires --web
  --web-lifecycle MODE    request (default) | application; application requires worker isolation
  --strict-php            Reject elephc extensions in tagged PHP source; .lfc remains extension-enabled
  --strict-locals         Make an incompatible local retype (e.g. int then string) a compile error instead of a warning

Output modes:
  --check                 Type-check only, no codegen; `elephc check` is the same
                          (mutually exclusive with --emit-ir/--emit-asm)
  --emit-ir               Emit EIR text instead of compiling
  --emit-asm              Emit assembly (.s) instead of linking
  --emit KIND             Output kind: executable (default) | cdylib | staticlib | phpext
                          Aliases: exe/bin | dylib/shared | static/lib (`lib` is staticlib)
  --emit-record           Emit a deterministic <binary>.build.json input record
                          (opt-in; linked artifacts only, not phpext)
  --source-root DIR       Source root for record-relative paths (default: the
                          nearest project manifest, widened to cover config
                          files the build read, else the entry directory)
  --sign-key PATH         Sign the linked artifact during the build (implies
                          --emit-record); post-processing invalidates it
  --sign-out PATH         Build-time attestation path (default: <binary>.attest.json)
  --allow-insecure-key-permissions
                          Accept a --sign-key key more permissive than 0600
  --export-constant NAME  Export a declared constant in phpext output (repeatable)

Target:
  --target TARGET         macos-aarch64 | ios-arm64 | ios-sim-arm64 |
                          linux-aarch64 | linux-x86_64 (default: host)
  --php-version VERSION   8.0 through 8.6 (detected; fallback: 8.5)

Codegen:
  --heap-size=BYTES       Fixed heap size in bytes (default: 134217728)
  --null-repr=MODE        tagged (default) | sentinel
  --regalloc=MODE         linear (default) | stack
  --ir-opt=on|off         EIR optimization passes (default: on; --no-ir-opt is an alias for --ir-opt=off)
  --gc-stats              Print GC statistics at exit
  --counters              Embed per-function call counters (BSS) and print exact call
                          counts to stderr at exit
  --with-monitoring       Embed the profiling capability, dormant until `elephc monitor`
                          asks. Local/--exact captures report exact wall time,
                          allocations, retained objects, DB queries/wait, outgoing
                          network operations/wait and calls, rooted at {main}; file
                          I/O is not measured. A service's
                          default answer is sampled CPU time. Inlined functions
                          fold into their caller (as with --counters).
  --with-monitoring=NAMES Embed it for the named functions only (comma list; trailing
                          `*` matches by prefix; name `{main}` for the top-level root;
                          or use @file with one name per line)
  --with-apm              Embed transaction monitoring alone, without the profiler: a
                          --web service counts with --apm, a library or a program
                          built with --apm-collector counts from its start. Also
                          allowed for a library --emit kind
  --apm-collector HOST:PORT
                          Send the transaction counters to `elephc monitor --apm
                          --listen HOST:PORT` (implies --with-apm unless
                          --with-monitoring is given)
  --apm-transaction CLASS::METHOD
                          Count each call of a method as a transaction of its own,
                          named after it (repeatable; FUNCTION for a function)
  --heap-debug            Enable heap debug instrumentation
  --define SYMBOL         Define a symbol for `ifdef` conditional compilation
  --ini KEY=VALUE         Bake an INI directive override (memory_limit, OPcache, mbstring startup)
  --strict-opcache        Throw when opcache_invalidate() targets AOT-frozen code

Linking:
  --link LIB, -l LIB      Extra library to link
  --link-path DIR, -L DIR Extra library search path
  --framework NAME        macOS framework to link
  --with-NAME             Force an optional capability ({CAPABILITIES})

Diagnostics:
  --timings               Show a per-phase timing table on stderr
  --report-generics       Summarize monomorphized generic instantiations per
                          template on stderr
  --quiet, -q             Disable progress lines and colorized output
  --source-map            Emit a .map source map alongside the assembly
  --debug-info            Embed DWARF line info for debuggers
  --keep-symbols          Keep the symbol table (stripped by default; for profilers)

Other:
  -h, --help              Print this help and exit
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
    /// Emit a deterministic `<bin>.build.json` record (opt-in; normal builds
    /// produce no extra artifact and hash no source).
    pub(crate) emit_record: bool,
    /// Optional source-root override for record-relative paths.
    pub(crate) source_root: Option<String>,
    /// Sign the linked artifact during the build. Implies `emit_record`.
    pub(crate) sign_key: Option<String>,
    /// Optional output path for the build-time attestation.
    pub(crate) sign_out: Option<String>,
    /// Accept a `--sign-key` private key more permissive than 0600.
    pub(crate) sign_allow_insecure_key_permissions: bool,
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
}

/// A fully parsed build, REPL, test, monitoring, extension, or native package invocation.
pub(crate) enum Command {
    /// One interactive eval session, or its isolated host build subprocess.
    Repl(crate::repl::ReplCommand),
    /// A source build selected by `elephc build`, or analysis only through `elephc check`.
    Build(CliConfig),
    /// Generate an ML-DSA-87 key pair for build attestations.
    Keygen(crate::attestation::cli::KeygenCommand),
    /// Sign a final artifact with a build record.
    Attest(crate::attestation::cli::AttestCommand),
    /// Verify a build attestation offline.
    Verify(crate::attestation::cli::VerifyCommand),
    /// Verify a detached external signature over an exported in-toto statement.
    VerifyStatement(crate::attestation::cli::VerifyStatementCommand),
    /// One validated `elephc native` subcommand.
    Native(NativeCommand),
    /// One validated `elephc extension` hosted-extension command.
    PhpExt(crate::php_ext::cli::PhpExtCommand),
    /// One validated `elephc monitor` sampling invocation.
    Monitor(crate::monitor::MonitorCommand),
    /// One `elephc test` run: compile the suite under a path and run it.
    Test(crate::test_command::TestCommand),
}

/// Dispatches exact top-level command names and global information flags.
pub(crate) fn parse_args(args: &[String]) -> Command {
    if args.get(1).map(String::as_str) == Some("help") {
        match args.get(2).map(String::as_str) {
            Some("keygen") => print!("{}", crate::attestation::cli::KEYGEN_HELP),
            Some("attest") => print!("{}", crate::attestation::cli::ATTEST_HELP),
            Some("verify") => print!("{}", crate::attestation::cli::VERIFY_HELP),
            Some("verify-statement") => {
                print!("{}", crate::attestation::cli::VERIFY_STATEMENT_HELP)
            }
            _ => println!("{}", help_text()),
        }
        process::exit(0);
    }
    if args.get(1).map(String::as_str) == Some("keygen") {
        use crate::attestation::cli::{parse_keygen_args, ParseOutcome};
        return match parse_keygen_args(&args[2..]) {
            Ok(ParseOutcome::Command(command)) => Command::Keygen(command),
            Ok(ParseOutcome::Help(help)) => {
                print!("{help}");
                process::exit(0);
            }
            Err(error) => {
                eprintln!("{error}\n\n{}", crate::attestation::cli::KEYGEN_HELP);
                process::exit(crate::attestation::EXIT_USAGE);
            }
        };
    }
    if args.get(1).map(String::as_str) == Some("attest") {
        use crate::attestation::cli::{parse_attest_args, ParseOutcome};
        return match parse_attest_args(&args[2..]) {
            Ok(ParseOutcome::Command(command)) => Command::Attest(command),
            Ok(ParseOutcome::Help(help)) => {
                print!("{help}");
                process::exit(0);
            }
            Err(error) => {
                eprintln!("{error}\n\n{}", crate::attestation::cli::ATTEST_HELP);
                process::exit(crate::attestation::EXIT_USAGE);
            }
        };
    }
    if args.get(1).map(String::as_str) == Some("verify-statement") {
        use crate::attestation::cli::{parse_verify_statement_args, ParseOutcome};
        return match parse_verify_statement_args(&args[2..]) {
            Ok(ParseOutcome::Command(command)) => Command::VerifyStatement(command),
            Ok(ParseOutcome::Help(help)) => {
                print!("{help}");
                process::exit(0);
            }
            Err(error) => {
                eprintln!(
                    "{error}\n\n{}",
                    crate::attestation::cli::VERIFY_STATEMENT_HELP
                );
                process::exit(crate::attestation::EXIT_USAGE);
            }
        };
    }
    if args.get(1).map(String::as_str) == Some("verify") {
        use crate::attestation::cli::{parse_verify_args, ParseOutcome};
        return match parse_verify_args(&args[2..]) {
            Ok(ParseOutcome::Command(command)) => Command::Verify(command),
            Ok(ParseOutcome::Help(help)) => {
                print!("{help}");
                process::exit(0);
            }
            Err(error) => {
                eprintln!("{error}\n\n{}", crate::attestation::cli::VERIFY_HELP);
                process::exit(crate::attestation::EXIT_USAGE);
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
    if args.get(1).map(String::as_str) == Some("monitor") {
        return match crate::monitor::parse_monitor_args(&args[2..]) {
            Ok(command) => Command::Monitor(command),
            Err(error) => {
                eprintln!("{error}\n\n{}", crate::monitor::MONITOR_USAGE);
                process::exit(1);
            }
        };
    }
    if args.get(1).map(String::as_str) == Some("extension") {
        use crate::php_ext::cli::{parse_php_ext_args, php_ext_help, PhpExtParseOutcome};
        return match parse_php_ext_args(&args[2..]) {
            Ok(PhpExtParseOutcome::Command(command)) => Command::PhpExt(command),
            Ok(PhpExtParseOutcome::Help(help)) => {
                print!("{help}");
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
            println!("{}", help_text());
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
        match args.get(1) {
            Some(_) => fail(&unknown_command_message(args)),
            None => fail("no command given"),
        }
    }

    match parse_native_args(&args[2..]) {
        Ok(NativeParseOutcome::Command(command)) => Command::Native(command),
        Ok(NativeParseOutcome::Help(help)) => {
            print!("{help}");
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
        println!("{}", help_text());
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
    let mut emit_record = false;
    let mut source_root: Option<String> = None;
    let mut sign_key: Option<String> = None;
    let mut sign_out: Option<String> = None;
    let mut sign_allow_insecure = false;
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
        if let Some(val) = arg.strip_prefix("--heap-size=") {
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
            // Selective instrumentation: exactness where it was asked for, full
            // speed everywhere else. `@file` reads one name per line, because a
            // useful set outgrows a command line quickly — and a set produced by
            // a previous sampled run is exactly how you would build one.
            let names = match spec.strip_prefix('@') {
                Some(path) => match std::fs::read_to_string(path) {
                    Ok(text) => text
                        .lines()
                        .map(str::trim)
                        .filter(|line| !line.is_empty() && !line.starts_with('#'))
                        .map(str::to_string)
                        .collect::<Vec<_>>(),
                    Err(error) => fail(&format!("--with-monitoring=@{path}: {error}")),
                },
                None => spec
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>(),
            };
            if names.is_empty() {
                fail("--with-monitoring=<names> needs at least one function name");
            }
            instrument = crate::codegen::Instrumentation::Only(names);
            with_crates.extend(MONITORING_BRIDGES.iter().map(|s| s.to_string()));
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
        } else if arg == "--emit-record" {
            emit_record = true;
        } else if arg == "--source-root" {
            i += 1;
            let value = required_value(args, i, "Missing directory after --source-root");
            if value.is_empty() || value.starts_with('-') {
                fail("--source-root requires a directory");
            }
            source_root = Some(value);
        } else if let Some(value) = arg.strip_prefix("--source-root=") {
            if value.is_empty() || value.starts_with('-') {
                fail("--source-root requires a directory");
            }
            source_root = Some(value.to_string());
        } else if arg == "--sign-key" {
            i += 1;
            let value = required_value(args, i, "Missing key path after --sign-key");
            if value.is_empty() || value.starts_with('-') {
                fail("--sign-key requires a key path");
            }
            sign_key = Some(value);
        } else if let Some(value) = arg.strip_prefix("--sign-key=") {
            if value.is_empty() || value.starts_with('-') {
                fail("--sign-key requires a key path");
            }
            sign_key = Some(value.to_string());
        } else if arg == "--sign-out" {
            i += 1;
            let value = required_value(args, i, "Missing path after --sign-out");
            if value.is_empty() || value.starts_with('-') {
                fail("--sign-out requires a path");
            }
            sign_out = Some(value);
        } else if let Some(value) = arg.strip_prefix("--sign-out=") {
            if value.is_empty() || value.starts_with('-') {
                fail("--sign-out requires a path");
            }
            sign_out = Some(value.to_string());
        } else if arg == "--allow-insecure-key-permissions" {
            sign_allow_insecure = true;
        } else if arg == "--emit" {
            i += 1;
            emit = parse_required_emit(args, i);
        } else if let Some(value) = arg.strip_prefix("--emit=") {
            emit = parse_emit(value);
        } else if arg == "--export-constant" {
            i += 1;
            let name = args.get(i).filter(|name| !name.is_empty() && !name.starts_with('-'))
                .unwrap_or_else(|| fail("--export-constant requires a constant name"));
            export_constants.push(name.clone());
        } else if let Some(name) = arg.strip_prefix("--export-constant=") {
            if name.is_empty() { fail("--export-constant requires a constant name"); }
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
        } else if let Some(value) = arg.strip_prefix("--null-repr=") {
            null_repr = parse_null_repr(value);
        } else if let Some(value) = arg.strip_prefix("--regalloc=") {
            regalloc_linear = parse_regalloc(value);
        } else if let Some(value) = arg.strip_prefix("--ir-opt=") {
            ir_opt = parse_ir_opt(value);
        } else if arg == "--no-ir-opt" {
            ir_opt = false;
        } else if arg == "--define" {
            i += 1;
            let symbol = required_value(args, i, "Missing symbol after --define");
            if let Err(message) = validate_define_symbol(&symbol) {
                fail(message);
            }
            defines.insert(symbol);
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
            // `--with-web` aliases the full `--web` mode (it owns the program
            // entry point); every other known bridge or runtime capability is
            // recorded for pipeline forcing. An unknown name is a hard error
            // so a typo never silently no-ops.
            if name == "web" {
                web = true;
            } else if name == "apm" {
                // Transaction monitoring without the profiler: the probe's
                // counters and transports, no instrumentation and no sampler.
                with_crates.insert("probe".to_string());
            } else if name == "monitoring" {
                // One flag for the whole capability. `--probe` and `--instrument`
                // used to be two ways to ask a related question, and the answer to
                // "which one do I want" was always "it depends where I am running"
                // — which is exactly the distinction this removes. The binary
                // carries both mechanisms and stays dormant; `monitor` decides at
                // run time what to collect.
                instrument = crate::codegen::Instrumentation::All;
                with_crates.extend(MONITORING_BRIDGES.iter().map(|s| s.to_string()));
            } else if with_flag_is_known(name) {
                with_crates.insert(name.to_string());
            } else {
                fail(&format!(
                    "Unknown capability for --with-{}: expected one of: {}",
                    name,
                    with_flag_names().join(", ")
                ));
            }
        } else if arg.starts_with("--") {
            fail(&format!("Unknown flag: {}", arg));
        } else {
            filename_arg = Some(arg.clone());
        }
        i += 1;
    }

    let filename = match filename_arg {
        Some(filename) => filename,
        None => fail("no source file given"),
    };
    let output_modes = usize::from(emit_ir) + usize::from(emit_asm) + usize::from(check_only);
    if output_modes > 1 {
        fail("--emit-ir, --emit-asm, and --check are mutually exclusive");
    }
    if let Err(message) = validate_target_output(target, emit, check_only, emit_ir) {
        fail(message);
    }
    if !export_constants.is_empty() && emit != Emit::Phpext {
        fail("--export-constant requires --emit phpext");
    }
    if web && check_only {
        fail("--web cannot be combined with --check");
    }
    // --web restructures the process entry point, which a library artifact does
    // not have: both library kinds are incompatible with it for the same reason.
    if web && emit.is_library() {
        fail("--web cannot be combined with a library --emit kind (cdylib, staticlib, phpext)");
    }
    // A library has no `main`, and `main` is where the profiling runtimes are
    // initialized. Accepting this produced a library carrying an enter/exit hook
    // at every call site with nothing able to arm them — the cost of the
    // capability without the capability. Turning a library on would need an
    // initialization ABI the host calls, which does not exist.
    // A collector to send to, or transactions to count, need the counters.
    if apm_collector.is_some() || !apm_transactions.is_empty() {
        with_crates.insert("probe".to_string());
    }
    if emit == Emit::Phpext && with_crates.contains("probe") {
        fail(
            "--with-apm cannot be combined with --emit phpext: PHP itself runs the extension, \
             and its requests are PHP's to count",
        );
    }
    if emit.is_library() && !matches!(instrument, crate::codegen::Instrumentation::Off) {
        fail(
            "--with-monitoring cannot be combined with a library --emit kind: a library has no \
             main, so the profiling runtime is never initialized and the hooks it \
             embeds can never be activated",
        );
    }
    if web && emit_asm {
        fail("--web cannot be combined with --emit-asm");
    }
    if web && emit_ir {
        fail("--web cannot be combined with --emit-ir");
    }
    if web_isolation_explicit && !web {
        fail("--web-isolation requires --web (or --with-web)");
    }
    if web_lifecycle_explicit && !web {
        fail("--web-lifecycle requires --web (or --with-web)");
    }
    if web_application && web_isolation != WebIsolation::Worker {
        fail("--web-lifecycle=application requires --web-isolation=worker");
    }
    if sign_out.is_some() && sign_key.is_none() {
        fail("--sign-out requires --sign-key");
    }
    if sign_allow_insecure && sign_key.is_none() {
        fail("--allow-insecure-key-permissions requires --sign-key");
    }
    if sign_key.is_some() {
        emit_record = true;
    }
    if emit_record && (check_only || emit_ir || emit_asm) {
        fail("--emit-record requires a linked artifact (not --check, --emit-ir or --emit-asm)");
    }
    if emit_record && emit == Emit::Phpext {
        fail("--emit-record is not supported with --emit phpext yet");
    }
    if source_root.is_some() && !emit_record {
        fail("--source-root requires --emit-record");
    }
    if emit_record {
        // Input hashing is opt-in and must be live before php-profile and project
        // readers consult their composer/manifest files.
        crate::attestation::input_hash::begin();
    }

    // With no explicit `--php-version`, take the profile the project already declares. Every
    // source is optional at every level, so a lone `.php` file still resolves to the default
    // without needing a manifest — see `php_profile::resolve`.
    if php_version_provenance == crate::php_profile::Provenance::Default {
        let resolved = crate::php_profile::resolve::resolve(std::path::Path::new(&filename));
        php_version = resolved.profile;
        php_version_provenance = resolved.provenance;
        // Emitted here rather than carried into the config: these report how the ANSWER was
        // reached (a clamped pin, an unreadable manifest), so they belong with the decision
        // and are silent whenever it was unambiguous.
        for note in resolved.notes {
            eprintln!("  note: {note}");
        }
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
        emit_record,
        source_root,
        sign_key,
        sign_out,
        sign_allow_insecure_key_permissions: sign_allow_insecure,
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
    };
    apply_startup_memory_limit(&mut config, false);
    config
}

/// Applies the startup `memory_limit` floor and arena sizing to the merged INI list.
///
/// Called once after CLI parsing and again after the project manifest's `[ini]` entries are
/// prepended, because those entries can add a `memory_limit` that the CLI-only heap-sizing
/// pass never saw. The explicit `--heap-size` cap is carried through, so a project limit above
/// it fails instead of being silently clamped.
pub(crate) fn apply_startup_memory_limit(config: &mut CliConfig, warn: bool) {
    refuse_startup_memory_limit_below_floor(&mut config.ini_overrides);
    let Some((_, value)) = config
        .ini_overrides
        .iter()
        .rev()
        .find(|(key, _)| key.eq_ignore_ascii_case("memory_limit"))
    else {
        return;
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
            fail(&format!(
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
                eprintln!(
                    "Warning: Failed to set memory limit to {limit} bytes (Current memory usage is {STARTUP_MEMORY_FLOOR} bytes)"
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

/// Renders `HELP` with the accepted `--with-<name>` list substituted in.
pub(crate) fn help_text() -> String {
    HELP.replace("{CAPABILITIES}", &with_flag_names().join(", "))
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
/// The bridges a capability that is not a bridge of its own links:
/// `monitoring` both mechanisms, `apm` the probe alone.
fn capability_bridges(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "monitoring" => Some(&MONITORING_BRIDGES),
        "apm" => Some(&["probe"]),
        _ => None,
    }
}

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

/// Parse the required emit-kind argument at the given index, or fail if missing.
fn parse_required_emit(args: &[String], index: usize) -> Emit {
    if index < args.len() {
        parse_emit(&args[index])
    } else {
        fail("Missing emit kind after --emit (expected: executable, cdylib, staticlib, phpext)")
    }
}

/// Parse an emit-kind string into an `Emit` value, or fail with an error message.
fn parse_emit(value: &str) -> Emit {
    match value {
        "executable" | "exe" | "bin" => Emit::Executable,
        "cdylib" | "dylib" | "shared" => Emit::Cdylib,
        "staticlib" | "static" | "lib" => Emit::Staticlib,
        "phpext" => Emit::Phpext,
        other => fail(&format!(
            "Invalid --emit kind '{}': expected one of: executable, cdylib, staticlib, phpext",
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
        Ok(n) if (65_536..=MAX_HEAP_SIZE).contains(&n) => n,
        Ok(n) if n > MAX_HEAP_SIZE => fail(&format!(
            "Invalid --heap-size: {} exceeds the maximum supported heap of {} bytes",
            n, MAX_HEAP_SIZE
        )),
        _ => fail("Invalid --heap-size: must be a number >= 65536"),
    }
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

/// Validates an ifdef symbol supplied via `--define`, rejecting an empty symbol.
///
/// Kept pure (no IO/exit) so both the `--define SYMBOL` and `--define=SYMBOL` forms
/// can share one consistent rule and the rejection can be unit-tested.
fn validate_define_symbol(symbol: &str) -> Result<(), &'static str> {
    if symbol.is_empty() {
        return Err("Invalid --define: symbol cannot be empty");
    }
    Ok(())
}

/// Builds the full parameter-error text: an `error: ` prefix, the short usage
/// line, and a hint to run `--help` for the full reference. Kept pure (no
/// IO/exit) so the format can be unit-tested without spawning a process.
fn format_fail_message(message: &str) -> String {
    format!(
        "error: {}\n\n{}\n\nRun 'elephc --help' for more information.",
        message, USAGE
    )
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
    eprintln!("{}", format_fail_message(message));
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

    /// Verifies `--sign-key` implies a record and accepts its output path.
    #[test]
    fn sign_key_implies_record_and_keeps_sign_out() {
        let config = compile_config(&[
            "elephc".to_string(),
            "--sign-key".to_string(),
            "build.key".to_string(),
            "--sign-out".to_string(),
            "release.attest.json".to_string(),
            "app.php".to_string(),
        ]);
        assert!(config.emit_record);
        assert_eq!(config.sign_key.as_deref(), Some("build.key"));
        assert_eq!(config.sign_out.as_deref(), Some("release.attest.json"));
        assert!(!config.sign_allow_insecure_key_permissions);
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
