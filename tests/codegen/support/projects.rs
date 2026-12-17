//! Purpose:
//! Project fixture helpers for CLI and multi-file codegen tests.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Creates isolated temporary projects, invokes the elephc binary, and supports include/require fixtures.

use super::*;

/// Combines checker-required libraries with libraries required by feature-gated runtime helpers.
fn link_requirements_for_runtime_features(
    check_result: &elephc::types::CheckResult,
    runtime_features: elephc::codegen::RuntimeFeatures,
) -> TestLinkRequirements {
    TestLinkRequirements::new(
        check_result.required_libraries.clone(),
        elephc::codegen::link_requirements_for_runtime_features(runtime_features),
    )
}

/// Source inputs retained before project-fixture transformations.
struct ProjectSourceInputs<'a> {
    source: &'a str,
    included: elephc::resolver::IncludedDeclarationSources,
    autoload: elephc::autoload::DeclarationSourceFiles,
    /// Canonical path of every file the autoload pass loaded, as `pipeline::compile` keeps it.
    autoloaded_files: Vec<std::path::PathBuf>,
}

/// Generates user and runtime assembly for project fixtures through the canonical EIR backend.
fn generate_project_asm(
    program: &elephc::parser::ast::Program,
    check_result: &elephc::types::CheckResult,
    source_path: &Path,
    included_files: &[std::path::PathBuf],
    heap_size: usize,
    gc_stats: bool,
    heap_debug: bool,
    requires_elephc_tls: bool,
    sources: ProjectSourceInputs<'_>,
) -> (String, String, elephc::codegen::RuntimeFeatures) {
    let source_catalog = elephc::ir::SourceCatalog::from_units(std::iter::once(elephc::resolver::SourceUnit {
        canonical_path: source_path.canonicalize().unwrap_or_else(|_| source_path.to_path_buf()),
        mode: elephc::source::SourceMode::Php,
        source: std::sync::Arc::from(sources.source),
    }).chain(sources.included.source_units.into_values())
      .chain(sources.autoload.source_units.into_values()))
        .expect("project source snapshot merge failed");
    let mut ir_module = lower_and_validate_ir_for_codegen_fixture(
        program, check_result, source_path, source_catalog,
    );
    // Like the in-process harness (`compiler.rs`), keep the runtime's diagnostics on stderr so an
    // assertion can tell them from program output; the shipped default is php CLI's stdout.
    ir_module.display_errors_startup =
        Some(elephc::codegen_support::startup_display_errors().unwrap_or(2));
    // `get_included_files()` lists the entry file first, then every statically resolved include.
    ir_module.included_files = std::iter::once(source_path)
        .chain(included_files.iter().map(std::path::PathBuf::as_path))
        .map(|path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf()))
        .map(|path| path.display().to_string())
        .collect();
    // Like the single-file harness: runtime diagnostics stay on stderr so assertions can tell them
    // from program output (the shipped default is php CLI's stdout; `--ini display_errors=...`
    // through `set_ini_overrides` names another mode).
    ir_module.display_errors_startup =
        Some(elephc::codegen_support::startup_display_errors().unwrap_or(2));
    ir_module.declared_class_source_files = sources.autoload.class_likes;
    ir_module.declared_function_source_files = sources.autoload.functions;
    ir_module.declared_class_source_files.extend(sources.included.class_likes);
    ir_module.declared_function_source_files.extend(sources.included.functions);
    // Mirrors `pipeline::compile`: the autoload pass already performed these inclusions, and
    // the generated program has to know, or an `include_once` of an autoloaded file redeclares
    // it here while the CLI answers "already included".
    elephc::autoload::record_compile_time_inclusions(
        &mut ir_module,
        program,
        &sources.autoloaded_files,
    );
    let exported_functions = HashMap::default();
    let regalloc_linear = !matches!(std::env::var("ELEPHC_REGALLOC").as_deref(), Ok("stack"));
    let generated_user_asm = elephc::codegen::generate_user_asm_from_ir_with_options_and_features(
        &ir_module,
        gc_stats,
        false, // counters
        elephc::codegen::Instrumentation::Off, // instrument
        false, // probe
        heap_debug,
        requires_elephc_tls,
        elephc::codegen::Emit::Executable,
        &exported_functions,
        regalloc_linear,
        false,
        elephc::codegen::WebIsolation::Worker,
        None, // spill: fixtures are small enough to stay in memory
    )
    .expect("EIR backend codegen failed for project fixture");
    let mut runtime_features = ir_module.required_runtime_features;
    runtime_features.handler_state |= generated_user_asm.handler_state;
    runtime_features.object_clone |= generated_user_asm.object_clone;
    let user_asm = generated_user_asm.asm.into_string();
    let runtime_asm =
        elephc::codegen::generate_runtime_with_features(heap_size, target(), runtime_features);
    (user_asm, runtime_asm, runtime_features)
}

// Creates an isolated temporary directory for CLI tests using a unique prefix,
// process ID, thread ID, and auto-incrementing counter. Used to avoid file collisions
// when tests run in parallel.
/// Creates cli test dir for the surrounding test or metadata fixture.
pub(crate) fn make_cli_test_dir(prefix: &str) -> std::path::PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("{}_{}_{:?}_{}", prefix, pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    dir
}

// Returns the path to the `elephc` CLI binary built by cargo.
// Resolves `CARGO_BIN_EXE_elephc` env var or falls back to locating the binary
// relative to the current test executable (handles `deps/` suffix stripping).
/// Provides the Elephc cli bin helper used by the projects module.
pub(crate) fn elephc_cli_bin() -> String {
    std::env::var("CARGO_BIN_EXE_elephc").unwrap_or_else(|_| {
        let mut path = std::env::current_exe().expect("failed to resolve current test binary");
        path.pop();
        if path.ends_with("deps") {
            path.pop();
        }
        path.join("elephc").to_string_lossy().into_owned()
    })
}

/// Provides an `elephc` command for top-level dispatch tests, with an isolated
/// `XDG_CACHE_HOME` and `dir` as working directory; callers pass the command word.
pub(crate) fn elephc_root_command(dir: &Path) -> Command {
    let mut cmd = Command::new(elephc_cli_bin());
    cmd.env("XDG_CACHE_HOME", dir.join("cache-root"));
    cmd.current_dir(dir);
    cmd
}

/// Provides a command for compiling a source with the explicit `build` selector.
pub(crate) fn elephc_cli_command(dir: &Path) -> Command {
    let mut cmd = elephc_root_command(dir);
    cmd.arg("build");
    // A test that asked for the interpreter (`with_eval()`) asks the CLI for it the same way.
    if eval_requested() {
        cmd.arg("--with-eval");
    }
    cmd
}

/// Constructs a CLI command backed by a hermetic managed-PCRE2 project fixture.
pub(crate) fn elephc_cli_command_with_managed_pcre2(dir: &Path) -> Command {
    let cache = prepare_managed_pcre2_cli_project(dir);
    let mut cmd = elephc_cli_command(dir);
    cmd.env("ELEPHC_NATIVE_CACHE", cache);
    cmd
}

// Compiles a PHP source string with conditional defines and runs the resulting binary.
// Uses the full compiler pipeline (no CLI subprocess) with the default 8_388_608-byte heap.
// Returns stdout. Cleans up the temporary directory after execution.
/// Provides the Compile and run with defines helper used by the projects module.
pub(crate) fn compile_and_run_with_defines(source: &str, defines: &[&str]) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let define_set: HashSet<String> = defines.iter().map(|define| (*define).to_string()).collect();
    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_defines(source, &dir, &define_set, 8_388_608, false, false);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let elephc_out = assemble_and_run(
        &user_asm,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    let _ = fs::remove_dir_all(&dir);
    elephc_out
}

// Writes a PHP source file to a temp directory and compiles it using the `elephc` CLI
// (not the library). Passes `--define` flags for each define in `defines`.
// Runs the resulting binary and returns stdout. Cleans up the temp directory.
// Used for CLI integration tests that exercise the binary interface end-to-end.
/// Provides the Compile cli file and run helper used by the projects module.
pub(crate) fn compile_cli_file_and_run(source: &str, defines: &[&str]) -> String {
    compile_cli_file_and_run_with_native(source, defines, false)
}

/// Compiles and runs a CLI fixture with a verified managed-PCRE2 test artifact.
pub(crate) fn compile_cli_file_and_run_with_managed_pcre2(
    source: &str,
    defines: &[&str],
) -> String {
    compile_cli_file_and_run_with_native(source, defines, true)
}

/// Compiles and runs a CLI fixture with arbitrary compiler FLAGS.
///
/// The only way a test can exercise a flag the library fixtures do not thread — `--strict-locals`
/// among them — through the real pipeline the user gets.
pub(crate) fn compile_cli_file_and_run_with_flags(source: &str, flags: &[&str]) -> String {
    compile_cli_file_and_run_with_native_and_flags(source, &[], false, flags)
}

/// Compiles a CLI fixture once with flags and executes each requested argument vector.
pub(crate) fn compile_cli_file_and_run_with_flags_per_argv(
    source: &str,
    flags: &[&str],
    argvs: &[&[&str]],
) -> Vec<String> {
    compile_cli_file_and_run_with_native_and_flags_per_argv(source, &[], false, flags, argvs)
}

/// Compiles a CLI fixture with arbitrary compiler FLAGS and asserts compilation FAILS.
///
/// The real-CLI counterpart to `compile_cli_file_and_run_with_flags`: exercises the same
/// `elephc` binary and argument-parsing path a REJECTION under a flag like `--strict-locals`
/// actually goes through, rather than a library-level `CheckOptions` replica. Returns stderr.
pub(crate) fn compile_cli_file_with_flags_expect_failure(source: &str, flags: &[&str]) -> String {
    let dir = make_cli_test_dir("elephc_cli_test_fail");

    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();

    let mut compile_cmd = elephc_cli_command(&dir);
    for flag in flags {
        compile_cmd.arg(flag);
    }
    compile_cmd.arg(&php_path);
    let compile_out = compile_cmd.output().expect("failed to run elephc CLI");
    assert!(
        !compile_out.status.success(),
        "elephc CLI unexpectedly succeeded"
    );

    let _ = fs::remove_dir_all(&dir);
    String::from_utf8(compile_out.stderr).unwrap()
}

/// Compiles a CLI fixture, asserts the program fails at runtime, and returns both output streams.
///
/// Unlike the library-level failure helpers, this runs the real `elephc` binary through the
/// prelude-injection pipeline, so a fixture may depend on Core INI or another prelude function.
pub(crate) fn compile_cli_file_expect_runtime_failure(source: &str) -> String {
    let dir = make_cli_test_dir("elephc_cli_test_runtime_fail");
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();

    let compile_out = elephc_cli_command(&dir)
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI");
    assert!(
        compile_out.status.success(),
        "elephc CLI failed: {}",
        String::from_utf8_lossy(&compile_out.stderr)
    );

    let output = run_binary(&dir.join("main"), &dir);
    assert!(!output.status.success(), "CLI-compiled binary unexpectedly succeeded");
    let (mut combined, diagnostics) = split_display_diagnostics(
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    );
    combined.push_str(&diagnostics);
    let _ = fs::remove_dir_all(&dir);
    combined
}

/// Compiles a CLI fixture with flags, asserts it SUCCEEDS, and returns the compiler's stderr.
///
/// `--report-generics` and `--timings` write to stderr on a successful compile, which
/// `compile_cli_file_and_run_with_flags` discards while returning only the binary's stdout.
/// This keeps the compiler's own stream for assertion without running the produced binary.
pub(crate) fn compile_cli_file_with_flags_capturing_stderr(source: &str, flags: &[&str]) -> String {
    let dir = make_cli_test_dir("elephc_cli_test_stderr");

    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();

    let mut compile_cmd = elephc_cli_command(&dir);
    for flag in flags {
        compile_cmd.arg(flag);
    }
    compile_cmd.arg(&php_path);
    let compile_out = compile_cmd.output().expect("failed to run elephc CLI");
    assert!(
        compile_out.status.success(),
        "elephc CLI failed: {}",
        String::from_utf8_lossy(&compile_out.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
    String::from_utf8(compile_out.stderr).unwrap()
}
/// Compiles and executes a CLI fixture with definitions and optional managed PCRE2.
fn compile_cli_file_and_run_with_native(
    source: &str,
    defines: &[&str],
    managed_pcre2: bool,
) -> String {
    compile_cli_file_and_run_with_native_and_flags(source, defines, managed_pcre2, &[])
}

/// The body shared by every CLI fixture runner: defines, optional managed PCRE2, extra flags.
fn compile_cli_file_and_run_with_native_and_flags(
    source: &str,
    defines: &[&str],
    managed_pcre2: bool,
    flags: &[&str],
) -> String {
    compile_cli_file_and_run_with_native_and_flags_per_argv(
        source, defines, managed_pcre2, flags, &[&[]],
    )
    .remove(0)
}

/// Shares CLI compilation while preserving each run's arguments and success assertion.
fn compile_cli_file_and_run_with_native_and_flags_per_argv(
    source: &str,
    defines: &[&str],
    managed_pcre2: bool,
    flags: &[&str],
    argvs: &[&[&str]],
) -> Vec<String> {
    let dir = make_cli_test_dir("elephc_cli_test");

    let php_path = dir.join("main.php");
    fs::write(&php_path, source).unwrap();

    let mut compile_cmd = if managed_pcre2 {
        elephc_cli_command_with_managed_pcre2(&dir)
    } else {
        elephc_cli_command(&dir)
    };
    for define in defines {
        compile_cmd.arg("--define").arg(define);
    }
    for flag in flags {
        compile_cmd.arg(flag);
    }
    compile_cmd.arg(&php_path);
    let compile_out = compile_cmd.output().expect("failed to run elephc CLI");
    assert!(
        compile_out.status.success(),
        "elephc CLI failed: {}",
        String::from_utf8_lossy(&compile_out.stderr)
    );

    let bin_path = dir.join("main");
    let outputs = argvs.iter().map(|args| {
        let output = run_binary_with_args(&bin_path, &dir, args);
        assert!(
            output.status.success(),
            "CLI-compiled binary exited with error for {args:?}: {}",
            String::from_utf8_lossy(&output.stderr),
        );
        split_display_diagnostics(
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
        .0
    }).collect();

    let _ = fs::remove_dir_all(&dir);
    outputs
}

/// Compiles a multi-file project through the real `elephc` CLI and runs the binary.
///
/// Use this instead of `compile_and_run_files` when the behaviour under test depends on the
/// production pipeline. The in-process multi-file helpers are hand-rolled reimplementations of
/// `pipeline::compile` and do not carry everything it does — declaration-to-file attribution for
/// the entry program's own includes, for one — so a fixture that needs it silently observes the
/// fallback instead of the real answer.
pub(crate) fn compile_cli_files_and_run(files: &[(&str, &str)], main_file: &str) -> String {
    let dir = make_cli_test_dir("elephc_cli_project");

    for (path, content) in files {
        let full_path = dir.join(path);
        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full_path, content).unwrap();
    }

    let main_path = dir.join(main_file);
    let mut compile_cmd = elephc_cli_command(&dir);
    // Like the in-process harness: runtime diagnostics stay on stderr so a fixture can tell them
    // from program output; the shipped default (php CLI's stdout) is pinned by
    // `tests/display_errors_tests.rs`.
    compile_cmd.args(["--ini", "display_errors=stderr"]);
    compile_cmd.arg(&main_path);
    let compile_out = compile_cmd.output().expect("failed to run elephc CLI");
    assert!(
        compile_out.status.success(),
        "elephc CLI failed: {}",
        String::from_utf8_lossy(&compile_out.stderr)
    );

    let bin_path = main_path.with_extension("");
    let output = run_binary(&bin_path, &dir);
    assert!(
        output.status.success(),
        "CLI-compiled binary exited with error: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
    String::from_utf8(output.stdout).unwrap()
}

/// Like [`compile_cli_files_and_run`], but also returns the compiler's stderr.
///
/// A multi-file fixture uses it to assert which files the build took into the compiled program:
/// a class file the compiler hands to the runtime autoloader is reported there
/// (`warning: autoload: '…' is not compiled`), while the program's output is the same either way.
pub(crate) fn compile_cli_files_and_run_with_compile_stderr(
    files: &[(&str, &str)],
    main_file: &str,
) -> (String, String) {
    let (compile_stderr, stdout, _) =
        compile_cli_files_and_run_with_compile_and_run_stderr(files, main_file);
    (compile_stderr, stdout)
}

/// Like [`compile_cli_files_and_run_with_compile_stderr`], but also returns the BINARY's stderr,
/// which is where a compiled program writes php's warnings (php itself writes them to stdout).
pub(crate) fn compile_cli_files_and_run_with_compile_and_run_stderr(
    files: &[(&str, &str)],
    main_file: &str,
) -> (String, String, String) {
    compile_cli_files_with_env_and_run(files, main_file, &[])
}

/// Like [`compile_cli_files_and_run_with_compile_and_run_stderr`], with `env` set on the COMPILER
/// (a trace such as `ELEPHC_TYPECHECK_TIMES` that a test counts on the compile stderr).
pub(crate) fn compile_cli_files_with_env_and_run(
    files: &[(&str, &str)],
    main_file: &str,
    env: &[(&str, &str)],
) -> (String, String, String) {
    let dir = make_cli_test_dir("elephc_cli_project");

    for (path, content) in files {
        let full_path = dir.join(path);
        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full_path, content).unwrap();
    }

    let main_path = dir.join(main_file);
    let mut compile_cmd = elephc_cli_command(&dir);
    // Like the in-process harness: runtime diagnostics stay on stderr so a fixture can tell them
    // from program output; the shipped default (php CLI's stdout) is pinned by
    // `tests/display_errors_tests.rs`.
    compile_cmd.args(["--ini", "display_errors=stderr"]);
    compile_cmd.arg(&main_path);
    compile_cmd.envs(env.iter().copied());
    let compile_out = compile_cmd.output().expect("failed to run elephc CLI");
    let compile_stderr = String::from_utf8_lossy(&compile_out.stderr).to_string();
    assert!(compile_out.status.success(), "elephc CLI failed: {compile_stderr}");

    let bin_path = main_path.with_extension("");
    let output = run_binary(&bin_path, &dir);
    assert!(
        output.status.success(),
        "CLI-compiled binary exited with error: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
    (
        compile_stderr,
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

// Compiles a PHP source string and runs the resulting binary, asserting that it
// terminates with a non-zero exit code. Returns stderr from the failed binary.
// Uses the library directly (not CLI), with default heap size 8_388_608 bytes.
/// Provides the Compile and run expect failure helper used by the projects module.
pub(crate) fn compile_and_run_expect_failure(source: &str) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run_expect_failure(
        &user_asm,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    let _ = fs::remove_dir_all(&dir);
    output
}

/// Compiles a PHP source string through type checking and returns the expected diagnostic.
pub(crate) fn compile_expect_type_error(source: &str) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_type_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let synthetic_main = dir.join("test.php");
    elephc::span::Span::register_source_path(0, synthetic_main.display().to_string());
    let tokens = elephc::lexer::tokenize(source).expect("tokenize failed");
    let ast = elephc::parser::parse(&tokens).expect("parse failed");
    let ast = elephc::magic_constants::substitute_file_and_scope_constants(ast, &synthetic_main);
    let define_set = HashSet::default();
    let ast = elephc::conditional::apply(ast, &define_set);
    let ast = elephc::goto_lowering::lower_program(ast, &synthetic_main.display().to_string())
        .expect("goto lowering failed");
    let (autoload_registry, ast) = elephc::autoload::Registry::build(&dir, ast);
    elephc::codegen::set_autoload_rule_count(autoload_registry.rule_count());
    let resolved = elephc::resolver::resolve(ast, &dir).expect("resolve failed");
    let resolved = elephc::autoload::collect_aliases(resolved).expect("alias collection failed");
    let mut prelude_inventory = elephc::optimize::reachability::PreludeInventory::new();
    let resolved =
        elephc::pdo_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    // Same injection order as `pipeline::compile`: mysqli after PDO, so the
    // shared `elephc_pdo` externs are merged in exactly once.
    let resolved = elephc::mysqli_prelude::inject_if_used(
        resolved,
        false,
        elephc::php_version::PhpVersion::default(),
        &mut prelude_inventory,
    );
    let resolved = elephc::xml_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::uri_prelude::inject_if_used_for_version(
        resolved,
        false,
        elephc::php_version::PhpVersion::default(),
        &mut prelude_inventory,
    );
    let resolved = elephc::core_prelude::inject_if_used(
        resolved,
        false,
        false,
        &mut prelude_inventory,
    );
    let resolved = elephc::sysv_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::fileinfo_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::ftp_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::readline_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let pack_used = elephc::pack_prelude::program_uses_pack(&resolved);
    let resolved = elephc::pack_prelude::inject_if_used(resolved, pack_used);
    let locale_used = elephc::locale_prelude::program_uses_locale(&resolved);
    let resolved = elephc::locale_prelude::inject_if_used(resolved, locale_used, target().platform);
    let resolved = elephc::tokenizer_prelude::inject_if_used_with_web(resolved, false, 8_388_608, false, &mut prelude_inventory);
    let resolved = elephc::pcre_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::testing_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::tidy_prelude::inject_if_used(
        resolved,
        false,
        "",
        "",
        false,
        &mut prelude_inventory,
    );
    let resolved = elephc::name_resolver::resolve(resolved).expect("name resolve failed");
    let resolved =
        elephc::autoload::run(resolved, &dir, &autoload_registry).expect("autoload failed");
    let resolved = elephc::dom_html_prelude::inject_after_autoload(resolved, &mut prelude_inventory)
        .expect("autoload DOM prelude injection failed");
    let resolved = elephc::dom_modern_prelude::inject_if_used(
        resolved,
        elephc::php_version::PhpVersion::default(),
        false,
        &mut prelude_inventory,
    );
    // Mirrors `pipeline::compile`: the object-cast prelude is injected AFTER autoloading, so a
    // `(object)` cast that only appears in an autoloaded class file is still detected.
    let resolved = elephc::testing_prelude::inject_after_autoload(resolved, &mut prelude_inventory)
        .expect("testing prelude post-autoload injection failed");
    let resolved = elephc::object_cast_prelude::inject_if_used(resolved, &mut prelude_inventory)
        .expect("object-cast prelude injection failed");
    // Mirrors `pipeline::compile`: desugar `func_num_args`/`func_get_args`/`func_get_arg`
    // into a hidden variadic parameter plus plain PHP before the optimizer and the checker.
    let resolved = elephc::func_args::desugar(resolved).expect("func_args desugar failed");
    let resolved = elephc::lazy_static_defaults::apply(resolved);
    // Mirrors `pipeline::compile`: guard the direct `assert()` calls with `zend.assertions`.
    let resolved = elephc::assertions::apply(resolved);
    let resolved = elephc::optimize::fold_constants(resolved);
    let error = match elephc::types::check_with_target(&resolved, target()) {
        Ok(_) => panic!("source unexpectedly passed type checking"),
        Err(error) => error.to_string(),
    };

    let _ = fs::remove_dir_all(&dir);
    error
}

// Compiles a multi-file PHP project (using library directly, not CLI) where the
// main entry point is `main_file`. Writes all files to an isolated temp directory,
// runs the full pipeline, links, and asserts the binary exits successfully.
// Returns stdout and cleans up.
/// Provides the Compile and run files helper used by the projects module.
pub(crate) fn compile_and_run_files(files: &[(&str, &str)], main_file: &str) -> String {
    compile_and_run_files_with_defines(files, main_file, &[])
}

/// Compiles a multi-file fixture once and checks every requested argument vector.
pub(crate) fn compile_and_run_files_per_argv(
    files: &[(&str, &str)],
    main_file: &str,
    argvs: &[&[&str]],
) -> Vec<String> {
    compile_and_run_files_with_defines_per_argv(files, main_file, &[], argvs)
}

// Compiles a multi-file PHP project and runs the binary, asserting it fails at runtime.
// Builds the full pipeline (lexer, parser, resolver, optimizer, type checker, codegen),
// links with the runtime, and captures stderr from the failed process.
// Used for error/regression fixtures that verify runtime failures (e.g., type mismatches,
// missing properties, undefined behavior that only surfaces at execution time).
/// Provides the Compile and run files expect failure helper used by the projects module.
pub(crate) fn compile_and_run_files_expect_failure(
    files: &[(&str, &str)],
    main_file: &str,
) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    for (path, content) in files {
        let full_path = dir.join(path);
        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full_path, content).unwrap();
    }

    let php_path = dir.join(main_file);
    let source = fs::read_to_string(&php_path).unwrap();
    let base_dir = php_path.parent().unwrap();
    elephc::span::Span::register_source_path(0, php_path.display().to_string());

    let tokens = elephc::lexer::tokenize(&source).expect("tokenize failed");
    let ast = elephc::parser::parse(&tokens).expect("parse failed");
    let ast = elephc::magic_constants::substitute_file_and_scope_constants(ast, &php_path);
    let define_set = HashSet::default();
    let ast = elephc::conditional::apply(ast, &define_set);
    let ast = elephc::goto_lowering::lower_program(ast, &php_path.display().to_string())
        .expect("goto lowering failed");
    let (resolved, included_files, included_sources) = elephc::resolver::resolve_collecting_includes_with_defines_and_sources(
        ast, base_dir, &define_set,
    ).expect("resolve failed");
    let resolved = elephc::autoload::collect_aliases(resolved).expect("alias collection failed");
    // Mirrors `pipeline::compile`: declaration preludes are injected after include
    // resolution and before name resolution, so a multi-file fixture can construct
    // `Random\Engine\*` exactly like a normally compiled program.
    let mut prelude_inventory = elephc::optimize::reachability::PreludeInventory::new();
    let resolved = elephc::filter_prelude::inject_if_used_with_ini_for_sapi(
        resolved,
        &[],
        false,
        &mut prelude_inventory,
    );
    let resolved = elephc::random_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::name_resolver::resolve(resolved).expect("name resolve failed");
    // Mirrors `pipeline::compile`: desugar `func_num_args`/`func_get_args`/`func_get_arg`
    // into a hidden variadic parameter plus plain PHP before the optimizer and the checker.
    let resolved = elephc::func_args::desugar(resolved).expect("func_args desugar failed");
    let resolved = elephc::lazy_static_defaults::apply(resolved);
    // Mirrors `pipeline::compile`: guard the direct `assert()` calls with `zend.assertions`.
    let resolved = elephc::assertions::apply(resolved);
    let resolved = elephc::optimize::fold_constants(resolved);
    let check_result =
        elephc::types::check_with_target(&resolved, target()).expect("type check failed");
    // Mirrors `pipeline::compile`: runtime scalar-parameter guard sites stay observable to
    // every post-typecheck phase.
    let scalar_guard_sites =
        elephc::optimize::install_scalar_guard_arg_sites(check_result.scalar_guard_arg_sites.clone());
    let optimized =
        elephc::optimize::propagate_constants(resolved, check_result.mixed_storage_local_names(), check_result.buffer_read_sites.clone());
    let optimized = elephc::optimize::prune_constant_control_flow(
        optimized,
        check_result.local_binding_decision_spans(),
    );
    let optimized = elephc::optimize::normalize_control_flow(
        optimized,
        check_result.local_binding_decision_spans(),
    );
    let optimized = elephc::optimize::eliminate_dead_code(
        optimized,
        check_result.local_binding_decision_spans(),
        check_result.branch_boxed_store_sites.clone(),
    );
    drop(scalar_guard_sites);
    let requires_elephc_tls = check_result
        .required_libraries
        .iter()
        .any(|lib| lib == "elephc_tls");
    let (user_asm, runtime_asm, runtime_features) = generate_project_asm(
        &optimized,
        &check_result,
        &php_path,
        &included_files,
        8_388_608,
        false,
        false,
        requires_elephc_tls,
        ProjectSourceInputs { source: &source, included: included_sources, autoload: Default::default(), autoloaded_files: Vec::new() },
    );
    let required_libraries =
        link_requirements_for_runtime_features(&check_result, runtime_features);

    let elephc_err = assemble_and_run_expect_failure(
        &user_asm,
        &runtime_obj_for_asm(&runtime_asm),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    let _ = fs::remove_dir_all(&dir);
    elephc_err
}

// Compiles a multi-file PHP project with user-supplied conditional defines.
// Writes all files to an isolated temp directory, builds the autoload registry,
// resolves includes, and runs the full pipeline. Returns stdout from the binary.
/// Provides the Compile and run files with defines helper used by the projects module.
pub(crate) fn compile_and_run_files_with_defines(
    files: &[(&str, &str)],
    main_file: &str,
    defines: &[&str],
) -> String {
    compile_and_run_files_with_defines_per_argv(files, main_file, defines, &[&[]]).remove(0)
}

/// Shares project resolution and linking between ordinary and multi-run fixture helpers.
fn compile_and_run_files_with_defines_per_argv(
    files: &[(&str, &str)],
    main_file: &str,
    defines: &[&str],
    argvs: &[&[&str]],
) -> Vec<String> {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    for (path, content) in files {
        let full_path = dir.join(path);
        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full_path, content).unwrap();
    }

    let php_path = dir.join(main_file);
    let source = fs::read_to_string(&php_path).unwrap();
    let base_dir = php_path.parent().unwrap();
    elephc::span::Span::register_source_path(0, php_path.display().to_string());

    let tokens = elephc::lexer::tokenize(&source).expect("tokenize failed");
    let ast = elephc::parser::parse(&tokens).expect("parse failed");
    let ast = elephc::magic_constants::substitute_file_and_scope_constants(ast, &php_path);
    let define_set: HashSet<String> = defines.iter().map(|define| (*define).to_string()).collect();
    let ast = elephc::conditional::apply(ast, &define_set);
    let ast = elephc::goto_lowering::lower_program(ast, &php_path.display().to_string())
        .expect("goto lowering failed");
    let (autoload_registry, ast) = elephc::autoload::Registry::build(base_dir, ast);
    elephc::codegen::set_autoload_rule_count(autoload_registry.rule_count());
    let (resolved, included_files, included_sources) = elephc::resolver::resolve_collecting_includes_with_defines_and_sources(
        ast, base_dir, &define_set,
    ).expect("resolve failed");
    let resolved = elephc::autoload::collect_aliases(resolved).expect("alias collection failed");
    // Mirrors `pipeline::compile`: declaration preludes are injected after include
    // resolution and before name resolution, so a multi-file fixture can construct
    // `Random\Engine\*` exactly like a normally compiled program.
    let mut prelude_inventory = elephc::optimize::reachability::PreludeInventory::new();
    let resolved = elephc::filter_prelude::inject_if_used_with_ini_for_sapi(
        resolved,
        &[],
        false,
        &mut prelude_inventory,
    );
    let resolved = elephc::random_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::name_resolver::resolve(resolved).expect("name resolve failed");
    // Mirrors `pipeline::compile`: the entry file's own interfaces get their activation event
    // here and nowhere else. Without it every entry interface stayed inactive, so a class the
    // interpreter declared at run time could not implement one (`interface_unavailable`).
    let resolved = elephc::autoload::activate_entry_interface_declarations(
        resolved,
        &php_path.canonicalize().unwrap_or_else(|_| php_path.clone()),
    );
    let (resolved, autoloaded_files, autoload_sources) =
        elephc::autoload::run_collecting_included_with_defines_and_sources(
            resolved, base_dir, &autoload_registry, &define_set,
        ).expect("autoload failed");
    // Mirrors `pipeline::compile`: the object-cast prelude is injected AFTER autoloading, so a
    // `(object)` cast that only appears in an autoloaded class file is still detected.
    // Mirrors `pipeline::compile`: an autoloaded class is usually the first to name `DOMDocument`.
    let resolved = elephc::dom_html_prelude::inject_after_autoload(resolved, &mut prelude_inventory)
        .expect("autoload DOM prelude injection failed");
    let resolved = elephc::dom_modern_prelude::inject_if_used(
        resolved,
        elephc::php_version::PhpVersion::default(),
        false,
        &mut prelude_inventory,
    );
    let resolved = elephc::testing_prelude::inject_after_autoload(resolved, &mut prelude_inventory)
        .expect("testing prelude post-autoload injection failed");
    // Mirrors `pipeline::compile`'s compat-preludes phase: a hash context used only by an
    // autoloaded class receives the hash prelude after autoloading.
    let resolved = elephc::hash_prelude::inject_late_if_used(resolved, &mut prelude_inventory);
    // Likewise a random call (`random_bytes()`, `Random\Randomizer`) only an autoloaded or
    // included file makes.
    let resolved = elephc::random_prelude::inject_late_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::object_cast_prelude::inject_if_used(resolved, &mut prelude_inventory)
        .expect("object-cast prelude injection failed");
    // Mirrors `pipeline::compile`: desugar `func_num_args`/`func_get_args`/`func_get_arg`
    // into a hidden variadic parameter plus plain PHP before the optimizer and the checker.
    let resolved = elephc::func_args::desugar(resolved).expect("func_args desugar failed");
    let resolved = elephc::lazy_static_defaults::apply(resolved);
    // Mirrors `pipeline::compile`: guard the direct `assert()` calls with `zend.assertions`.
    let resolved = elephc::assertions::apply(resolved);
    let resolved = elephc::optimize::fold_constants_for_target(resolved, target());
    // Mirrors `pipeline::compile`'s `conditional-functions` phase: a function declared inside
    // `if (!function_exists(...))` binds when the statement runs, through a variant group.
    // Without it the harness compiled such a declaration as absent, and a program the CLI
    // runs failed here with "Call to undefined function".
    let resolved =
        elephc::conditional_functions::bind_conditional_declarations(resolved, target());
    let resolved = elephc::conditional_classes::hoist_unique_conditional_class_likes(
        resolved,
        &php_path.canonicalize().unwrap_or_else(|_| php_path.clone()),
    );
    // Mirrors `pipeline::compile`: `$class::$property` through a run-time class is resolved here.
    let resolved = elephc::dynamic_static_props::rewrite(resolved);
    // ALSO mirrors `pipeline::compile`, and it has to. `Registry::build` above CONSUMED every
    // `spl_autoload_register` call it could collect and stripped it from the AST, so the checker
    // cannot rediscover that this program registers a loader — the pipeline hands the answer in,
    // and a harness that did not would type-check a different program than the one that ships.
    let check_result = elephc::types::check_with_target_and_options(
        &resolved,
        target(),
        elephc::types::CheckOptions {
            registers_autoloader: autoload_registry.rule_count() > 0,
            ..Default::default()
        },
        &elephc::generics::GenericContext::default(),
    )
    .expect("type check failed");
    // Mirrors `pipeline::compile`: runtime scalar-parameter guard sites stay observable to
    // every post-typecheck phase.
    let scalar_guard_sites =
        elephc::optimize::install_scalar_guard_arg_sites(check_result.scalar_guard_arg_sites.clone());
    let optimized =
        elephc::optimize::propagate_constants(resolved, check_result.mixed_storage_local_names(), check_result.buffer_read_sites.clone());
    let optimized = elephc::optimize::prune_constant_control_flow(
        optimized,
        check_result.local_binding_decision_spans(),
    );
    let optimized = elephc::optimize::normalize_control_flow(
        optimized,
        check_result.local_binding_decision_spans(),
    );
    let optimized = elephc::optimize::eliminate_dead_code(
        optimized,
        check_result.local_binding_decision_spans(),
        check_result.branch_boxed_store_sites.clone(),
    );
    drop(scalar_guard_sites);
    let requires_elephc_tls = check_result
        .required_libraries
        .iter()
        .any(|lib| lib == "elephc_tls");
    let (user_asm, runtime_asm, runtime_features) = generate_project_asm(
        &optimized,
        &check_result,
        &php_path,
        &included_files,
        8_388_608,
        false,
        false,
        requires_elephc_tls,
        ProjectSourceInputs {
            source: &source,
            included: included_sources,
            autoload: autoload_sources,
            autoloaded_files,
        },
    );
    let required_libraries =
        link_requirements_for_runtime_features(&check_result, runtime_features);
    // user assembly is already platform-correct (emitters handle platform at emit time)

    let outputs = assemble_and_run_capture_per_argv(
        &user_asm,
        &runtime_obj_for_asm(&runtime_asm),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
        argvs,
    );
    let _ = fs::remove_dir_all(&dir);
    outputs.into_iter().zip(argvs).map(|(output, args)| {
        assert!(
            output.success,
            "project binary failed for {args:?}\nstatus: {}\nstdout: {}\nstderr: {}",
            output.status, output.stdout, output.stderr,
        );
        output.stdout
    }).collect()
}

/// Multi-file failures preserve the arguments, exit status and both output streams.
#[test]
fn test_multifile_failure_reports_status_stdout_stderr_and_argv() {
    let failure = std::panic::catch_unwind(|| {
        compile_and_run_files_per_argv(
            &[("main.php", "<?php echo 'before failure'; fwrite(STDERR, 'failure detail'); exit(7);")],
            "main.php",
            &[&["diagnostic-argument"]],
        );
    }).expect_err("the fixture must fail with exit status 7");
    let message = failure.downcast_ref::<String>().expect("expected an assertion message");
    for detail in [
        "[\"diagnostic-argument\"]",
        "status: exit status: 7",
        "stdout: before failure",
        "stderr: failure detail",
    ] {
        assert!(message.contains(detail), "missing {detail:?} in {message}");
    }
}

// Returns true if compilation of a multi-file PHP project fails (type-check or earlier).
// Writes all files to an isolated temp directory. Runs the full pipeline up to type checking;
// does not assemble or link. Used for negative test fixtures.
/// Provides the Compile files fails helper used by the projects module.
pub(crate) fn compile_files_fails(files: &[(&str, &str)], main_file: &str) -> bool {
    compile_files_fails_with_defines(files, main_file, &[])
}

// Compiles a multi-file PHP project only as far as type checking and returns the diagnostic it
// reported, or `None` when it type-checks. Lets a negative fixture assert WHICH error it got
// instead of merely that something failed.
/// Provides the Compile files error message helper used by the projects module.
pub(crate) fn compile_files_error_message(
    files: &[(&str, &str)],
    main_file: &str,
) -> Option<String> {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    for (path, content) in files {
        let full_path = dir.join(path);
        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full_path, content).unwrap();
    }

    let php_path = dir.join(main_file);
    let source = fs::read_to_string(&php_path).unwrap();
    let base_dir = php_path.parent().unwrap();
    elephc::span::Span::register_source_path(0, php_path.display().to_string());

    let result = (|| -> Result<(), String> {
        let tokens = elephc::lexer::tokenize(&source).map_err(|e| e.message.clone())?;
        let ast = elephc::parser::parse(&tokens).map_err(|e| e.message.clone())?;
        let ast = elephc::magic_constants::substitute_file_and_scope_constants(ast, &php_path);
        let resolved =
            elephc::resolver::resolve(ast, base_dir).map_err(|e| e.message.clone())?;
        let resolved = elephc::autoload::collect_aliases(resolved).expect("alias collection failed");
        let resolved = elephc::name_resolver::resolve(resolved).map_err(|e| e.message.clone())?;
        let resolved = elephc::func_args::desugar(resolved).map_err(|e| e.message.clone())?;
        let resolved = elephc::lazy_static_defaults::apply(resolved);
        // Mirrors `pipeline::compile`: guard the direct `assert()` calls with `zend.assertions`.
        let resolved = elephc::assertions::apply(resolved);
        let resolved = elephc::optimize::fold_constants(resolved);
        elephc::types::check_with_target(&resolved, target()).map_err(|e| e.message.clone())?;
        Ok(())
    })();

    let _ = fs::remove_dir_all(&dir);
    result.err()
}

// Type-checks a multi-file PHP project and returns its WARNING messages, or the error message
// when the check fails. Runs the pipeline as far as type checking only; does not assemble or link.
// Lets a multi-file fixture assert which diagnostics a shape produces, which the stdout-only
// runners cannot show.
/// Provides the Check files diagnostics helper used by the projects module.
pub(crate) fn check_files_diagnostics(
    files: &[(&str, &str)],
    main_file: &str,
    strict_locals: bool,
) -> Result<Vec<String>, String> {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    for (path, content) in files {
        let full_path = dir.join(path);
        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full_path, content).unwrap();
    }

    let php_path = dir.join(main_file);
    let source = fs::read_to_string(&php_path).unwrap();
    let base_dir = php_path.parent().unwrap();
    elephc::span::Span::register_source_path(0, php_path.display().to_string());

    let result = (|| -> Result<Vec<String>, String> {
        let tokens = elephc::lexer::tokenize(&source).map_err(|e| e.message.clone())?;
        let ast = elephc::parser::parse(&tokens).map_err(|e| e.message.clone())?;
        let ast = elephc::magic_constants::substitute_file_and_scope_constants(ast, &php_path);
        let resolved = elephc::resolver::resolve(ast, base_dir).map_err(|e| e.message.clone())?;
        let resolved = elephc::autoload::collect_aliases(resolved).expect("alias collection failed");
        let resolved = elephc::name_resolver::resolve(resolved).map_err(|e| e.message.clone())?;
        let resolved = elephc::func_args::desugar(resolved).map_err(|e| e.message.clone())?;
        let resolved = elephc::lazy_static_defaults::apply(resolved);
        // Mirrors `pipeline::compile`: guard the direct `assert()` calls with `zend.assertions`.
        let resolved = elephc::assertions::apply(resolved);
        let resolved = elephc::optimize::fold_constants(resolved);
        // No generic instantiation runs on this path, so the checker has nothing to answer and
        // no templates to infer from: the fixture compiles the program as written.
        let check_result = elephc::types::check_with_target_and_options(
            &resolved,
            target(),
            // `..Default::default()` rather than naming every field: this helper reports WARNINGS
            // and runs no autoload registry, so `registers_autoloader` is correctly false here,
            // and a future option must not break this build merely by existing.
            elephc::types::CheckOptions {
                strict_locals,
                lint: true,
                ..Default::default()
            },
            &elephc::generics::GenericContext::default(),
        )
        .map_err(|e| e.message.clone())?;
        Ok(check_result
            .warnings
            .iter()
            .map(|warning| warning.message.clone())
            .collect())
    })();

    let _ = fs::remove_dir_all(&dir);
    result
}

// Attempts compilation of a multi-file PHP project with conditional defines.
// Returns true if the type-check pass fails. Does not assemble or link.
// Used for negative test fixtures that require specific defines to trigger the failure.
/// Provides the Compile files fails with defines helper used by the projects module.
pub(crate) fn compile_files_fails_with_defines(
    files: &[(&str, &str)],
    main_file: &str,
    defines: &[&str],
) -> bool {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    for (path, content) in files {
        let full_path = dir.join(path);
        if let Some(parent) = full_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&full_path, content).unwrap();
    }

    let php_path = dir.join(main_file);
    let source = fs::read_to_string(&php_path).unwrap();
    let base_dir = php_path.parent().unwrap();
    elephc::span::Span::register_source_path(0, php_path.display().to_string());

    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let tokens = elephc::lexer::tokenize(&source)?;
        let ast = elephc::parser::parse(&tokens)?;
        let ast = elephc::magic_constants::substitute_file_and_scope_constants(ast, &php_path);
        let define_set: HashSet<String> =
            defines.iter().map(|define| (*define).to_string()).collect();
        let ast = elephc::conditional::apply(ast, &define_set);
        let ast =
            elephc::goto_lowering::lower_program(ast, &php_path.display().to_string())?;
        let resolved = elephc::resolver::resolve(ast, base_dir)?;
        let resolved = elephc::autoload::collect_aliases(resolved).expect("alias collection failed");
        let resolved = elephc::name_resolver::resolve(resolved)?;
        let resolved = elephc::func_args::desugar(resolved)?;
        let resolved = elephc::lazy_static_defaults::apply(resolved);
        // Mirrors `pipeline::compile`: guard the direct `assert()` calls with `zend.assertions`.
        let resolved = elephc::assertions::apply(resolved);
        let resolved = elephc::optimize::fold_constants(resolved);
        elephc::types::check_with_target(&resolved, target())?;
        Ok(())
    })();

    let _ = fs::remove_dir_all(&dir);
    result.is_err()
}

// Compiles a PHP source string, links it, runs it with stdin wired to `stdin_data`,
// and returns stdout. Writes the binary to an isolated temp directory.
// Used for tests that verify runtime behavior with specific input (e.g., read(), fgets).
/// Provides the Compile and run with stdin helper used by the projects module.
pub(crate) fn compile_and_run_with_stdin(source: &str, stdin_data: &str) -> String {
    compile_and_run_with_stdin_mode(source, stdin_data, false).0
}

/// Runs with a regular file on descriptor zero, so stdin seek behavior is exercised too.
pub(crate) fn compile_and_run_with_seekable_stdin(source: &str, stdin_data: &str) -> String {
    compile_and_run_with_stdin_mode(source, stdin_data, true).0
}

/// Runs with a pipe on descriptor zero and returns `(stdout, stderr)`, for diagnostics the
/// runtime writes to stderr.
pub(crate) fn compile_and_run_with_stdin_capture(source: &str, stdin_data: &str) -> (String, String) {
    compile_and_run_with_stdin_mode(source, stdin_data, false)
}

/// Compiles `source`, runs it with `stdin_data` on descriptor zero (a pipe, or a regular file when
/// `seekable`), and returns `(stdout, stderr)`.
fn compile_and_run_with_stdin_mode(source: &str, stdin_data: &str, seekable: bool) -> (String, String) {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let synthetic_main = dir.join("test.php");
    elephc::span::Span::register_source_path(0, synthetic_main.display().to_string());
    let tokens = elephc::lexer::tokenize(source).expect("tokenize failed");
    let ast = elephc::parser::parse(&tokens).expect("parse failed");
    let ast = elephc::magic_constants::substitute_file_and_scope_constants(ast, &synthetic_main);
    let (resolved, included_files, included_sources) = elephc::resolver::resolve_collecting_includes_with_defines_and_sources(
        ast, &dir, &HashSet::default(),
    ).expect("resolve failed");
    let mut prelude_inventory = elephc::optimize::reachability::PreludeInventory::default();
    let resolved = elephc::uri_prelude::inject_if_used_for_version(
        resolved,
        false,
        elephc::php_version::PhpVersion::default(),
        &mut prelude_inventory,
    );
    let resolved = elephc::core_prelude::inject_if_used(
        resolved,
        false,
        false,
        &mut prelude_inventory,
    );
    let resolved = elephc::sysv_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::fileinfo_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::ftp_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::readline_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let pack_used = elephc::pack_prelude::program_uses_pack(&resolved);
    let resolved = elephc::pack_prelude::inject_if_used(resolved, pack_used);
    let locale_used = elephc::locale_prelude::program_uses_locale(&resolved);
    let resolved = elephc::locale_prelude::inject_if_used(resolved, locale_used, target().platform);
    let resolved = elephc::autoload::collect_aliases(resolved).expect("alias collection failed");
    let resolved = elephc::name_resolver::resolve(resolved).expect("name resolve failed");
    // Mirrors `pipeline::compile`: desugar `func_num_args`/`func_get_args`/`func_get_arg`
    // into a hidden variadic parameter plus plain PHP before the optimizer and the checker.
    let resolved = elephc::func_args::desugar(resolved).expect("func_args desugar failed");
    let resolved = elephc::lazy_static_defaults::apply(resolved);
    // Mirrors `pipeline::compile`: guard the direct `assert()` calls with `zend.assertions`.
    let resolved = elephc::assertions::apply(resolved);
    let resolved = elephc::optimize::fold_constants(resolved);
    let check_result =
        elephc::types::check_with_target(&resolved, target()).expect("type check failed");
    // Mirrors `pipeline::compile`: runtime scalar-parameter guard sites stay observable to
    // every post-typecheck phase.
    let scalar_guard_sites =
        elephc::optimize::install_scalar_guard_arg_sites(check_result.scalar_guard_arg_sites.clone());
    let optimized =
        elephc::optimize::propagate_constants(resolved, check_result.mixed_storage_local_names(), check_result.buffer_read_sites.clone());
    let optimized = elephc::optimize::prune_constant_control_flow(
        optimized,
        check_result.local_binding_decision_spans(),
    );
    let optimized = elephc::optimize::normalize_control_flow(
        optimized,
        check_result.local_binding_decision_spans(),
    );
    let optimized = elephc::optimize::eliminate_dead_code(
        optimized,
        check_result.local_binding_decision_spans(),
        check_result.branch_boxed_store_sites.clone(),
    );
    drop(scalar_guard_sites);
    let requires_elephc_tls = check_result
        .required_libraries
        .iter()
        .any(|lib| lib == "elephc_tls");
    let (user_asm, runtime_asm, runtime_features) = generate_project_asm(
        &optimized,
        &check_result,
        &synthetic_main,
        &included_files,
        8_388_608,
        false,
        false,
        requires_elephc_tls,
        ProjectSourceInputs { source, included: included_sources, autoload: Default::default(), autoloaded_files: Vec::new() },
    );
    let required_libraries =
        link_requirements_for_runtime_features(&check_result, runtime_features);
    // user assembly is already platform-correct (emitters handle platform at emit time)

    let asm_path = dir.join("test.s");
    let obj_path = dir.join("test.o");
    let bin_path = dir.join("test");

    fs::write(&asm_path, &user_asm).unwrap();

    let mut as_cmd = Command::new(assembler_cmd());
    if target().platform == Platform::MacOS {
        as_cmd.args(["-arch", target().darwin_arch_name()]);
    }
    as_cmd.arg("-o").arg(&obj_path).arg(&asm_path);
    let as_status = as_cmd.status().expect("failed to run assembler");
    assert!(as_status.success(), "assembler failed");

    link_binary(
        &obj_path,
        &runtime_obj_for_asm(&runtime_asm),
        &bin_path,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    use std::io::Write;
    let bin_cmd = if target().platform == Platform::Linux
        && target().arch == Arch::AArch64
        && cfg!(target_arch = "x86_64")
    {
        "qemu-aarch64-static"
    } else {
        bin_path.to_str().unwrap()
    };
    let mut cmd = if target().platform == Platform::Linux
        && target().arch == Arch::AArch64
        && cfg!(target_arch = "x86_64")
    {
        let mut c = Command::new(bin_cmd);
        c.arg(&bin_path);
        c
    } else {
        Command::new(&bin_path)
    };
    let input = if seekable {
        let path = dir.join("stdin.data");
        fs::write(&path, stdin_data).expect("write stdin fixture");
        std::process::Stdio::from(fs::File::open(path).expect("open stdin fixture"))
    } else {
        std::process::Stdio::piped()
    };
    let mut child = cmd
        .stdin(input)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("failed to spawn binary");

    if let Some(ref mut stdin) = child.stdin {
        stdin.write_all(stdin_data.as_bytes()).unwrap();
    }
    drop(child.stdin.take());

    let output = child.wait_with_output().expect("failed to wait for binary");
    assert!(output.status.success(), "binary exited with error");

    let _ = fs::remove_dir_all(&dir);
    (
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

// Compiles a PHP source string, runs the binary, and returns stdout alongside the
// temp directory path. The directory is preserved after the run so callers can
// inspect written files (e.g., for file I/O fixture verification).
//
// Routes through `compile_source_to_asm_with_options` so it shares the production
// EIR backend (and the full frontend, including the preludes) with `compile_and_run`.
/// Provides the Compile and run in dir helper used by the projects module.
pub(crate) fn compile_and_run_in_dir(source: &str) -> (String, TestDirGuard) {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    // user assembly is already platform-correct (emitters handle platform at emit time)

    let elephc_out = assemble_and_run(
        &user_asm,
        &runtime_obj_for_asm(&runtime_asm),
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );
    // The guard travels to the caller, which is why this helper cannot use the drop-at-return
    // shape the other helpers do: the caller inspects the directory after the call. It now goes
    // away when the CALLER's frame ends, including when an assertion panics first.
    (elephc_out, TestDirGuard::new(dir))
}
