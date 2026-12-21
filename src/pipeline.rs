//! Purpose:
//! Orchestrates the full PHP source to native binary compilation flow.
//! Resolves typed managed dependencies only when the selected path performs a final link.
//!
//! Called from:
//! - `crate::entry::run()` after `crate::cli::parse_args()`.
//!
//! Key details:
//! - Pass ordering is observable: magic constants and conditionals run before resolver/name resolution and type checking.
//! - Check/EIR/assembly-only paths return before read-only native artifact resolution.
//! - Every stage returns a `PipelineResult`; only the command-line wrappers below print a
//!   failure and exit, so `crate::api` can run the same pipeline inside another program.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::time::Instant;

use crate::codegen_support::ini_bool;
use crate::cli::CliConfig;
use crate::codegen::platform::Target;
use crate::codegen::Emit;
use crate::codegen::LinkRequirement;
use crate::native_deps::NativeRequirement;
use crate::span::Span;
use crate::source::SourceMode;
use crate::timings::CompileTimings;
use crate::{
    autoload, codegen, debug_info, errors, exports, func_args, ir, ir_lower, ir_passes, lexer,
    codegen_wasm, linker, list_id_prelude, mysqli_prelude, name_resolver, opcache_prelude,
    optimize, parser, pdo_prelude, resolver, runtime_cache, source_map, tz_prelude, types,
    var_export_prelude, web_prelude,
};

mod artifact_io;
pub(crate) use artifact_io::write_artifact;
mod backend;
mod eir_output;
mod frontend;
mod outcome;
mod output;

pub(crate) use outcome::{OutcomeMode, PipelineFailure, PipelineOutcome, PipelineResult, ProducedFiles};
use crate::api::FailureKind;

use output::{dynamic_eval_capability_warning, output_paths, OutputPaths};

/// Keeps source validation and native link rejection consistent for unsupported producer inputs.
const PHPEXT_CORE_RUNTIME_ONLY: &str = "PHP extension output currently requires the core runtime without bridges, hosted extensions, web or process monitoring";

/// Runs the full compilation pipeline from PHP source to native binary.
/// Reads PHP source, tokenizes, parses, resolves names, type-checks, optimizes,
/// generates assembly, and links into a native binary. Exits on any error.
pub(crate) fn compile(config: CliConfig) {
    finish_cli_run(compile_inner(config, EntryKind::Source));
}

/// Completes a command-line run: prints `--emit ir` text on stdout, or reports a failure
/// on stderr and exits with status 1, exactly as the pipeline did before it returned values.
fn finish_cli_run(result: PipelineResult) {
    match result {
        Ok(PipelineOutcome { mode: OutcomeMode::Ir(text), .. }) => print!("{}", text),
        Ok(_) => {}
        Err(failure) => {
            failure.report_to_terminal();
            process::exit(1);
        }
    }
}

/// Runs the pipeline for the library API and returns its outcome instead of exiting.
///
/// `text` replaces the entry file's contents when the caller supplied PHP source directly;
/// `output` places every generated file beside that path instead of beside the entry.
pub(crate) fn run_for_library(
    config: CliConfig,
    text: Option<&str>,
    output: Option<&str>,
) -> PipelineResult {
    compile_inner(config, EntryKind::Library { text, output })
}

/// Returns the executable path a `run` build will produce for this configuration.
pub(crate) fn executable_output_path(config: &CliConfig) -> PathBuf {
    output_paths(
        &config.filename,
        config.target,
        config.emit,
        config.output.as_deref().map(Path::new),
    )
    .bin
}

/// Compiles the embedded REPL host with a logical project source and cache-local outputs.
pub(crate) fn compile_repl(config: CliConfig, output: &str) {
    finish_cli_run(compile_inner(config, EntryKind::ReplHost { output }));
}

/// Compiles an `elephc test` suite: `source` is the synthesized entry (the `require_once`
/// of every test file) whose logical path is `config.filename`, the binary goes to
/// `output`, and compile-time discovery appends the driver for the tests `filter` keeps.
pub(crate) fn compile_test(
    config: CliConfig,
    source: &str,
    output: &str,
    options: &crate::testing_prelude::discover::DriverOptions,
) {
    finish_cli_run(compile_inner(config, EntryKind::TestSuite { source, output, options }));
}

/// How the entry program reaches the pipeline and where its outputs go.
///
/// The REPL host and a test suite are both VIRTUAL entries: generated source with a logical
/// path in the project, outputs under the cache. They differ in what the project contributes:
/// the host compiles no project code, so it skips the autoload registry; a suite is project
/// code, so it keeps it and additionally runs test discovery after autoloading.
#[derive(Clone, Copy)]
pub(crate) enum EntryKind<'a> {
    /// The ordinary command: the entry file on disk, outputs beside it.
    Source,
    /// The embedded REPL host: generated bootstrap, no autoload, outputs at `output`.
    ReplHost { output: &'a str },
    /// An `elephc test` suite: generated entry, ordinary autoload, outputs at `output`,
    /// and the driver synthesized with `options` (filter, isolation, timeout, report).
    TestSuite {
        source: &'a str,
        output: &'a str,
        options: &'a crate::testing_prelude::discover::DriverOptions,
    },
    /// A library API compilation: the entry file on disk, or PHP `text` a caller supplied
    /// under a logical path, with outputs placed at `output` when given.
    Library {
        text: Option<&'a str>,
        output: Option<&'a str>,
    },
}

impl<'a> EntryKind<'a> {
    /// The generated source for a virtual entry, `None` when the file on disk is read.
    fn generated_source(self) -> Option<&'a str> {
        match self {
            Self::Source => None,
            Self::ReplHost { .. } => Some(crate::repl::HOST_SOURCE),
            Self::TestSuite { source, .. } => Some(source),
            Self::Library { text, .. } => text,
        }
    }

    /// Whether the entry text is generated by the compiler itself (and may declare
    /// `extern` functions under the internal source profile), rather than written by a user.
    fn is_compiler_generated(self) -> bool {
        matches!(self, Self::ReplHost { .. } | Self::TestSuite { .. })
    }

    /// The output path override, `None` when outputs go beside the entry file.
    fn output(self) -> Option<&'a str> {
        match self {
            Self::Source => None,
            Self::ReplHost { output } | Self::TestSuite { output, .. } => Some(output),
            Self::Library { output, .. } => output,
        }
    }

    /// Whether the entry is virtual: only its project directory exists on disk.
    fn is_virtual(self) -> bool {
        match self {
            Self::Source => false,
            Self::ReplHost { .. } | Self::TestSuite { .. } => true,
            Self::Library { text, .. } => text.is_some(),
        }
    }

    /// Whether this is the embedded REPL host build.
    fn is_repl_host(self) -> bool {
        matches!(self, Self::ReplHost { .. })
    }

    /// Whether this is an `elephc test` build.
    fn is_test_suite(self) -> bool {
        matches!(self, Self::TestSuite { .. })
    }
}

/// Shares every compiler pass while separating generated host storage from project discovery.
fn compile_inner(config: CliConfig, entry: EntryKind<'_>) -> PipelineResult {
    optimize::with_hosted_output(config.emit == Emit::Phpext, || compile_config(config, entry))
}

/// Runs compiler passes with the output kind's host-callback profile installed.
fn compile_config(mut config: CliConfig, entry: EntryKind<'_>) -> PipelineResult {
    // A direct pipeline caller may hand us a config whose project `[ini]` table was merged
    // without the CLI helper. Reapply the floor, quantity parse, and arena sizing here so the
    // emitted `_heap_limit` always reflects the final merged list. Main's earlier application
    // is idempotent: refused values are already gone and a valid limit never shrinks the arena.
    if let Err(message) = crate::cli::try_apply_startup_memory_limit(&mut config, true) {
        return Err(PipelineFailure::message_with_plain(
            FailureKind::Configuration,
            crate::cli::render_fail_message(&message),
            format!("error: {message}"),
        ));
    }
    let CliConfig {
        filename,
        heap_size,
        heap_size_explicit: _,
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
        apm_include,
        apm_exclude,
        quiet,
        ini_overrides,
        bridge_locator,
        runtime_cache_dir,
        native_cache_dir,
        php_config,
    } = config;
    let filename = filename.as_str();
    crate::progress::init(quiet);
    // ext/uri ships with PHP 8.5. Force-linking its bridge on an older profile would make
    // `extension_loaded('uri')` true while every URI class stays undeclared, so reject the
    // combination instead of exposing a false extension promise.
    if with_crates.contains("uri") && php_version < crate::php_version::PhpVersion::Php85 {
        return Err(PipelineFailure::compile(errors::CompileError::new(
                Span::new(0, 0),
                "--with-uri requires --php-version 8.5 or later",
            )
            .with_file(filename.to_string())));
    }
    // Reject incompatible options before check/EIR output can return without the backend.
    if emit == Emit::Phpext && (web || !extra_link_libs.is_empty()
        || !extra_link_paths.is_empty() || !extra_frameworks.is_empty()
        || !with_crates.is_empty() || counters || gc_stats
        || instrument != crate::codegen::Instrumentation::Off) {
        return Err(PipelineFailure::message(FailureKind::Configuration, PHPEXT_CORE_RUNTIME_ONLY));
    }
    codegen::set_null_repr(null_repr);
    // Record the PHP language profile and SAPI mode BEFORE any prelude or lowering runs: it is
    // the single source of truth for the reported version surface (`PHP_VERSION` and friends,
    // `PHP_SAPI`, `phpversion()`), which is baked far below this function's parameter list — in
    // `codegen_support::prescan::collect_constants` and in the `phpversion()` const-fold.
    codegen::set_compile_profile(php_version, web);
    codegen::set_compile_target(target);
    codegen::set_ini_overrides(ini_overrides.clone());
    crate::linker::set_bridge_locator(bridge_locator);
    crate::runtime_cache::set_object_dir_override(runtime_cache_dir);
    crate::superglobals::set_compiling_for_web(web);
    crate::strict_php::set_enabled(strict_php);
    let parent = Path::new(filename).parent().unwrap_or(Path::new("."));
    let source_mode = SourceMode::from_path(Path::new(filename));
    let output_paths = output_paths(
        entry.output().unwrap_or(filename),
        target,
        emit,
        output.as_deref().map(Path::new),
    );
    // BEFORE ANY WORK RUNS. Every generated path is derived from the source filename, so a
    // tree someone else controls chooses them; refusing a symlink destination up front is
    // the only way to cover the ones an external assembler or linker writes, which this
    // process never opens itself (issue #888).
    let artifact_plan = artifact_io::ArtifactPlan::for_run(
        check_only,
        emit_ir,
        emit_asm,
        emit_source_map,
        with_crates.contains("probe"),
    );
    if let Err(error) = artifact_io::reject_unsafe_destinations(&output_paths, &artifact_plan) {
        return Err(PipelineFailure::message(FailureKind::Io, format!("error: {error}")));
    }
    // A library build of in-memory text is virtual too, but its outputs and its logical source
    // path belong to the caller exactly like a file build's, so they are checked the same way.
    if !(entry.is_repl_host() || entry.is_test_suite()) {
        if let Err(error) = artifact_io::reject_colliding_destinations(
            &output_paths,
            &artifact_plan,
            Path::new(filename),
        ) {
            return Err(PipelineFailure::message(FailureKind::Io, format!("error: {error}")));
        }
    }
    if let Err(error) =
        artifact_io::create_linked_destination_parents(&output_paths, &artifact_plan)
    {
        return Err(PipelineFailure::message(FailureKind::Io, format!("error: {error}")));
    }
    let mut timings = CompileTimings::new(emit_timings);

    // The entry file uses source ID 0. Register it before any frontend or autoload diagnostic,
    // including warnings from rejected autoload closures. The resolver only resets IDs from 1
    // upwards and leaves the path registry intact.
    Span::register_source_path(0, filename.to_string());
    let parsed = frontend::read_and_parse(
        filename, source_mode, &defines, &mut timings,
        entry.generated_source(),
        entry.is_compiler_generated(),
    )?;

    // `opcache.preload` becomes an implicit `require_once` at the very top of the entry program,
    // which is what reference PHP's startup preload pass IS for a compiler: the resolver inlines
    // the target below, so its declarations are baked into the binary and its top-level code runs
    // first. Injected BEFORE the autoload registry so a preload file that registers an autoloader
    // or declares an autoloadable class is seen by both, and before `resolve` so its transitive
    // requires join the OPcache script manifest. An unresolvable path is refused in here, at the
    // compile-time position closest to reference's startup fatal.
    let parsed = opcache_prelude::inject_preload_require(
        parsed,
        php_version,
        web,
        &ini_overrides,
        filename,
    )?;

    crate::progress::phase("autoload-build");
    let phase_started = Instant::now();
    let (autoload_registry, parsed) = if entry.is_repl_host() {
        (autoload::Registry::empty(), parsed)
    } else if entry.is_test_suite() {
        // The compiler stands in for PHPUnit: an installed `phpunit/phpunit` (and what only
        // it requires) must not be autoloaded into the suite. See `autoload::dev_packages`.
        autoload::Registry::build_excluding(parent, parsed, &autoload::phpunit_closure(parent))
    } else {
        autoload::Registry::build(parent, parsed)
    };
    codegen::set_autoload_rule_count(autoload_registry.rule_count());
    for warning in autoload_registry.warnings() {
        errors::report_warning(warning);
    }
    timings.record_since("autoload-build", phase_started);

    crate::progress::phase("resolve");
    let phase_started = Instant::now();
    // `resolve_collecting_includes` also hands back the canonical path of every file the
    // resolver statically inlined — group 2 of the OPcache script manifest.
    let (ast, opcache_included_files) =
        match resolver::resolve_collecting_includes_with_defines(parsed, parent, &defines) {
        Ok(resolved) => resolved,
        Err(e) => {
            return Err(PipelineFailure::compile(e));
        }
    };
    let ast =match autoload::collect_aliases(ast) {
        Ok(ast) => ast,
        Err(error) => {
            return Err(PipelineFailure::compile(error));
        }
    };
    timings.record_since("resolve", phase_started);
    // Compile-time deprecations raised while each physical file was prepared, reported where
    // php-src reports them: before the program runs, ahead of the checker's own diagnostics.
    for warning in errors::take_deferred_warnings() {
        errors::report_warning(&warning);
    }

    // Report how the PHP profile is observable in THIS program, while `ast` is still the
    // user's own code: after include resolution, but before any compiler prelude is injected.
    // The `--web` prelude both calls `__elephc_php_version_id()` and defines the whole session
    // surface, so scanning any later would report every `--web` build as profile-dependent on
    // the strength of elephc's own generated code. Silent unless the profile actually changes
    // what this program computes.
    crate::php_profile::report(&ast, web, php_version, php_version_provenance);

    // Reject a profile the program's own syntax could never have run under. elephc's parser
    // accepts the whole language whatever `--php-version` says, so without this a file using
    // 8.4 property hooks compiles under `--php-version 8.2` and bakes `PHP_VERSION = "8.2.0"`
    // into a binary its source contradicts.
    if let Some(error) = crate::php_profile::floor_violation(&ast, php_version) {
        return Err(PipelineFailure::compile(error));
    }

    // The preludes below are decided on the entry program, but the autoload pass that loads the
    // Composer class files runs after name resolution, much later. Probe that closure now, so a
    // vendor file that uses PDO, curl, Random, BcMath, GMP, or DateTimeZone::listIdentifiers
    // gets its prelude as if the entry file used it.
    crate::progress::phase("autoload-prelude-probe");
    let phase_started = Instant::now();
    let autoloaded_preludes = if entry.is_repl_host() {
        autoload::prelude_probe::AutoloadedPreludes::default()
    } else {
        autoload::prelude_probe::autoloaded_preludes(
            &ast,
            parent,
            &autoload_registry,
            &defines,
        )
    };
    timings.record_since("autoload-prelude-probe", phase_started);
    let autoloaded = |group: &str| autoloaded_preludes.groups.contains(group);

    // Decide XML usage while the AST still contains only user and resolved-include code.
    // Opaque eval pulls in the large core prelude below; running XML's namespace-aware DOM
    // receiver analysis after that injection needlessly rescans thousands of declarations for
    // every eval program, even though compiler preludes cannot introduce user XML usage.
    let xml_used = with_crates.contains("xml")
        || autoloaded("xml")
        || crate::xml_prelude::program_uses_surface(&ast);
    let tidy_default_config = ini_override(&ini_overrides, "tidy.default_config");
    let tidy_open_basedir = ini_override(&ini_overrides, "open_basedir");
    let tidy_clean_output = ini_bool(ini_override(&ini_overrides, "tidy.clean_output"));

    let (uses_pgsql, reflects_pgsql) = crate::pgsql_prelude::usage_flags(&ast);
    let needs_pgsql = with_crates.contains("pgsql") || autoloaded("pgsql") || uses_pgsql;
    let mut prelude_inventory = optimize::reachability::PreludeInventory::new();
    let sysv_used = with_crates.contains("sysv") || autoloaded("sysv")
        || crate::sysv_prelude::program_uses_surface(&ast);
    if with_crates.contains("sysv") && target.is_ios() {
        return Err(PipelineFailure::compile(errors::CompileError::new(Span::new(0, 0),
            "System V IPC (sysvmsg, sysvsem, sysvshm and ftok) is host-only and unavailable on iOS")
            .with_file(filename.to_string())));
    }
    // Inject the filter surface FIRST, while the AST is still the user program. Later prelude
    // declarations contain their own introspection (`PDO` calls `is_callable()`/`get_class()`),
    // and scanning those would mistake an injected extension for user filter reachability and
    // retain this bridge (plus every method it dynamically dispatches) in unrelated binaries.
    // The filter initializer is a top-level statement, so prepending it before the other
    // declaration-only preludes does not change startup order for the user program.
    crate::progress::phase("filter-prelude");
    let phase_started = Instant::now();
    let filter_force = with_crates.contains("filter");
    // WASM serves no filter bridge (its surface is native `extern` code): only a program
    // that names the surface gets the prelude, so the backend refuses it there instead of
    // refusing every introspecting program — `get_declared_classes()` widens the usage
    // scan, and the injected bridge (plus the Uri classes it dispatches to) would then be
    // pulled into a module the backend must refuse.
    let ast = if target.is_wasm()
        && !filter_force
        && !crate::filter_prelude::program_uses_explicit_surface(&ast)
    {
        ast
    } else {
        crate::filter_prelude::inject_if_used_with_ini_for_sapi_forced(
            ast,
            &ini_overrides,
            web,
            filter_force,
            &mut prelude_inventory,
        )
    };
    timings.record_since("filter-prelude", phase_started);
    // `curl` belongs here for the same reason `pdo` does, and NOT listing it is a silent
    // no-op rather than a smaller binary: `--with-curl` force-injects the whole surface for
    // a program that reaches curl only dynamically, and declaration-reachability would then
    // delete every one of those declarations again (measured: 40 functions in, 1 out,
    // `curl_init` and `CurlHandle` both gone). See
    // `curl_prelude::reachability_tests::forcing_the_curl_group_keeps_the_whole_surface`.
    let mut forced_groups: HashSet<String> = [
        (with_crates.contains("pdo"), "pdo"),
        (with_crates.contains("pgsql") || reflects_pgsql, "pgsql"),
        (with_crates.contains("mysqli"), "mysqli"),
        (with_crates.contains("tz"), "tz"),
        (with_crates.contains("image"), "image"),
        (with_crates.contains("curl"), "curl"),
        (with_crates.contains("xml"), "xml"),
        (with_crates.contains("tidy"), "tidy"),
        (with_crates.contains("zip"), "zip"),
        (with_crates.contains("bcmath"), "bcmath"),
        (with_crates.contains("gmp"), "gmp"),
        (with_crates.contains("sodium"), "sodium"),
        (with_crates.contains("password"), "password"),
        (with_crates.contains("random"), "random"),
        (with_crates.contains("uri"), "uri"),
        (with_crates.contains("filter"), "filter"),
        (with_crates.contains("ftp"), "ftp"),
        (with_crates.contains("readline"), "readline"),
        (with_crates.contains("ffi"), "ffi"),
        (with_crates.contains("intl"), "intl"),
    ]
    .into_iter()
    .filter_map(|(forced, group)| forced.then_some(group.to_string()))
    .collect();
    if crate::intl::program_uses_intl(&ast) {
        forced_groups.insert("intl".to_string());
    }

    // Snapshot the USER-declared function/class names for `opcache.preload`'s
    // `preload_statistics`, taken HERE — after include resolution but BEFORE any compiler prelude
    // is injected — so the reported lists can never contain `var_export`, the PDO surface, or the
    // OPcache functions the opcache prelude itself adds. Reference PHP reports the DELTA preloading
    // added to the symbol tables, which likewise never contains a built-in. The walk visits only
    // statement lists that can host a hoisted declaration, so it is cheap on every build; it is
    // consumed only when `opcache.preload` is set (see `opcache_prelude::preload_statistics`).
    let opcache_preload_symbols = opcache_prelude::collect_preload_symbols(&ast);

    // Inject the PDO standard-library prelude (extern bridge + PDO classes,
    // written in elephc-PHP) only when the program references PDO, so non-PDO
    // binaries never declare the elephc_pdo externs or link the bridge.
    // Runs after include resolution so PDO usage inside includes is detected.
    // `pdo_used` is decided BEFORE injection and recorded as a PHP surface:
    // extension reporting is surface-based because the `elephc_pdo` archive
    // backs more than one PHP surface (PDO and mysqli).
    crate::progress::phase("pdo-prelude");
    let phase_started = Instant::now();
    let pdo_force = with_crates.contains("pdo");
    // Detect once, then pass the result as `force` to injection: `inject_if_used`
    // injects when `force || detect(...)`, so `force = pdo_used` reproduces the
    // exact decision without a second AST walk (the injected PDO prelude would
    // otherwise be re-scanned by the mysqli detection below too).
    let pdo_used = pdo_force || autoloaded("pdo") || pdo_prelude::program_uses_pdo(&ast);
    let ast = if php_version == crate::web_prelude::PhpVersion::default() {
        pdo_prelude::inject_if_used(ast, pdo_used, &mut prelude_inventory)
    } else {
        pdo_prelude::inject_if_used_for_version(
            ast,
            pdo_used,
            php_version,
            &mut prelude_inventory,
        )
    };
    let mut linked_php_surfaces: Vec<String> = Vec::new();
    if pdo_used {
        linked_php_surfaces.push("PDO".to_string());
    }
    timings.record_since("pdo-prelude", phase_started);

    // Inject the mysqli prelude (a second PHP surface over the same elephc_pdo
    // bridge) only when the program references a mysqli symbol or
    // `--with-mysqli` forces it. Runs AFTER the PDO injection so the shared
    // extern block — prepended idempotently by whichever surface injects — is
    // declared exactly once, and never injects the PDO classes.
    crate::progress::phase("mysqli-prelude");
    let phase_started = Instant::now();
    let mysqli_force = with_crates.contains("mysqli");
    let mysqli_used =
        mysqli_force || autoloaded("mysqli") || mysqli_prelude::program_uses_mysqli(&ast);
    let ast =
        mysqli_prelude::inject_if_used(ast, mysqli_used, php_version, &mut prelude_inventory);
    if mysqli_used {
        linked_php_surfaces.push("mysqli".to_string());
    }
    timings.record_since("mysqli-prelude", phase_started);

    // Inject the timezone-introspection prelude (extern block + array marshalling,
    // written in elephc-PHP) only when the program references getLocation /
    // getTransitions / listAbbreviations or their procedural aliases, so other
    // binaries never declare the elephc_tz externs or link the bridge. Runs after
    // include resolution so usage inside includes is detected.
    crate::progress::phase("tz-prelude");
    let phase_started = Instant::now();
    let ast = tz_prelude::inject_if_used(
        ast,
        with_crates.contains("tz") || autoloaded("tz"),
        &mut prelude_inventory,
    );
    timings.record_since("tz-prelude", phase_started);

    // Inject the listIdentifiers-filtering prelude (a pure elephc-PHP function over
    // a baked group/country table) only when the program references
    // DateTimeZone::listIdentifiers or timezone_identifiers_list, so other binaries
    // never carry the table. Runs after include resolution so usage inside includes
    // is detected, and before name resolution, which desugars both call forms to it.
    crate::progress::phase("list-id-prelude");
    let phase_started = Instant::now();
    let ast = list_id_prelude::inject_if_used(
        ast,
        autoloaded("list_id"),
        &mut prelude_inventory,
    );
    timings.record_since("list-id-prelude", phase_started);

    // Inject the var_export prelude (a pure elephc-PHP function) only when the program
    // references var_export and does not declare its own, so other binaries carry
    // nothing. Runs after include resolution so usage inside includes is detected, and
    // before name resolution so the call resolves to the injected function.
    crate::progress::phase("var-export-prelude");
    let phase_started = Instant::now();
    let ast = var_export_prelude::inject_if_used_or_referenced_elsewhere(
        ast,
        autoloaded("var_export"),
        &mut prelude_inventory,
    );
    timings.record_since("var-export-prelude", phase_started);

    // Inject the OPcache preludes (pure elephc-PHP functions): `opcache_get_configuration()`
    // returns a compile-time array literal built from the version-keyed OPcache
    // directive matrix, and `opcache_reset()` returns the compile-time cache-enabled
    // boolean. Each is injected only when the program references it, so other binaries
    // carry nothing. Runs after include resolution so usage inside includes is detected,
    // and before name resolution so the call resolves to the injected function. The
    // reported directive set/version follows the compile target `php_version`; the
    // `opcache_reset()` result follows the SAPI (`web`): CLI disabled, web enabled.
    // Build the PLACEHOLDER OPcache script manifest: the canonicalized main entry file, every
    // statically-resolved include/require target, and Composer `autoload.files`. The PSR-4 /
    // SPL-rule class files are still unknown here — `autoload::run` produces them below, after
    // name resolution — so this manifest is completed and re-baked by
    // `opcache_prelude::bake_manifest` further down. The declarations themselves MUST be
    // injected here, before `name_resolver`, or a namespaced `opcache_get_status()` caller
    // would not resolve to them (see `opcache_prelude::bake_manifest` for the full argument).
    // The manifest feeds `opcache_get_status().scripts`, `opcache_is_script_cached`, and
    // `opcache_compile_file`.
    crate::progress::phase("opcache-prelude");
    let phase_started = Instant::now();
    let opcache_manifest = opcache_prelude::collect_manifest(
        filename,
        &opcache_included_files,
        autoload_registry.always_included_files(),
    );
    // The canonicalized entry script, resolved separately from the manifest: it is the operand
    // `opcache.restrict_api` compares its prefix against (reference PHP uses
    // `SG(request_info).path_translated`, the ENTRY script — not the executing file), and the
    // manifest deliberately drops entries it cannot stat, so its first element is not a
    // dependable stand-in. See `opcache_prelude::restrict_api_denies`.
    // The embedded REPL entry is virtual, so only its project directory exists on disk.
    let opcache_entry_path = if entry.is_virtual() {
        crate::repl::canonical_entry_path(filename)
    } else {
        opcache_prelude::canonical_entry_path(filename)
    };
    // The SAME verdict for the eval bridge: an OPcache call hidden in a runtime-provided
    // `eval()` source gets no native body, so the interpreter must refuse it itself.
    codegen::set_opcache_api_restricted(opcache_prelude::restrict_api_denies(
        opcache_entry_path.as_deref(),
        php_version.version_id(),
        &ini_overrides,
    ));
    // `opcache.preload` is a COMPILE-TIME decision, resolved here for the same reason
    // `restrict_api` is: reference PHP preloads during STARTUP, before the script runs, and
    // elephc's INI is fixed when the binary is built. The three outcomes mirror reference exactly
    // (see `opcache_prelude::PreloadVerdict` for the verified matrix):
    // - unresolvable path with the cache enabled → HARD COMPILE ERROR, the AOT equivalent of
    //   reference's startup fatal. It fires whether or not the program calls an OPcache function,
    //   because reference's fatal does not depend on that either.
    // - resolvable → the file is preloaded. `inject_preload_require` makes it part of this binary,
    //   so it is always a member of the script manifest and there is no out-of-manifest diagnostic.
    //   Only the manifest-independent compile ERROR is decided here, matching reference PHP, which
    //   fatals at startup regardless of what the script does; the verdict is taken again against
    //   the COMPLETE manifest after `autoload::run`, for `preload_statistics`.
    // - empty directive, or a disabled cache → nothing at all happens (reference does not preload
    //   when the accelerator is off, and does not even validate the path).
    let opcache_preload =
        opcache_prelude::preload_verdict(php_version, web, &ini_overrides, &opcache_manifest);
    if let Some(message) = opcache_preload.compile_error() {
        return Err(PipelineFailure::compile(errors::CompileError::new(Span::new(0, 0), &message).with_file(filename.to_string())));
    }
    let opcache_preload_statistics = opcache_prelude::preload_statistics(
        &opcache_preload,
        &opcache_manifest,
        &opcache_preload_symbols,
    );
    // The tokenizer memory guard reads `memory_limit` through Core INI. When the user configured
    // a limit but the program itself never mentions `ini_get`, force that surface so the guard
    // sees the configured value instead of the compiled heap size.
    let force_ini_get = ini_overrides
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("memory_limit"))
        && crate::tokenizer_prelude::program_uses_surface(&ast);
    let (ast, opcache_bake_sites) = opcache_prelude::inject_if_used(
        ast,
        php_version,
        web,
        opcache_entry_path.as_deref(),
        &opcache_manifest,
        &ini_overrides,
        opcache_preload_statistics.as_ref(),
        strict_opcache,
        force_ini_get,
        &autoloaded_preludes.functions,
        &mut prelude_inventory,
    );
    timings.record_since("opcache-prelude", phase_started);

    // Inject the image standard-library prelude (elephc_image externs + GD/Exif/
    // Imagick/Gmagick/Cairo surface, written in elephc-PHP) only when the program
    // references an image symbol, so non-image binaries never declare the
    // elephc_image externs or link the bridge. Runs after include resolution so
    // image usage inside includes is detected.
    crate::progress::phase("image-prelude");
    let phase_started = Instant::now();
    let ast = crate::image_prelude::inject_if_used(
        ast,
        with_crates.contains("image") || autoloaded("image"),
        &mut prelude_inventory,
    );
    timings.record_since("image-prelude", phase_started);

    // Inject the incremental-hashing prelude (the `HashContext` class and the
    // `hash_init`/`hash_update`/`hash_final`/`hash_copy` wrappers over the internal
    // `__elephc_hash_ctx_*` builtins) only when the program references that surface,
    // so non-hashing binaries never declare `HashContext` and never link
    // `-lelephc_crypto`. Runs after include resolution so hashing inside includes is
    // detected, and before name resolution so a namespaced caller resolves to it.
    crate::progress::phase("hash-prelude");
    let phase_started = Instant::now();
    let ast = crate::hash_prelude::inject_if_used(ast, autoloaded("hash"), &mut prelude_inventory);
    // WASM serves no tokenizer extension: only a program that names their surface gets the
    // prelude, so the backend refuses it there instead of refusing every closure call.
    let ast = if target.is_wasm() && !crate::tokenizer_prelude::program_names_surface(&ast) {
        ast
    } else {
        crate::tokenizer_prelude::inject_if_used_with_web(
            ast,
            with_crates.contains("tokenizer") || autoloaded("tokenizer"),
            heap_size,
            web,
            &mut prelude_inventory,
        )
    };
    let uri_supported = php_version >= crate::php_version::PhpVersion::Php85;
    let uri_used = uri_supported
        && (with_crates.contains("uri")
            || autoloaded("uri")
            || crate::uri_prelude::program_uses_uri(&ast));
    let ast = crate::uri_prelude::inject_if_used_for_version(
        ast,
        uri_used,
        php_version,
        &mut prelude_inventory,
    );
    if uri_used {
        linked_php_surfaces.push("uri".to_string());
    }
    // Declare the URI surface before the core prelude so every later injected prelude sees a
    // complete class set; the URI prelude itself depends only on checker-injected core classes.
    let ast = crate::core_prelude::inject_if_used_for_target(
        ast,
        autoloaded("weak_map"),
        autoloaded("weak_reference"),
        &mut prelude_inventory,
        target.is_wasm(),
    );
    let ast = crate::parse_str_prelude::inject_if_used(ast, &ini_overrides, &mut prelude_inventory);
    let ast = if target.is_wasm() && !crate::bcmath_prelude::program_names_surface(&ast) {
        ast
    } else {
        crate::bcmath_prelude::inject_if_used(
            ast,
            with_crates.contains("bcmath") || autoloaded("bcmath"),
            &mut prelude_inventory,
        )
    };
    let ast = crate::gmp_prelude::inject_if_used(
        ast,
        with_crates.contains("gmp") || autoloaded("gmp"),
        &mut prelude_inventory,
    );
    let ast = crate::sodium_prelude::inject_if_used(
        ast,
        with_crates.contains("sodium") || autoloaded("sodium"),
        &mut prelude_inventory,
    );
    let ast = crate::password_prelude::inject_if_used(
        ast,
        with_crates.contains("password") || autoloaded("password"),
        &mut prelude_inventory,
    );
    let ast = crate::proc_prelude::inject_if_used(
        ast,
        with_crates.contains("proc") || autoloaded("proc"),
        &mut prelude_inventory,
    );
    let ast = crate::random_prelude::inject_if_used(
        ast,
        with_crates.contains("random") || autoloaded("random"),
        &mut prelude_inventory,
    );
    timings.record_since("hash-prelude", phase_started);

    // Inject the testing runtime (`Elephc\Testing\TestCase`, `Runner`, the PHPUnit alias)
    // only when the program references it, so ordinary binaries never carry the runner.
    // Declaration-only and order-independent like the hash prelude; `elephc test` forces it.
    crate::progress::phase("testing-prelude");
    let phase_started = Instant::now();
    let ast = crate::testing_prelude::inject_if_used(ast, entry.is_test_suite(), &mut prelude_inventory);
    timings.record_since("testing-prelude", phase_started);

    // Inject the `ext/curl` prelude (the `CurlHandle` class and the `curl_*` wrappers over
    // the internal `__elephc_curl_*` builtins) only when the program references that
    // surface, so non-curl binaries never declare `CurlHandle`, never link
    // `-lelephc_curl`, and never require the managed native `curl` package. Runs after
    // the hash prelude (both are order-independent declaration-only preludes) and before
    // name resolution so a namespaced caller resolves to it. `--with-curl` forces the
    // injection for a program that only reaches curl dynamically. The version selects the
    // curl SURFACE too: `curl_multi_get_handles()` is 8.5-only.
    crate::progress::phase("curl-prelude");
    let phase_started = Instant::now();
    let ast = if php_version == crate::php_version::PhpVersion::default() {
        crate::curl_prelude::inject_if_used(
            ast,
            with_crates.contains("curl") || autoloaded("curl"),
            &mut prelude_inventory,
        )
    } else {
        crate::curl_prelude::inject_if_used_for_version(
            ast,
            with_crates.contains("curl") || autoloaded("curl"),
            php_version,
            &mut prelude_inventory,
        )
    };
    timings.record_since("curl-prelude", phase_started);

    // Inject the `ext/xml` / `ext/xmlwriter` prelude (the `XMLParser` and `XMLWriter`
    // classes and the `xml_*` / `xmlwriter_*` wrappers over the `elephc_xml` extern block)
    // only when the program references that surface, so XML-free binaries never declare
    // the classes and never link `-lelephc_xml`. Order-independent like the hash and curl
    // preludes; `--with-xml` forces the injection for opaque dynamic use.
    crate::progress::phase("xml-prelude");
    let phase_started = Instant::now();
    let ast = if xml_used {
        crate::xml_prelude::inject_if_used(ast, true, &mut prelude_inventory)
    } else {
        ast
    };
    timings.record_since("xml-prelude", phase_started);

    // Inject the `ext/tidy` prelude (the `tidy`/`tidyNode` classes and `tidy_*`
    // wrappers over the `elephc_tidy` extern block) only when the program references
    // that surface, so tidy-free binaries never declare the classes and never link
    // `-lelephc_tidy`. `--with-tidy` forces the injection for opaque dynamic use.
    crate::progress::phase("tidy-prelude");
    let phase_started = Instant::now();
    let ast = crate::tidy_prelude::inject_if_used(
        ast,
        with_crates.contains("tidy") || autoloaded("tidy") || tidy_clean_output,
        tidy_default_config,
        tidy_open_basedir,
        tidy_clean_output,
        &mut prelude_inventory,
    );
    timings.record_since("tidy-prelude", phase_started);

    // Inject the `ext/zip` prelude (the `ZipArchive` class and the deprecated `zip_*`
    // wrappers over the `elephc_zip` extern block) only when the program references that
    // surface, so zip-free binaries never declare the class and never link the bridge.
    crate::progress::phase("zip-prelude");
    let zip_phase_started = Instant::now();
    let ast = crate::zip_prelude::inject_if_used(
        ast,
        with_crates.contains("zip") || autoloaded("zip"),
        web,
        &mut prelude_inventory,
    );
    timings.record_since("zip-prelude", zip_phase_started);
    let phase_started = Instant::now();
    let ast = if needs_pgsql { crate::pgsql_prelude::inject(ast, php_version, &ini_overrides, &mut prelude_inventory) } else { ast };
    let ast = if sysv_used && !target.is_ios() {
        // A literal extension_loaded probe can retain the PHP surface while reachability
        // removes every extern call. Report the same modules as a linked bridge.
        linked_php_surfaces.extend(linker::php_extensions_for_lib("elephc_sysv").iter().map(|name| name.to_string()));
        let init_mem = ini_override(&ini_overrides, "sysvshm.init_mem");
        crate::sysv_prelude::inject(
            ast, ini_override(&ini_overrides, "open_basedir"),
            if init_mem.is_empty() { 10000 } else { init_mem.parse().unwrap_or(0) },
            &mut prelude_inventory,
        )
    } else { ast };
    let fileinfo_force = with_crates.contains("fileinfo") || autoloaded("fileinfo");
    let ast = if php_version == crate::php_version::PhpVersion::default() {
        crate::fileinfo_prelude::inject_if_used(ast, fileinfo_force, &mut prelude_inventory)
    } else {
        crate::fileinfo_prelude::inject_if_used_for_version(
            ast, fileinfo_force, php_version, &mut prelude_inventory,
        )
    };
    timings.record_since("fileinfo-prelude", phase_started);

    // Inject the `ext/ftp` prelude (the `FTP\Connection` class and the `ftp_*` wrappers
    // over the `elephc_ftp` externs) only when the program references that surface, so
    // ftp-free binaries never declare the class and never link `-lelephc_ftp`.
    // `--with-ftp` forces the injection for opaque dynamic use.
    crate::progress::phase("ftp-prelude");
    let phase_started = Instant::now();
    let ast = crate::ftp_prelude::inject_if_used(
        ast,
        with_crates.contains("ftp") || autoloaded("ftp"),
        &mut prelude_inventory,
    );
    timings.record_since("ftp-prelude", phase_started);

    // Inject the `ext/readline` prelude (the `readline*` functions over the
    // `elephc_readline` externs) only when the program references that surface, so
    // binaries without it never link `-lelephc_readline`. `--with-readline` forces the
    // injection for opaque dynamic use.
    crate::progress::phase("readline-prelude");
    let phase_started = Instant::now();
    // WASM serves the supported `readline*` names itself (`RuntimeFnId::Readline` and
    // the three history helpers -> the module-internal `__rt_readline*` runtime): the
    // prelude's PHP wrappers over the `elephc_readline` externs can never link in a
    // module with no native code, so on wasm32-wasi the extern prelude is replaced by
    // a stub that types the calls — EIR lowering intercepts the intercepted names and
    // emits the runtime calls, while the stub bodies of `readline_read_history`,
    // `readline_write_history`, `readline_info` and `readline_completion_function`
    // execute. The callback API stays undefined there and is refused by name at the
    // call site.
    let ast = if target.is_wasm() {
        crate::readline_prelude::inject_wasm_stub_if_used(ast, &mut prelude_inventory)
    } else {
        crate::readline_prelude::inject_if_used(
            ast,
            with_crates.contains("readline") || autoloaded("readline"),
            &mut prelude_inventory,
        )
    };
    timings.record_since("readline-prelude", phase_started);
    crate::progress::phase("pack-prelude");
    let phase_started = Instant::now();
    let pack_used = crate::pack_prelude::program_uses_pack(&ast);
    let ast = crate::pack_prelude::inject_if_used(ast, pack_used);
    timings.record_since("pack-prelude", phase_started);
    crate::progress::phase("locale-prelude");
    let phase_started = Instant::now();
    let locale_used = crate::locale_prelude::program_uses_locale(&ast);
    let ast = crate::locale_prelude::inject_if_used(ast, locale_used, target.platform);
    timings.record_since("locale-prelude", phase_started);

    // Intl declarations call `pack`, so they must be injected before the pack prelude's
    // usage scan. The managed ICU archive is linked only when a registry Intl builtin or a
    // synthetic bridge declaration is actually reachable.
    crate::progress::phase("intl-prelude");
    let phase_started = Instant::now();
    let intl_force = with_crates.contains("intl");
    let ast = crate::intl::inject_if_used(ast, intl_force, &mut prelude_inventory);
    timings.record_since("intl-prelude", phase_started);
    // Inject PHP's `ext/ffi` surface (FFI, FFI\CData, FFI\CType and the exception
    // classes) only when the program references it. Declaring the prelude's
    // `extern "elephc_ffi"` block is what links the bridge, so FFI-free binaries
    // never carry the C parser or libffi.
    // ext/ffi's bridge reaches libffi through the platform dynamic loader and is not part of
    // the iOS bridge set. Fail with an explicit diagnostic instead of an unresolved symbol at
    // final link (the AGENTS target policy requires a diagnostic for an unsupported target).
    // Use the same detection result as injection: source-only FFI must be rejected too.
    let ffi_used = with_crates.contains("ffi")
        || autoloaded("ffi")
        || crate::ffi_prelude::detect::program_uses_ffi(&ast);
    if target.is_ios() && ffi_used {
        return Err(PipelineFailure::compile(errors::CompileError::new(
            Span::new(0, 0),
            "PHP FFI is not supported on iOS targets",
        )));
    }
    crate::progress::phase("ffi-prelude");
    let phase_started = Instant::now();
    let ast = crate::ffi_prelude::inject_if_used(ast, ffi_used, &mut prelude_inventory);
    // Introspection-driven injection (eval, get_declared_classes) also needs the bridge even
    // when the surface is only reachable through an eval fragment and the extern declarations
    // never reach the main checker's required-library set.
    let ffi_prelude_injected = prelude_inventory.groups.contains_key("ffi");
    timings.record_since("ffi-prelude", phase_started);
    // Inject the Termwind-facing DOM HTML subset only when the program names a
    // DOM class, so other binaries never carry the HTML walker. This is an
    // interim prelude (choice B vs draft PR #654's native libxml stack).
    crate::progress::phase("dom-html-prelude");
    let phase_started = Instant::now();
    let ast = crate::dom_html_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    timings.record_since("dom-html-prelude", phase_started);

    // The resolved `opcache.preload` path, so the web prelude can find that file's guard by
    // label and lift it out of the per-request handler. Recomputed rather than threaded down
    // from `inject_preload_require`: the verdict is a pure function of the directives and the
    // entry, and passing it through six intervening phases to save one call would be worse.
    let preload_startup_path = if web {
        match opcache_prelude::preload_verdict(php_version, web, &ini_overrides, &[]) {
            opcache_prelude::PreloadVerdict::Preloading { resolved, .. }
                if opcache_prelude::canonical_entry_path(filename)
                    .is_none_or(|entry| entry != resolved) =>
            {
                Some(std::path::PathBuf::from(resolved))
            }
            _ => None,
        }
    } else {
        None
    };

    crate::progress::phase("web-prelude");
    let phase_started = Instant::now();
    let autoloads_web_environment = autoloaded("web_environment");
    let autoloads_web_request = autoloaded("web_request");
    let ast = if web_application && (autoloads_web_environment || autoloads_web_request) {
        web_prelude::application::inject_with_autoload_usage(
            ast, php_version, &ini_overrides, &mut prelude_inventory,
            preload_startup_path.as_deref(),
            autoloads_web_environment, autoloads_web_request,
        )
    } else if web_application {
        web_prelude::application::inject(
            ast, php_version, &ini_overrides, &mut prelude_inventory,
            preload_startup_path.as_deref(),
        )
    } else if autoloads_web_environment || autoloads_web_request {
        web_prelude::inject_if_web_with_autoload_usage(
            ast, web, php_version, &ini_overrides, &mut prelude_inventory,
            preload_startup_path.as_deref(),
            autoloads_web_environment, autoloads_web_request,
        )
    } else {
        web_prelude::inject_if_web(
            ast, web, php_version, &ini_overrides, &mut prelude_inventory,
            preload_startup_path.as_deref(),
        )
    };
    timings.record_since("web-prelude", phase_started);

    // Inject the PHP version-surface functions (`zend_version`, `php_sapi_name`,
    // `ini_restore`) the program actually references. Runs AFTER the web prelude so a
    // `--web` build's own declarations are already present and the redeclaration guard sees
    // them, and before name resolution so a namespaced caller resolves to the injection.
    crate::progress::phase("version-prelude");
    let phase_started = Instant::now();
    let ast = crate::version_prelude::inject_if_used(
        ast,
        php_version,
        &autoloaded_preludes.functions,
        &mut prelude_inventory,
    );
    let ast = if needs_pgsql { crate::pgsql_prelude::ini::route(ast, &mut prelude_inventory) } else { ast };
    timings.record_since("version-prelude", phase_started);

    // Inject `preg_grep()`, a PHP function over `preg_match()`, when the program or a file of
    // its autoload closure references it.
    crate::progress::phase("pcre-prelude");
    let phase_started = Instant::now();
    let ast = crate::pcre_prelude::inject_if_used(ast, autoloaded("pcre"), &mut prelude_inventory);
    timings.record_since("pcre-prelude", phase_started);

    // Declare the real PHP extensions the project hosts (`[extension]` in
    // elephc.toml): each registered function becomes a PHP function calling it
    // through the Zend engine archive. Injected whenever the project declares
    // any — reachability prunes the wrappers a program never calls, and an
    // archive nothing references contributes nothing to the link.
    crate::progress::phase("extension-prelude");
    let phase_started = Instant::now();
    let hosted_php_ext = match crate::php_ext::install::resolve_hosted(Path::new(filename), target, web_application) {
        Ok(hosted) => hosted,
        Err(error) => {
            return Err(PipelineFailure::message(FailureKind::Configuration, error.to_string()));
        }
    };
    let ast = match &hosted_php_ext {
        Some(hosted) => {
            let mut combined = crate::php_ext::prelude::declarations(hosted);
            prelude_inventory.record_program(crate::php_ext::prelude::PRELUDE_GROUP, &combined);
            combined.extend(ast);
            for extension in &hosted.extensions {
                linked_php_surfaces.push(extension.surface.module.clone());
            }
            // The wrappers name their live instance by `WeakReference`.
            crate::core_prelude::ensure_weak_reference(combined, &mut prelude_inventory)
        }
        None => ast,
    };
    timings.record_since("extension-prelude", phase_started);

    crate::progress::phase("name-resolve");
    let phase_started = Instant::now();
    let ast = match name_resolver::resolve(ast) {
        Ok(resolved) => resolved,
        Err(e) => {
            return Err(PipelineFailure::compile(e));
        }
    };
    timings.record_since("name-resolve", phase_started);

    crate::progress::phase("autoload-run");
    let phase_started = Instant::now();
    // `run_collecting_included` also hands back the canonical path of every file the autoload
    // pass loaded — Composer `autoload.files`, PSR-4 / SPL-rule class files, and their own
    // include targets: group 3 of the OPcache script manifest, and the last one to become
    // knowable.
    let (ast, opcache_autoloaded_files) =
        match autoload::run_collecting_included_with_defines(
            ast,
            parent,
            &autoload_registry,
            &defines,
        ) {
            Ok(resolved) => resolved,
            Err(e) => {
                return Err(PipelineFailure::compile(e));
            }
        };
    timings.record_since("autoload-run", phase_started);

    // `elephc test`: discover the test classes now that every class they extend, including
    // the ones autoloading just brought in, is in the AST with resolved names, and append
    // the synthesized driver. An empty run is a compile error here, not a binary that
    // reports it.
    let ast = if let EntryKind::TestSuite { options, .. } = entry {
        crate::progress::phase("test-discovery");
        let phase_started = Instant::now();
        let ast = match crate::testing_prelude::discover::append_driver(ast, options) {
            Ok(ast) => ast,
            Err(e) => {
                return Err(PipelineFailure::compile(e));
            }
        };
        timings.record_since("test-discovery", phase_started);
        ast
    } else {
        ast
    };

    // Discover DOM use inside newly loaded classes, resolving only injected declarations.
    crate::progress::phase("dom-html-autoload-prelude");
    let phase_started = Instant::now();
    let ast = match crate::dom_html_prelude::inject_after_autoload(ast, &mut prelude_inventory) {
        Ok(injected) => injected,
        Err(e) => {
            return Err(PipelineFailure::compile(e));
        }
    };
    timings.record_since("dom-html-autoload-prelude", phase_started);

    // Inject the object-cast prelude (two pure elephc-PHP functions) only when the program
    // spells a `(object)` cast, so other binaries carry nothing.
    //
    // Runs AFTER `autoload::run`, unlike every prelude above, because the cast is detected
    // syntactically and an autoloaded class file is not part of the AST until here: a program
    // whose only `(object)` cast lives in a PSR-4 class saw no injection, and the call
    // `ir_lower` synthesizes for the cast then failed codegen with
    // `unsupported EIR backend feature: language construct __elephc_cast_object`. The
    // declarations are name-resolved on the way in, exactly as `autoload::run` resolves the
    // files it splices, because the position is past the pipeline's own name-resolution pass.
    // The testing runtime, when only an autoloaded file references it: the pass before name
    // resolution saw the entry and its includes, not the classes autoloading just spliced in.
    crate::progress::phase("testing-autoload-prelude");
    let phase_started = Instant::now();
    let ast = match crate::testing_prelude::inject_after_autoload(ast, &mut prelude_inventory) {
        Ok(injected) => injected,
        Err(e) => {
            return Err(PipelineFailure::compile(e));
        }
    };
    timings.record_since("testing-autoload-prelude", phase_started);

    crate::progress::phase("object-cast-prelude");
    let phase_started = Instant::now();
    let ast = match crate::object_cast_prelude::inject_if_used(ast, &mut prelude_inventory) {
        Ok(injected) => injected,
        Err(e) => {
            return Err(PipelineFailure::compile(e));
        }
    };
    timings.record_since("object-cast-prelude", phase_started);

    // A namespaced `--web` program gets its catch-all here, its namespaces flattened and
    // its autoloaded classes in: the injection could not wrap it across namespace blocks.
    let ast = if web && !web_application { web_prelude::wrap_resolved_catch_all(ast) } else { ast };

    // Transaction boundaries outside HTTP (Messenger's messages, the methods
    // `--apm-transaction` names), in a build that counts transactions. After
    // `autoload::run`, because the boundaries are mostly vendor classes.
    crate::progress::phase("apm-prelude");
    let phase_started = Instant::now();
    let ast = match crate::apm_prelude::inject(ast, &apm_transactions, with_crates.contains("probe")) {
        Ok(injected) => injected,
        Err(e) => {
            return Err(PipelineFailure::compile(e));
        }
    };
    timings.record_since("apm-prelude", phase_started);

    // Desugar PHP's argument-introspection constructs (`func_num_args`, `func_get_args`,
    // `func_get_arg`) into plain PHP: every function scope that uses one gains the hidden
    // `mixed ...$__elephc_func_args` parameter, so the surplus positional arguments PHP
    // allows are collected by the existing variadic machinery. Runs after `autoload::run`
    // so autoloaded declarations are covered too — which means call names are already
    // resolved here and are matched on their unqualified last segment — and before the AST
    // optimizer and the checker, which then only ever see ordinary PHP.
    crate::progress::phase("func-args");
    let phase_started = Instant::now();
    let ast = match func_args::desugar(ast) {
        Ok(desugared) => desugared,
        Err(e) => {
            return Err(PipelineFailure::compile(e));
        }
    };
    timings.record_since("func-args", phase_started);

    // Apply `zend.assertions` to the direct `assert()` calls, as php-src does while compiling:
    // `-1` leaves `true` in place of each call, any other startup value guards it so a
    // run-time `0` skips the call and its arguments. Call names are resolved by now.
    let ast = crate::assertions::apply(ast);

    // Complete the OPcache script manifest now that all three groups exist, and re-render the
    // manifest-dependent functions injected above against it. This is a pure substitution of
    // already-declared, already-name-resolved top-level functions, so it cannot disturb the
    // name resolution that has already happened (see `opcache_prelude::bake_manifest`). It runs
    // before `optimize::fold_constants` so the baked literals meet every later pass exactly as
    // the placeholder ones would have.
    crate::progress::phase("opcache-manifest-bake");
    let phase_started = Instant::now();
    let opcache_manifest = opcache_prelude::collect_manifest(
        filename,
        &opcache_included_files,
        &opcache_autoloaded_files,
    );
    // The manifest's scripts hold hash slots, so the runtime tier gets what they leave.
    codegen::set_opcache_manifest_len(opcache_manifest.len());
    // Re-decide `opcache.preload` against the COMPLETE manifest, which is the set
    // `preload_statistics` reports. Only the `in_manifest` arm can differ from the verdict taken
    // above (the directive, the SAPI gate and the path resolution are all manifest-independent).
    // There is no out-of-manifest diagnostic to emit any more: `inject_preload_require` has
    // already made the preload file part of this binary, so it is always a manifest member.
    let opcache_preload =
        opcache_prelude::preload_verdict(php_version, web, &ini_overrides, &opcache_manifest);
    let opcache_preload_statistics = opcache_prelude::preload_statistics(
        &opcache_preload,
        &opcache_manifest,
        &opcache_preload_symbols,
    );
    let ast = opcache_prelude::bake_manifest(
        ast,
        &opcache_bake_sites,
        php_version,
        web,
        &opcache_manifest,
        &ini_overrides,
        opcache_preload_statistics.as_ref(),
        strict_opcache,
    );
    timings.record_since("opcache-manifest-bake", phase_started);

    let ast = if web_application {
        web_prelude::application::wrap_bootstrap(ast)
    } else { ast };

    crate::progress::phase("opt-fold");
    let phase_started = Instant::now();
    let ast = optimize::fold_constants_for_target(ast, target);
    timings.record_since("opt-fold", phase_started);

    crate::progress::phase("typecheck");
    let phase_started = Instant::now();
    let check_options = types::CheckOptions { strict_locals };
    // Type checking runs to a generic-instantiation fixpoint, so every reachable template has
    // become an ordinary monomorphic declaration before anything downstream sees the program.
    let (mut ast, mut check_result) = match crate::generics::monomorphize(ast, |program, bounds| {
        types::check_with_target_and_options(program, target, check_options, bounds)
    }) {
        Ok(pair) => pair,
        Err(e) => {
            crate::progress::clear();
            // A file autoloaded while checking compiled before the error, as in php.
            for warning in errors::take_deferred_warnings() {
                errors::report_warning(&warning);
            }
            return Err(PipelineFailure::compile(e));
        }
    };
    if ffi_prelude_injected
        && !check_result.required_libraries.iter().any(|library| library == "elephc_ffi")
    {
        check_result.required_libraries.push("elephc_ffi".to_string());
    }
    timings.record_since("typecheck", phase_started);
    if emit == Emit::Phpext && hosted_php_ext.is_some() {
        return Err(PipelineFailure::message(FailureKind::Configuration, PHPEXT_CORE_RUNTIME_ONLY));
    }
    // A file autoloaded while checking was prepared after the drain above.
    for warning in errors::take_deferred_warnings().iter().chain(&check_result.warnings) {
        errors::report_warning(warning);
    }
    crate::uri_prelude::apply_reflection_signatures(&mut check_result);
    // The instantiation report is printed here, before declaration pruning and codegen: every
    // template is already gone and every remaining `<...>` name is a concrete instantiation, so
    // this is the complete monomorphization set. It is diagnostic only and changes nothing.
    if report_generics {
        crate::errors::sink::emit_line(
            crate::errors::sink::LineSeverity::Note,
            crate::generics::instantiation_report(&ast),
        );
    }
    if !target.supports_current_backend() {
        return Err(PipelineFailure::message(
            FailureKind::Configuration,
            format!(
                "Target '{}' is recognized, but it is outside the current supported target matrix",
                target
            ),
        ));
    }

    crate::progress::phase("exports-scan");
    let phase_started = Instant::now();
    let exported_classes = if emit == Emit::Phpext {
        crate::phpext::constants::materialize_native_constants(
            &mut ast, &mut check_result.classes, &mut check_result.interfaces, target,
        );
        match crate::phpext::classes::collect(&ast, &check_result.classes, target) {
            Ok(classes) => classes,
            Err(error) => {
                return Err(PipelineFailure::compile(error.with_file(filename.to_string())));
            }
        }
    } else { Vec::new() };
    let mut exported_functions = match if emit == Emit::Phpext {
        exports::collect_for_php(&ast, &check_result.functions)
    } else { exports::collect(&ast, &check_result.functions) } {
        Ok(exports) => exports,
        Err(e) => {
            return Err(PipelineFailure::compile(e.with_file(filename.to_string())));
        }
    };
    if emit == Emit::Phpext {
        let names = exported_classes.iter().map(|class| class.name.clone()).collect();
        for export in exported_functions.values() {
            if let Err(error) = crate::phpext::classes::validate_signature_classes(
                &export.name, &export.source_sig, &names, export.span) {
                return Err(PipelineFailure::compile(error.with_file(filename.to_string())));
            }
        }
        for method in exported_classes.iter().flat_map(|class| &class.methods) {
            exported_functions.insert(method.export.name.clone(), method.export.clone());
        }
        for helper in exported_classes.iter().flat_map(|class| &class.helpers) {
            exported_functions.insert(helper.export.name.clone(), helper.export.clone());
        }
    }
    timings.record_since("exports-scan", phase_started);
    let exported_constants = if emit == Emit::Phpext {
        match crate::phpext::constants::collect(&ast, &export_constants, target) {
            Ok(constants) => constants,
            Err(error) => {
                return Err(PipelineFailure::compile(error.with_file(filename.to_string())));
            }
        }
    } else { Vec::new() };
    if emit == Emit::Phpext && exported_functions.is_empty() && exported_constants.is_empty() && exported_classes.is_empty() {
        return Err(PipelineFailure::message(
            FailureKind::Configuration,
            "--emit phpext requires at least one #[Export] function or class, or an --export-constant selection",
        ));
    }
    if matches!(emit, Emit::Executable)
        && !check_only
        && !emit_ir
        && !exported_functions.is_empty()
    {
        let names: Vec<&str> = exported_functions.keys().map(String::as_str).collect();
        crate::errors::sink::emit_line(
            crate::errors::sink::LineSeverity::Warning,
            format!(
                "warning: ignoring #[Export] on functions {:?} — --emit cdylib is required to expose them",
                names
            ),
        );
    }

    if check_only && exported_functions.is_empty() && exported_classes.is_empty() {
        crate::progress::clear();
        timings.report();
        crate::progress::finish_ok(&format!("Checked '{}'", filename), timings.elapsed());
        return Ok(PipelineOutcome::new(OutcomeMode::Checked, ProducedFiles::default(), &timings));
    }

    // The post-typecheck optimizer runs through the same entry the test drivers use, so a checker
    // fact one of its phases needs is wired once (`optimize::optimize_checked_program`).
    let mut phase_started = Instant::now();
    let ast = optimize::optimize_checked_program(ast, &check_result, |phase, starting| {
        if starting {
            crate::progress::phase(phase.label());
            phase_started = Instant::now();
        } else {
            timings.record_since(phase.label(), phase_started);
        }
    });

    crate::progress::phase("decl-reach");
    let phase_started = Instant::now();
    let mut exported_function_names: HashSet<String> =
        exported_functions.keys().cloned().collect();
    exported_function_names.extend(exported_classes.iter().map(|class| format!("{}::", class.name)));
    if crate::intl::program_uses_intl(&ast) {
        exported_function_names.extend(crate::intl::root_function_names());
    }
    // The hoisted `opcache.preload` body is a reachability ROOT. Nothing in PHP calls it —
    // the `--web` entry stub does, in assembly, before the request loop — so the declaration
    // pruner sees an unreferenced function and removes it, taking the preload's side effects
    // with it. That failure is silent: the responses come out clean, which is what the hoist
    // was for, and the preload simply never runs.
    if preload_startup_path.is_some() {
        exported_function_names.insert(crate::web_prelude::PRELOAD_STARTUP_FN.to_string());
    }
    if web_application {
        exported_function_names.extend([
            web_prelude::application::READY,
            web_prelude::application::REQUEST,
            web_prelude::application::SHUTDOWN,
            web_prelude::application::CONTEXT_OPTION,
        ].map(str::to_string));
    }
    // A generic instantiation is reachable by construction — it exists only because a call
    // site asked for it — but no call site NAMES it: the source still says `identity(5)` and
    // lowering is what resolves that to `identity<int>`. Without this the pruner drops every
    // instantiation as unreferenced and lowering finds nothing to call.
    exported_function_names.extend(crate::generics::instantiation_roots(
        &check_result.requested_instantiations,
    ));
    // A promotable clone is reachable the same way: only lowering's redirect names it.
    exported_function_names.extend(crate::generics::promotable_clones::promotable_clone_roots(
        &check_result.requested_promotable_clones,
    ));
    let exported_function_names = exported_function_names;
    let ast = optimize::prune_unreachable_declarations(
        ast,
        &mut check_result,
        optimize::reachability::PruneOptions {
            inventory: &prelude_inventory,
            forced_groups: &forced_groups,
            exported_functions: &exported_function_names,
            eval_forced: with_crates.contains("eval"),
        },
    );
    timings.record_since("decl-reach", phase_started);
    // Reachability removes bridge requirements belonging only to dead declarations.
    if emit == Emit::Phpext && !check_result.required_libraries.is_empty() {
        return Err(PipelineFailure::message(FailureKind::Configuration, PHPEXT_CORE_RUNTIME_ONLY));
    }
    if emit == Emit::Phpext && !exported_classes.is_empty() {
        if let Err(error) = crate::phpext::constants::validate_native_widening(
            &check_result.classes, &check_result.interfaces,
        ) {
            return Err(PipelineFailure::compile(error.with_file(filename.to_string())));
        }
    }
    codegen::prepare_declared_name_order(
        &ast,
        &check_result.classes,
        &check_result.interfaces,
    );

    if emit_ir {
        let text = eir_output::emit(
            &ast,
            &check_result,
            target,
            emit,
            filename,
            web,
            ir_opt,
            &exported_functions,
            &exported_classes,
            &opcache_manifest,
            &mut timings,
        )?;
        return Ok(PipelineOutcome::new(OutcomeMode::Ir(text), ProducedFiles::default(), &timings));
    }
    crate::progress::phase("ir-lower");
    let phase_started = Instant::now();
    let mut ir_module = match ir_lower::lower_program_with_source_path_and_web(
        &ast,
        &check_result,
        target,
        Path::new(filename),
        web,
    ) {
        Ok(module) => module,
        Err(ir_lower::LoweringError::Unsupported(error)) => {
            // A refused shape is an ordinary source-level diagnostic, so it is reported with the
            // same file/line formatting as a checker error instead of a bare backend message.
            return Err(PipelineFailure::compile(error.with_file(filename.to_string())));
        }
        Err(err) => {
            return Err(PipelineFailure::message(
                FailureKind::Backend,
                format!("EIR lowering error: {}", err),
            ));
        }
    };
    ir_module.web_application = web_application;
    crate::phpext::class_helpers::lower(&mut ir_module, &exported_classes);
    ir_module.included_files = opcache_manifest
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    timings.record_since("ir-lower", phase_started);

    if emit.is_library() || (check_only && !exported_functions.is_empty()) {
        let validate = if emit == Emit::Phpext { exports::validate_phpext_call_graph } else { exports::validate_cdylib_call_graph };
        if let Err(error) = validate(&ir_module, &exported_functions) {
            return Err(PipelineFailure::compile(error.with_file(filename.to_string())));
        }
    }

    if check_only {
        crate::progress::clear();
        timings.report();
        crate::progress::finish_ok(&format!("Checked '{}'", filename), timings.elapsed());
        return Ok(PipelineOutcome::new(OutcomeMode::Checked, ProducedFiles::default(), &timings));
    }

    crate::progress::phase("ir-opt");
    let phase_started = Instant::now();
    // WASM audits the original EIR and then a separately optimized copy (see `codegen_wasm`).
    if ir_opt && !target.is_wasm() {
        ir_passes::optimize_module(&mut ir_module);
    }
    // A throw for an array operand must be correct with and without the optimizer.
    ir_passes::guard_array_operator_operands(&mut ir_module);
    timings.record_since("ir-opt", phase_started);
    // The shape merge has now folded everything the EIR comparison could prove identical, so what
    // remains is the measured case for widening it: candidates whose lowered bodies agree.
    if report_generics {
        crate::errors::sink::emit_line(
            crate::errors::sink::LineSeverity::Note,
            codegen::generic_body_sharing_oracle(&ir_module, regalloc_linear),
        );
    }

    ir_module.apm_collector = apm_collector;
    // What the probe reads at start: the project's `[apm]` patterns (`+` includes, `-`
    // excludes) and the build's identity (`@`), which its snapshots carry so a collector
    // marks deploys.
    if with_crates.contains("probe") {
        let mut rules = String::new();
        for pattern in &apm_include {
            rules.push_str(&format!("+{pattern}\n"));
        }
        for pattern in &apm_exclude {
            rules.push_str(&format!("-{pattern}\n"));
        }
        let build = crate::project_monitoring::build_identity(std::path::Path::new(filename));
        rules.push_str(&format!("@{build}\n"));
        ir_module.apm_rules = Some(rules);
    }
    // WebAssembly target: lower EIR to a `.wat` module and emit `.wat`/`.wasm`.
    // This bypasses the native runtime object, assembler, and linker entirely.
    if target.is_wasm() {
        return emit_wasm_artifacts(
            &ir_module,
            ir_opt,
            emit,
            emit_asm,
            filename,
            &output_paths,
            !entry.is_test_suite(),
            &mut timings,
        );
    }
    backend::emit_and_link(backend::BackendInputs {
        repl_build: entry.is_repl_host(),
        announce_success: !entry.is_test_suite(),
        filename,
        with_crates: &with_crates,
        ini_overrides: &ini_overrides,
        linked_php_surfaces: &linked_php_surfaces,
        hosted_php_ext: hosted_php_ext.as_ref(),
        ir_module,
        web,
        web_isolation,
        extra_link_libs: &extra_link_libs,
        extra_link_paths: &extra_link_paths,
        extra_frameworks: &extra_frameworks,
        required_libraries: &check_result.required_libraries,
        target,
        emit,
        heap_size,
        gc_stats,
        counters,
        instrument,
        heap_debug,
        exported_functions: &exported_functions,
        exported_constants: &exported_constants,
        exported_classes: &exported_classes,
        regalloc_linear,
        emit_debug_info,
        keep_symbols,
        output_paths: &output_paths,
        emit_source_map,
        source_text: entry.generated_source(),
        emit_asm,
        native_cache_dir: native_cache_dir.as_deref(),
        php_config: php_config.as_deref(),
        timings: &mut timings,
    })
}

/// Lowers an EIR module to WebAssembly, validates the assembled bytes, and only
/// then publishes the target artifacts.
///
/// The WAT is generated in memory, assembled to a `.wasm` binary with the
/// pure-Rust `wat` crate, and type-validated with `wasmparser` before any file
/// is written. `--emit-asm` performs the same assembly and validation even when
/// only `.wat` is requested. The `.wat`, `.wasm`, and npm package are written
/// through staged writes and renames, so backend, assembly, and validation
/// failures publish nothing and write failures never expose partial destinations.
/// The native runtime object, assembler, and linker are never involved.
fn emit_wasm_artifacts(
    module: &ir::Module,
    ir_opt: bool,
    emit: Emit,
    emit_asm: bool,
    filename: &str,
    output_paths: &OutputPaths,
    announce_success: bool,
    timings: &mut CompileTimings,
) -> PipelineResult {
    let phase_started = Instant::now();
    let wat = match codegen_wasm::generate_with_options(module, emit, ir_opt) {
        Ok(wat) => wat,
        Err(err) => {
            return Err(PipelineFailure::message(
                FailureKind::Backend,
                format!("WebAssembly backend error: {}", err.user_message()),
            ));
        }
    };
    timings.record_since("codegen-wasm", phase_started);

    let source_stem = Path::new(filename)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("output");

    // Assemble, type-validate, and publish in one step: nothing is written until
    // the bytes validate (`--emit-asm` included), and every artifact is written
    // through staged writes so a failure never exposes a partial destination.
    let phase_started = Instant::now();
    let published = match codegen_wasm::publish_wasm_artifacts(
        &wat,
        emit,
        emit_asm,
        source_stem,
        &output_paths.asm,
        &output_paths.bin,
        output_paths.package_dir.as_deref(),
    ) {
        Ok(outcome) => outcome,
        Err(err) => {
            let kind = match &err {
                codegen_wasm::WasmPublishError::Write { .. }
                | codegen_wasm::WasmPublishError::Npm { .. } => FailureKind::Io,
                _ => FailureKind::Backend,
            };
            return Err(PipelineFailure::message(kind, err.to_string()));
        }
    };
    timings.record_since("publish-wasm", phase_started);

    // The `.wat` is published in every mode; the `.wasm` (or npm package) only
    // when the run does not stop at the assembly, mirroring the native plan.
    let mut files = ProducedFiles::default();
    files.assembly = Some(output_paths.asm.clone());
    if !emit_asm {
        files.artifact = Some(output_paths.bin.clone());
    }

    crate::progress::clear();
    timings.report();
    // Cleanup failures after publication are non-fatal: every requested
    // destination has already committed.
    for warning in published.cleanup_warnings() {
        crate::errors::sink::emit_line(
            crate::errors::sink::LineSeverity::Warning,
            format!("warning: {warning}"),
        );
    }
    if announce_success {
        if emit_asm {
            crate::progress::finish_ok(
                &format!(
                    "Emitted WebAssembly text '{}' -> '{}'",
                    filename,
                    output_paths.asm.display()
                ),
                timings.elapsed(),
            );
        } else if matches!(emit, Emit::NpmPackage) {
            let package_dir = output_paths
                .package_dir
                .as_deref()
                .expect("NPM output has a package directory");
            crate::progress::finish_ok(
                &format!("Compiled '{}' -> NPM package '{}'", filename, package_dir.display()),
                timings.elapsed(),
            );
        } else {
            crate::progress::finish_ok(
                &format!("Compiled '{}' -> '{}'", filename, output_paths.bin.display()),
                timings.elapsed(),
            );
        }
    }
    let mode = if emit_asm { OutcomeMode::Assembly } else { OutcomeMode::Artifact };
    Ok(PipelineOutcome::new(mode, files, timings))
}

/// Returns the last INI override for `name`, or an empty string when absent.
fn ini_override<'a>(overrides: &'a [(String, String)], name: &str) -> &'a str {
    overrides
        .iter()
        .rev()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map_or("", |(_, value)| value.as_str())
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit coverage for compile-time INI parsing shared by the tidy prelude.
    //!
    //! Called from:
    //! - `cargo test --bin elephc pipeline::tests`.
    //!
    //! Key details:
    //! - Mirrors `zend_ini_parse_bool`'s named spellings and `strtol` fallback.

    use super::ini_bool;

    /// Named truthy/falsy spellings and leading integer prefixes match PHP.
    #[test]
    fn ini_bool_matches_php() {
        for value in ["1", "2", "-3", "on", "On", "true", "yes", "1x", " 2"] {
            assert!(ini_bool(value), "{value:?} must be true");
        }
        for value in [
            "",
            "0",
            "false",
            "no",
            "off",
            "none",
            " true ",
            "0x10",
            "junk",
            "  none  ",
        ] {
            assert!(!ini_bool(value), "{value:?} must be false");
        }
        assert!(ini_bool("999999999999999999999999999999999999999999"));
    }
}
