//! Purpose:
//! Compiler fixture helpers for turning inline PHP snippets into assembly or expected compile failures.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Centralizes compile options, define handling, runtime harness injection, and diagnostic capture.

use super::*;
use std::cell::{Cell, RefCell};

// One-shot override that forces the GMP prelude for a PHPT corpus compile.
//
// A corpus fixture may name GMP only inside a serialized payload, where the AST scanner
// cannot see it; php-src loads ext/gmp for every file in the corpus. Each test thread owns
// its own flag and the compile consumes it, so a failing case cannot leak into the next.
thread_local! {
    static FORCE_GMP_PRELUDE: Cell<bool> = const { Cell::new(false) };
    /// Compiler INI overrides for the fixture currently compiling on this thread.
    static TEST_INI_OVERRIDES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    static FORCE_SODIUM_PRELUDE: Cell<bool> = const { Cell::new(false) };
    /// Whether the fixture currently compiling on this thread asked for the interpreter, the
    /// harness's `--with-eval` (`compile_and_run_with_eval`). Never inferred from the source.
    static WITH_EVAL: Cell<bool> = const { Cell::new(false) };
}

/// Clears [`WITH_EVAL`] on every exit path, including a panicking compile.
pub(crate) struct WithEvalGuard;

/// Whether the calling test asked for the interpreter (`with_eval`, `compile_and_run_with_eval`).
pub(crate) fn eval_requested() -> bool {
    WITH_EVAL.with(Cell::get)
}

/// Asks for the interpreter for every compile the calling test makes until the guard drops, the
/// harness's `--with-eval`. A test whose fixtures need it (a computed `eval()`, an eval the
/// compiler cannot lower natively) begins with `let _eval = with_eval();`.
pub(crate) fn with_eval() -> WithEvalGuard {
    WITH_EVAL.with(|flag| flag.set(true));
    WithEvalGuard
}

impl Drop for WithEvalGuard {
    /// Restores the default: no interpreter linked.
    fn drop(&mut self) {
        WITH_EVAL.with(|flag| flag.set(false));
    }
}

/// Compiles and runs a fixture with the interpreter linked, as `elephc build --with-eval` does.
///
/// The explicit opt-in for fixtures whose subject is the interpreter (`eval()` of a computed
/// string, an `eval()` the compiler cannot lower natively). Every other fixture compiles
/// without it and fails when it would need it.
pub(crate) fn compile_and_run_with_eval(source: &str) -> String {
    WITH_EVAL.with(|flag| flag.set(true));
    let _guard = WithEvalGuard;
    compile_and_run(source)
}

/// Like [`compile_and_run_with_eval`], keeping stdout and stderr apart.
pub(crate) fn compile_and_run_capture_with_eval(source: &str) -> ProgramOutput {
    WITH_EVAL.with(|flag| flag.set(true));
    let _guard = WithEvalGuard;
    compile_and_run_capture(source)
}

/// Resets the one-shot GMP override even when the compile panics.
struct ForceGmpGuard;

impl Drop for ForceGmpGuard {
    /// Clears the thread-local override on every exit path.
    fn drop(&mut self) {
        FORCE_GMP_PRELUDE.with(|flag| flag.set(false));
    }
}

/// Removes PHP's ` in <file> on line <n>` suffix and diagnostic framing blank lines.
///
/// Fixtures compile into per-test temporary directories, so exact stderr assertions compare
/// the message text without the volatile path. The leading newline PHP prints before each
/// diagnostic is dropped too, matching assertions written before location framing existed.
pub(crate) fn normalize_diagnostic_text(stderr: &str) -> String {
    // Remove only the trailing ` in FILE on line N` suffix. A blanket " in ... on line"
    // regex would also swallow message text such as mb_split's
    // "mbregex search failure in mbsplit(): ..." because the message itself contains " in ".
    fn strip_location(line: &str) -> &str {
        let Some(on_line) = line.rfind(" on line ") else { return line; };
        let suffix = &line[on_line + " on line ".len()..];
        if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
            return line;
        }
        line[..on_line].rfind(" in ").map_or(line, |in_pos| &line[..in_pos])
    }
    let mut normalized = String::new();
    for line in stderr.lines() {
        let line = strip_location(line).trim_start_matches('\n');
        if line.is_empty() {
            continue;
        }
        normalized.push_str(line);
        normalized.push('\n');
    }
    normalized
}

/// Resets the one-shot sodium override even when the compile panics.
struct ForceSodiumGuard;

impl Drop for ForceSodiumGuard {
    /// Clears the thread-local override on every exit path.
    fn drop(&mut self) {
        FORCE_SODIUM_PRELUDE.with(|flag| flag.set(false));
    }
}

/// Compiles and runs one corpus fixture with ext/sodium guaranteed to be loaded.
pub(crate) fn compile_and_run_capture_merged_with_sodium(source: &str) -> ProgramOutput {
    FORCE_SODIUM_PRELUDE.with(|flag| flag.set(true));
    let _guard = ForceSodiumGuard;
    // php-src's CLI runs the corpus with its default 128 MiB memory_limit; Argon2id's
    // interactive memory limit is 64 MiB and the password-hash tests use it directly.
    compile_and_run_capture_merged_with_heap(source, 128 * 1024 * 1024)
}

/// Compiles and runs one corpus fixture with ext/sodium and compiler INI overrides applied.
pub(crate) fn compile_and_run_capture_merged_with_sodium_and_ini(
    source: &str,
    ini: &[(String, String)],
) -> ProgramOutput {
    TEST_INI_OVERRIDES.with(|slot| *slot.borrow_mut() = ini.to_vec());
    elephc::codegen::set_ini_overrides(ini.to_vec());
    let _guard = IniOverrideGuard;
    compile_and_run_capture_merged_with_sodium(source)
}

/// Compiles and runs one corpus fixture with ext/gmp guaranteed to be loaded.
pub(crate) fn compile_and_run_capture_merged_with_gmp(source: &str) -> ProgramOutput {
    FORCE_GMP_PRELUDE.with(|flag| flag.set(true));
    let _guard = ForceGmpGuard;
    // php-src's CLI runs the corpus with its default 128 MiB memory_limit; the decimal
    // transport needs that headroom for `1000!` even though live values stay tiny.
    compile_and_run_capture_merged_with_heap(source, 128 * 1024 * 1024)
}


/// Returns true when codegen fixtures are compiling through the EIR backend.
pub(crate) fn codegen_fixture_uses_ir_backend() -> bool {
    true
}

// Variant of `compile_source_to_asm_with_defines` that uses an empty define set.
// Runs the full pipeline (tokenize → parse → resolve → type check → optimize → codegen)
// and returns user assembly, runtime assembly, and required libraries for linking.
/// Provides the Compile source to asm with options helper used by the compiler module.
pub(crate) fn compile_source_to_asm_with_options(
    source: &str,
    dir: &Path,
    heap_size: usize,
    gc_stats: bool,
    heap_debug: bool,
) -> (String, String, TestLinkRequirements) {
    compile_source_to_asm_with_counters(source, dir, heap_size, gc_stats, false, heap_debug)
}

/// Compiles a native ABI fixture with declaration callbacks and their matching runtime enabled.
pub(crate) fn compile_source_to_asm_with_native_reference_validation(
    source: &str,
    dir: &Path,
    heap_size: usize,
    heap_debug: bool,
) -> (String, String, TestLinkRequirements) {
    let (user, runtime, requirements) = try_compile_source_to_asm_with_capabilities(
        source, dir, &HashSet::default(), heap_size, false, false, heap_debug,
        default_null_repr(), false, true, elephc::php_version::PhpVersion::default(),
    );
    (user.expect("native-validation fixture codegen failed"), runtime, requirements)
}

/// Like `compile_source_to_asm_with_options`, with the `--counters` exit dump enabled.
pub(crate) fn compile_source_to_asm_with_counters(
    source: &str,
    dir: &Path,
    heap_size: usize,
    gc_stats: bool,
    counters: bool,
    heap_debug: bool,
) -> (String, String, TestLinkRequirements) {
    compile_source_to_asm_with_options_and_regex(
        source,
        dir,
        heap_size,
        gc_stats,
        counters,
        heap_debug,
        false,
    )
}

/// Compiles one fixture while optionally mirroring the CLI's explicit `--with-regex` capability.
fn compile_source_to_asm_with_options_and_regex(
    source: &str,
    dir: &Path,
    heap_size: usize,
    gc_stats: bool,
    counters: bool,
    heap_debug: bool,
    with_regex: bool,
) -> (String, String, TestLinkRequirements) {
    compile_source_to_asm_with_defines_repr_regex_and_php_version(
        source,
        dir,
        &HashSet::default(),
        heap_size,
        gc_stats,
        counters,
        heap_debug,
        default_null_repr(),
        with_regex,
        elephc::php_version::PhpVersion::default(),
    )
}

// Runs the full compiler pipeline with user-supplied conditional defines.
// Substitutes magic constants (`__FILE__`, `__DIR__`, etc.), applies `ifdef` conditionals,
// builds the autoload registry, resolves includes, runs name resolution, optimizes,
// type-checks, and generates ARM64/x86_64 assembly for the current target.
// Returns user assembly, runtime assembly, and library names required for linking.
/// Provides the Compile source to asm with defines helper used by the compiler module.
/// Uses the environment-selected null representation (`ELEPHC_NULL_REPR`).
pub(crate) fn compile_source_to_asm_with_defines(
    source: &str,
    dir: &Path,
    defines: &HashSet<String>,
    heap_size: usize,
    gc_stats: bool,
    heap_debug: bool,
) -> (String, String, TestLinkRequirements) {
    compile_source_to_asm_with_defines_repr(
        source,
        dir,
        defines,
        heap_size,
        gc_stats,
        heap_debug,
        default_null_repr(),
    )
}

/// Returns the null representation selected for this test process: `ELEPHC_NULL_REPR` can
/// force either mode; without it the compiler default (tagged) applies.
pub(crate) fn default_null_repr() -> elephc::codegen::NullRepr {
    match std::env::var("ELEPHC_NULL_REPR").as_deref() {
        Ok("tagged") => elephc::codegen::NullRepr::Tagged,
        Ok("sentinel") => elephc::codegen::NullRepr::Sentinel,
        _ => elephc::codegen::NullRepr::default(),
    }
}

/// Full compile-to-assembly pipeline with an explicit null representation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_source_to_asm_with_defines_repr(
    source: &str,
    dir: &Path,
    defines: &HashSet<String>,
    heap_size: usize,
    gc_stats: bool,
    heap_debug: bool,
    null_repr: elephc::codegen::NullRepr,
) -> (String, String, TestLinkRequirements) {
    compile_source_to_asm_with_defines_repr_regex_and_php_version(
        source,
        dir,
        defines,
        heap_size,
        gc_stats,
        false,
        heap_debug,
        null_repr,
        false,
        elephc::php_version::PhpVersion::default(),
    )
}

/// Runs the full fixture pipeline for an explicit PHP compatibility version.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_source_to_asm_with_defines_repr_and_php_version(
    source: &str,
    dir: &Path,
    defines: &HashSet<String>,
    heap_size: usize,
    gc_stats: bool,
    heap_debug: bool,
    null_repr: elephc::codegen::NullRepr,
    php_version: elephc::php_version::PhpVersion,
) -> (String, String, TestLinkRequirements) {
    compile_source_to_asm_with_defines_repr_regex_and_php_version(
        source,
        dir,
        defines,
        heap_size,
        gc_stats,
        false,
        heap_debug,
        null_repr,
        false,
        php_version,
    )
}

/// Runs the full fixture pipeline with explicit regex and PHP-version settings.
#[allow(clippy::too_many_arguments)]
fn compile_source_to_asm_with_defines_repr_regex_and_php_version(
    source: &str,
    dir: &Path,
    defines: &HashSet<String>,
    heap_size: usize,
    gc_stats: bool,
    counters: bool,
    heap_debug: bool,
    null_repr: elephc::codegen::NullRepr,
    with_regex: bool,
    php_version: elephc::php_version::PhpVersion,
) -> (String, String, TestLinkRequirements) {
    let (user_asm, runtime_asm, link_requirements) = try_compile_source_to_asm_with_defines_repr(
        source,
        dir,
        defines,
        heap_size,
        gc_stats,
        counters,
        heap_debug,
        null_repr,
        with_regex,
        php_version,
    );
    (
        user_asm.expect("EIR backend codegen failed for codegen fixture"),
        runtime_asm,
        link_requirements,
    )
}

/// Compiles a snippet and returns the EIR backend's diagnostic text, asserting that the
/// backend refused the program.
///
/// Backend refusals (`unsupported EIR backend feature: …`) are raised after type checking,
/// so `tests/error_tests.rs` — which stops at the checker — cannot observe them. Use this
/// for shapes elephc deliberately declines to compile.
pub(crate) fn compile_source_expect_backend_error(source: &str) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());
    // The refusal belongs to the interpreter-linked build: a build without the interpreter compiles the same shape
    // to a runtime Error (`lower_unset_builtin`), so the default no-interpreter pass would never
    // observe it.
    let (user_asm, _runtime_asm, _link_requirements) = try_compile_source_to_asm_with_defines_repr_inner(
        source,
        &dir,
        &HashSet::default(),
        8_388_608,
        false,
        false,
        false,
        default_null_repr(),
        false,
        false,
        elephc::php_version::PhpVersion::default(),
        false,
    );
    match user_asm {
        Ok(_) => panic!("expected the EIR backend to reject this program, but it compiled"),
        Err(error) => error.to_string(),
    }
}

/// Runs the codegen-fixture pipeline and hands back the backend's `Result` instead of
/// unwrapping it, so callers can assert on either outcome.
///
/// The run happens inside `with_compiler_stack` because this function IS the embedder: it
/// drives the crate's phases by hand the way an external consumer would, off a libtest worker
/// thread whose stack is whatever `RUST_MIN_STACK` says.
///
/// Each PHASE carries its own budget, so this wrapper is not what makes the phases survive
/// `MAX_COMPILER_NESTING`; `tests/embedder_stack_tests.rs` proves that separately by calling
/// them one at a time on a 256 KiB thread. What it covers is everything a driver does BETWEEN
/// the phases with an AST that deep -- moving it, cloning it, dropping it -- which recurses
/// through derived `Clone` and `Drop` code no guard can be put inside. Removing this wrapper
/// aborts the 1024-level fixture in `ExprKind::clone` (issue #686).
#[allow(clippy::too_many_arguments)]
fn try_compile_source_to_asm_with_defines_repr(
    source: &str,
    dir: &Path,
    defines: &HashSet<String>,
    heap_size: usize,
    gc_stats: bool,
    counters: bool,
    heap_debug: bool,
    null_repr: elephc::codegen::NullRepr,
    with_regex: bool,
    php_version: elephc::php_version::PhpVersion,
) -> (
    std::result::Result<String, elephc::codegen::CodegenIrError>,
    String,
    TestLinkRequirements,
) {
    try_compile_source_to_asm_with_capabilities(
        source, dir, defines, heap_size, gc_stats, counters, heap_debug,
        null_repr, with_regex, false, php_version,
    )
}

/// Keeps explicitly selected fixture capabilities inside the same compiler stack budget.
#[allow(clippy::too_many_arguments)]
fn try_compile_source_to_asm_with_capabilities(
    source: &str,
    dir: &Path,
    defines: &HashSet<String>,
    heap_size: usize,
    gc_stats: bool,
    counters: bool,
    heap_debug: bool,
    null_repr: elephc::codegen::NullRepr,
    with_regex: bool,
    with_native_reference_validation: bool,
    php_version: elephc::php_version::PhpVersion,
) -> (
    std::result::Result<String, elephc::codegen::CodegenIrError>,
    String,
    TestLinkRequirements,
) {
    elephc::compiler_stack::with_compiler_stack(|| {
        // Mirrors the CLI: the program is compiled without an interpreter unless the fixture asked
        // for it (`compile_and_run_with_eval`, the harness's `--with-eval`). Any reason the
        // lowered module still needs the interpreter for
        // (`ir_lower::no_interpreter_bridge_reasons`, a computed eval) fails the fixture.
        try_compile_source_to_asm_with_defines_repr_inner(
            source,
            dir,
            defines,
            heap_size,
            gc_stats,
            counters,
            heap_debug,
            null_repr,
            with_regex,
            with_native_reference_validation,
            php_version,
            !WITH_EVAL.with(Cell::get),
        )
    })
}

/// The pipeline behind the stack budget of `try_compile_source_to_asm_with_defines_repr`.
#[allow(clippy::too_many_arguments)]
fn try_compile_source_to_asm_with_defines_repr_inner(
    source: &str,
    dir: &Path,
    defines: &HashSet<String>,
    heap_size: usize,
    gc_stats: bool,
    counters: bool,
    heap_debug: bool,
    null_repr: elephc::codegen::NullRepr,
    with_regex: bool,
    with_native_reference_validation: bool,
    php_version: elephc::php_version::PhpVersion,
    no_interpreter: bool,
) -> (
    std::result::Result<String, elephc::codegen::CodegenIrError>,
    String,
    TestLinkRequirements,
) {
    elephc::codegen::set_null_repr(null_repr);
    elephc::no_interpreter::set_enabled(no_interpreter);
    let frontend_phase = fixture_phase_timing("frontend");
    elephc::codegen::set_compile_profile(php_version, false);
    let synthetic_main = dir.join("test.php");
    // Mirrors `pipeline::compile`: the entry file uses source ID 0. Registering it makes the
    // harness cover published diagnostic files (and their canonicalization) for main-file call
    // sites, which otherwise fall back to `_script_source_file`.
    elephc::span::Span::register_source_path(0, synthetic_main.display().to_string());
    let tokens = elephc::lexer::tokenize(source).expect("tokenize failed");
    let ast = elephc::parser::parse(&tokens).expect("parse failed");
    // `__FILE__` must name a readable file: some fixtures (the GMP division tests)
    // open it with fopen() to obtain a real resource handle. The CLI pipeline always
    // has the source on disk; the in-process fixture pipeline must mirror that.
    fs::write(&synthetic_main, source).expect("write fixture source");
    let ast = elephc::magic_constants::substitute_file_and_scope_constants(ast, &synthetic_main);
    // Mirrors `source::finalize_physical_program`: generic doc-comment annotations are applied
    // per physical file, between the magic constants and the conditional pass. Skipping it here
    // let a `@template` fixture compile as ordinary untyped PHP and still print the right
    // values, so the surface looked tested while nothing exercised it.
    let ast = elephc::docblock::apply(ast, source);
    let ast = elephc::conditional::apply(ast, defines);
    // Also mirrors `source::finalize_physical_program`: `goto` is lowered per physical file,
    // right after conditional compilation and before include resolution.
    let ast = elephc::goto_lowering::lower_program(ast, &synthetic_main.display().to_string())
        .expect("goto lowering failed");
    let (autoload_registry, ast) = elephc::autoload::Registry::build(dir, ast);
    elephc::codegen::set_autoload_rule_count(autoload_registry.rule_count());
    let (resolved, _, included_sources) =
        elephc::resolver::resolve_collecting_includes_with_defines_and_sources(ast, dir, defines)
            .expect("resolve failed");
    let resolved = elephc::autoload::collect_aliases(resolved).expect("alias collection failed");
    let mut prelude_inventory = elephc::optimize::reachability::PreludeInventory::new();
    // Mirror `pipeline::compile`: inject the filter surface FIRST, before PDO/mysqli. Their
    // preludes contain `is_callable()`/`get_class()` introspection; scanning those as user
    // filter usage would retain the filter bridge and every dynamically dispatched class on a
    // PDO-only program. Filter usage is decided from the user AST and its includes.
    let overrides = TEST_INI_OVERRIDES.with(|slot| slot.borrow().clone());
    // Opaque eval can reach every builtin, so the production pipeline injects the whole
    // filter surface for it. That makes unrelated eval fixtures millions of assembly lines
    // and dominates their compile time. The fixture suite only needs the surface when the
    // source or resolved program actually names it; the filter/eval visibility tests do.
    // The eval budgets in `.config/nextest.toml` are calibrated against this fixture-only
    // skip: removing it expands those compiles, so adjust both together.
    let source_lower = source.to_ascii_lowercase();
    // `parse_str()` applies `filter.default` through the filter prelude, so a configured
    // filter setting requires the declarations even when the PHP source never names one.
    let filter_configured = overrides.iter().any(|(name, _)| name.starts_with("filter."));
    let filter_mentioned = filter_configured
        || source_lower.contains("filter_")
        || source_lower.contains("filter\\")
        || elephc::filter_prelude::program_uses_explicit_surface(&resolved);
    let resolved = if filter_mentioned {
        elephc::filter_prelude::inject_if_used_with_ini_and_initializer(
            resolved,
            &overrides,
            false,
            &mut prelude_inventory,
        )
    } else {
        resolved
    };
    // Surface usage is decided BEFORE injection, mirroring `pipeline::compile`:
    // the harness seeds `set_linked_extensions` from the same bits so
    // `extension_loaded('PDO'/'mysqli')` agrees between `compile_and_run` and
    // the CLI. mysqli injects after PDO so the shared `elephc_pdo` externs
    // (merged in idempotently by either) are declared exactly once.
    let pdo_used = elephc::pdo_prelude::program_uses_pdo(&resolved);
    let resolved = elephc::pdo_prelude::inject_if_used_for_version(
        resolved,
        false,
        php_version,
        &mut prelude_inventory,
    );
    let mysqli_used = elephc::mysqli_prelude::program_uses_mysqli(&resolved);
    let resolved = elephc::mysqli_prelude::inject_if_used(
        resolved,
        false,
        php_version,
        &mut prelude_inventory,
    );
    let mut linked_php_surfaces: Vec<String> = Vec::new();
    if pdo_used {
        linked_php_surfaces.push("PDO".to_string());
    }
    if mysqli_used {
        linked_php_surfaces.push("mysqli".to_string());
    }
    elephc::codegen::set_linked_extensions(linked_php_surfaces.clone());
    let resolved = elephc::tz_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::list_id_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::var_export_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved =
        elephc::image_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::hash_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    // Mirrors `pipeline::compile`, which decides XML usage on the program as the user wrote it
    // (`xml_used`) before any DOM or core prelude is injected: the DOM prelude's own `loadXML`
    // would otherwise hide the user's call from the receiver analysis, and `loadXML` would call a
    // SimpleXML loader that was never injected.
    let resolved = elephc::xml_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::uri_prelude::inject_if_used_for_version(
        resolved, false, php_version, &mut prelude_inventory,
    );
    let resolved = elephc::core_prelude::inject_if_used(resolved, false, false, &mut prelude_inventory);
    let resolved = elephc::parse_str_prelude::inject_if_used(
        resolved,
        &overrides,
        &mut prelude_inventory,
    );
    // Mirror `pipeline::compile`: the probe lets an autoloaded class file select the OPcache/INI
    // and version preludes even when the entry program does not name them.
    let autoloaded_preludes = elephc::autoload::prelude_probe::autoloaded_preludes(
        &resolved,
        dir,
        &autoload_registry,
        defines,
    );
    let resolved = if source.contains("ini_get") || source.contains("ini_set") || source.contains("ini_alter") || source.contains("ini_restore") {
        let (resolved, _) = elephc::opcache_prelude::inject_if_used(
            resolved,
            php_version,
            false,
            None,
            &[],
            &overrides,
            None,
            false,
            false,
            &autoloaded_preludes.functions,
            &mut prelude_inventory,
        );
        elephc::version_prelude::inject_if_used(
            resolved, php_version, &autoloaded_preludes.functions, &mut prelude_inventory,
        )
    } else {
        resolved
    };
    let resolved = elephc::bcmath_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let force_gmp = FORCE_GMP_PRELUDE.with(|flag| flag.replace(false));
    let resolved = elephc::gmp_prelude::inject_if_used(resolved, force_gmp, &mut prelude_inventory);
    let force_sodium = FORCE_SODIUM_PRELUDE.with(|flag| flag.get());
    let resolved = elephc::sodium_prelude::inject_if_used(resolved, force_sodium, &mut prelude_inventory);
    let resolved = elephc::password_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::proc_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::random_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::testing_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::parse_ini_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::array_edge_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::array_gradual_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved =
        elephc::dom_modern_prelude::inject_if_used(resolved, php_version, false, &mut prelude_inventory);
    let resolved = elephc::array_ucompare_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::curl_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let ini_overrides = elephc::codegen_support::ini_overrides();
    let tidy_value = |name: &str| {
        ini_overrides
            .iter()
            .rev()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map_or("", |(_, value)| value.as_str())
            .to_string()
    };
    let tidy_default_config = tidy_value("tidy.default_config");
    let tidy_open_basedir = tidy_value("open_basedir");
    let tidy_clean_output = elephc::codegen_support::ini_bool(&tidy_value("tidy.clean_output"));
    let resolved = elephc::tidy_prelude::inject_if_used(
        resolved,
        tidy_clean_output,
        &tidy_default_config,
        &tidy_open_basedir,
        tidy_clean_output,
        &mut prelude_inventory,
    );
    let resolved = elephc::pgsql_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::zip_prelude::inject_if_used(resolved, false, false, &mut prelude_inventory);
    let resolved = elephc::sysv_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::fileinfo_prelude::inject_if_used_for_version(
        resolved, false, php_version, &mut prelude_inventory,
    );
    let resolved = elephc::ftp_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::readline_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let pack_used = elephc::pack_prelude::program_uses_pack(&resolved);
    let resolved = elephc::pack_prelude::inject_if_used(resolved, pack_used);
    let locale_used = elephc::locale_prelude::program_uses_locale(&resolved);
    let resolved = elephc::locale_prelude::inject_if_used(resolved, locale_used, target().platform);
    // Mirrors `pipeline::compile`: Intl declarations call `pack`, so they must be visible
    // before prelude usage scans, and the managed ICU archive is reachable only when the
    // corpus actually uses the bridge.
    let intl_used = elephc::intl::program_uses_intl(&resolved);
    let resolved = elephc::intl::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::ffi_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::tokenizer_prelude::inject_if_used_with_web(resolved, false, heap_size, false, &mut prelude_inventory);
    // Mirrors `pipeline::compile`: DOM after Core, so `WeakReference` is declared once.
    let resolved = elephc::dom_html_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    // Mirrors `pipeline::compile`'s OPcache ini block for non-web binaries: the ini
    // wrappers are pay-for-use prelude functions, and a curl test's in-process compile
    // that references ini_get (the OpenBaseDir guard) needs them injected here — the
    // production pipeline's OPcache stage carries the same block.
    let ini_overrides: Vec<(String, String)> =
        elephc::codegen_support::ini_overrides();
    let resolved = elephc::opcache_prelude::inject_ini_wrappers(
        resolved,
        php_version,
        &ini_overrides,
        &mut prelude_inventory,
    );
    // Mirrors `pipeline::compile`: the version-surface functions (`zend_version`,
    // `php_sapi_name`, `ini_restore`, `uniqid`) are injected before name resolution.
    let resolved = elephc::version_prelude::inject_if_used(
        resolved,
        php_version,
        &elephc::version_prelude::AutoloadedFunctions::default(),
        &mut prelude_inventory,
    );
    // Mirrors `pipeline::compile`'s `session-prelude` phase: the PHP CLI SAPI ships ext/session,
    // so the whole session surface joins every program and reachability prunes what it never
    // names. It is not decoration: the surface calls `unserialize()`, which opens the SPL,
    // DateTime and Reflection gates of the checker, so the CLI always compiles with those builtin
    // classes registered (91 emitted classes for a four-line program) and with the descriptor
    // invokers they bring. A harness without it compiled a smaller world, and programs that pass
    // through the CLI crashed or leaked only here.
    let session_reached_unseen =
        elephc::session_prelude::unseen_source_may_call_sessions(&resolved, &prelude_inventory);
    let resolved = elephc::session_prelude::inject_cli_session_surface(
        resolved,
        false,
        php_version,
        &elephc::codegen_support::ini_overrides(),
        &synthetic_main,
        &mut prelude_inventory,
        false,
    );
    linked_php_surfaces.push("session".to_string());
    // Mirrors `pipeline::compile`'s `version-prelude` phase.
    let resolved = elephc::version_prelude::inject_if_used(
        resolved,
        php_version,
        &autoloaded_preludes.functions,
        &mut prelude_inventory,
    );
    let resolved = elephc::pcre_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::name_resolver::resolve(resolved).expect("name resolve failed");
    // Mirrors `pipeline::compile`: the entry file's own interface declarations travel
    // neither the resolver's include stripping nor the autoload pass, so this is the only
    // place that gives them the activation event `interface_exists()` reads.
    let resolved = elephc::autoload::activate_entry_interface_declarations(
        resolved,
        &synthetic_main
            .canonicalize()
            .unwrap_or_else(|_| synthetic_main.clone()),
    );
    let (resolved, autoloaded_files, declaration_source_files) =
        elephc::autoload::run_collecting_included_with_defines_and_sources(
            resolved,
            dir,
            &autoload_registry,
            defines,
        )
        .expect("autoload failed");
    let mut resolved = resolved;
    // Mirrors `pipeline::compile`: a build without the interpreter has no interpreter scope for
    // `extract(..., EXTR_REFS)` and answers `new ReflectionParameter(...)` itself.
    if no_interpreter {
        elephc::no_interpreter_extract_refs::rewrite(&mut resolved);
        if elephc::reflection_parameter_prelude::rewrite(&mut resolved) {
            let mut combined = elephc::reflection_parameter_prelude::declarations();
            combined.append(&mut resolved);
            resolved = combined;
        }
    }
    let resolved = elephc::assert_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::throwable_string_prelude::inject(resolved, &mut prelude_inventory);
    // Mirrors `pipeline::compile`: callable wrappers for the builtins a string literal names
    // (build without the interpreter only), forced as a group because lowering reaches them through a string.
    let resolved = elephc::builtin_callable_prelude::inject_if_used(resolved, target(), &mut prelude_inventory)
        .expect("builtin callable prelude injection failed");
    let resolved = elephc::sodium_prelude::inject_if_used(resolved, force_sodium, &mut prelude_inventory);
    let resolved = elephc::password_prelude::inject_if_used(resolved, false, &mut prelude_inventory);
    let resolved = elephc::parse_ini_prelude::inject_if_used(resolved, &mut prelude_inventory);
    // Mirrors `pipeline::compile`: the hash and random gates read the autoloaded program again.
    let resolved = elephc::hash_prelude::inject_late_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::random_prelude::inject_late_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::array_edge_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::array_gradual_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::dom_html_prelude::inject_after_autoload(resolved, &mut prelude_inventory)
        .expect("autoload DOM prelude injection failed");
    let resolved =
        elephc::dom_modern_prelude::inject_if_used(resolved, php_version, false, &mut prelude_inventory);
    let resolved = elephc::array_ucompare_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::attribute_prelude::inject_if_used(resolved, &mut prelude_inventory);
    let resolved = elephc::array_merge_prelude::inject_if_used(resolved, &mut prelude_inventory);
    // Mirrors `pipeline::compile`: the error-handling surface (`trigger_error()`,
    // `set_error_handler()`, `error_reporting()`, ...) is injected when the program names it,
    // or defines a constant under a computed name, whose prelude warns through it. Without it a
    // fixture naming any of them died at run time on an undefined function.
    let resolved = elephc::error_handling_prelude::inject_if_used(
        resolved,
        false,
        &synthetic_main,
        &mut prelude_inventory,
    );
    // Mirrors `pipeline::compile`: the object-cast prelude is injected AFTER autoloading, so a
    // `(object)` cast that only appears in an autoloaded class file is still detected.
    let resolved = elephc::testing_prelude::inject_after_autoload(resolved, &mut prelude_inventory)
        .expect("testing prelude post-autoload injection failed");
    let resolved = elephc::object_cast_prelude::inject_if_used(resolved, &mut prelude_inventory)
        .expect("object-cast prelude injection failed");
    // Mirrors `pipeline::compile`: computed-key `$GLOBALS[$name]` accesses lower before the prelude.
    let mut resolved = resolved;
    elephc::globals_dynamic::lower(&mut resolved).expect("computed GLOBALS key lowering failed");
    let resolved = elephc::backend_gap_prelude::inject_if_used(resolved, &mut prelude_inventory);
    // Mirrors `pipeline::compile`: `func_num_args`/`func_get_args`/`func_get_arg` are
    // desugared into a hidden variadic parameter plus plain PHP after autoloading and
    // before the optimizer, so the checker and the backend only ever see ordinary PHP.
    // Mirrors `pipeline::compile`: the timezone gate again, for a use only an autoloaded file makes.
    let resolved = elephc::tz_prelude::inject_late_if_used(resolved, &mut prelude_inventory)
        .expect("late timezone prelude injection failed");
    let resolved = elephc::func_args::desugar(resolved).expect("func_args desugar failed");
    let resolved = elephc::lazy_static_defaults::apply(resolved);
    // Mirrors `pipeline::compile`: guard the direct `assert()` calls with `zend.assertions`.
    let resolved = elephc::assertions::apply(resolved);
    let resolved = elephc::optimize::fold_constants_for_target(resolved, target());
    // Mirrors `pipeline::compile`: PHP auto-vivifies an undefined variable on an array write
    // and on a by-reference output argument, so declare the implicit initializer before the
    // checker sees the program.
    // Mirrors `pipeline::compile`'s `conditional-functions` phase: a function declared inside
    // `if (!function_exists(...))` binds when the statement runs, through a variant group.
    // Without it the harness compiled such a declaration as absent, and a program the CLI
    // runs failed here with "Call to undefined function".
    // Mirrors `pipeline::compile`: a `static` captured by reference becomes a hidden global.
    let resolved = elephc::static_ref_capture::rewrite_captured_statics(resolved);
    let resolved =
        elephc::conditional_functions::bind_conditional_declarations(resolved, target());
    let resolved = elephc::conditional_classes::hoist_unique_conditional_class_likes(
        resolved,
        &synthetic_main
            .canonicalize()
            .unwrap_or_else(|_| synthetic_main.clone()),
    );
    // Mirrors `pipeline::compile`: `$class::$property` through a run-time class is resolved here.
    let resolved = elephc::dynamic_static_props::rewrite(resolved);
    // Mirrors `pipeline::compile`: checking runs to a generic-instantiation fixpoint, so every
    // reachable template has become an ordinary monomorphic declaration before lowering. A
    // plain `check_with_target` here would leave templates in the program and hand the backend
    // a call to a function that does not exist.
    let (resolved, mut check_result) =
        elephc::generics::monomorphize(resolved, |program, bounds| {
            elephc::types::check_with_target_and_bounds(program, target(), bounds)
        })
        .expect("type check failed");
    // Mirrors `pipeline::compile`: the URI prelude keeps a wider internal `mixed` contract
    // for nullable/runtime-checked parameters, while reflection reports php-src's declared
    // `?Uri\...` types.
    elephc::uri_prelude::apply_reflection_signatures(&mut check_result);
    // An eval/introspection-only FFI surface injects the prelude without a statically visible
    // extern call in the main program; the bridge still has to be linked for the generated
    // eval function's `elephc_ffi_*` references.
    if prelude_inventory.groups.contains_key("ffi")
        && !check_result.required_libraries.iter().any(|library| library == "elephc_ffi")
    {
        check_result.required_libraries.push("elephc_ffi".to_string());
    }
    set_fixture_linked_extensions(&check_result.required_libraries);
    // Mirrors `pipeline::compile`: ONE analysis, built from the program entering the post-check
    // passes and the checker's own signatures, class hierarchy and call-site facts (the runtime
    // scalar-parameter guard sites and the binding `TypeError` sites), drives all four passes. The
    // free `optimize::*` wrappers rebuild it per pass from the already-rewritten program and
    // without that metadata, so exception-flow decisions differed from the CLI's.
    let post_typecheck_optimizer =
        elephc::optimize::PostTypecheckOptimizer::new_with_check_result(&resolved, &check_result);
    let optimized = post_typecheck_optimizer.propagate(
        resolved,
        check_result.mixed_storage_local_names(),
        check_result.buffer_read_sites.clone(),
    );
    let optimized =
        post_typecheck_optimizer.prune(optimized, check_result.local_binding_decision_spans());
    let optimized =
        post_typecheck_optimizer.normalize(optimized, check_result.local_binding_decision_spans());
    let optimized = post_typecheck_optimizer.eliminate_dead_code(
        optimized,
        check_result.local_binding_decision_spans(),
        check_result.branch_boxed_store_sites.clone(),
    );
    // The Throwable string helpers are called from lowering only, like an export.
    let mut empty_roots: HashSet<String> = elephc::throwable_string_prelude::FUNCTIONS
        .iter()
        .map(|name| name.to_string())
        .collect();
    // `assert($x)` is routed to its helper by lowering, as `pipeline::compile` roots it.
    empty_roots.insert(elephc::assert_prelude::ASSERT_ONE_ARG_NAME.to_string());
    // Mirrors `pipeline::compile`: a generic instantiation is reachable by construction but no
    // call site NAMES it in the AST — lowering resolves that from the checker's answer — so the
    // pruner would otherwise drop every instantiation as unreferenced.
    empty_roots.extend(elephc::generics::instantiation_roots(
        &check_result.requested_instantiations,
    ));
    // Mirrors `pipeline::compile`: the array_merge and backend-gap prelude groups are
    // rooted whenever they were injected, because the lowering names their bodies
    // without leaving a declaration-level call edge for reachability to follow.
    let mut forced_groups = HashSet::default();
    if session_reached_unseen {
        forced_groups.insert(elephc::session_prelude::SESSION_PRELUDE_GROUP.to_string());
    }
    if prelude_inventory.groups.contains_key("array_merge") {
        forced_groups.insert("array_merge".to_string());
    }
    if prelude_inventory
        .groups
        .contains_key(elephc::backend_gap_prelude::BACKEND_GAP_GROUP)
    {
        forced_groups.insert(elephc::backend_gap_prelude::BACKEND_GAP_GROUP.to_string());
    }
    if prelude_inventory
        .groups
        .contains_key(elephc::builtin_callable_prelude::GROUP)
    {
        forced_groups.insert(elephc::builtin_callable_prelude::GROUP.to_string());
    }
    if prelude_inventory
        .groups
        .contains_key(elephc::array_gradual_prelude::GROUP)
    {
        forced_groups.insert(elephc::array_gradual_prelude::GROUP.to_string());
    }
    // eval()-interpreted vendor code reaches the DOM classes through the native-class bridge.
    if prelude_inventory
        .groups
        .contains_key(elephc::dom_html_prelude::GROUP)
    {
        forced_groups.insert(elephc::dom_html_prelude::GROUP.to_string());
    }
    if prelude_inventory
        .groups
        .contains_key(elephc::dom_modern_prelude::GROUP)
    {
        forced_groups.insert(elephc::dom_modern_prelude::GROUP.to_string());
    }
    // Reached from `exit()` lowering, never from PHP, exactly as `pipeline::compile` forces it.
    if prelude_inventory
        .groups
        .contains_key(elephc::error_handling_prelude::SHUTDOWN_RUN_GROUP)
    {
        forced_groups.insert(elephc::error_handling_prelude::SHUTDOWN_RUN_GROUP.to_string());
    }
    // Mirrors `pipeline::compile`: the Intl bridge's declarations are reachable by construction.
    if intl_used {
        forced_groups.insert("intl".to_string());
        empty_roots.extend(elephc::intl::root_function_names());
    }
    let optimized = elephc::optimize::prune_unreachable_declarations(
        optimized,
        &mut check_result,
        elephc::optimize::reachability::PruneOptions {
            inventory: &prelude_inventory,
            forced_groups: &forced_groups,
            exported_functions: &empty_roots,
            eval_forced: false,
        },
    );
    let requires_elephc_tls = check_result
        .required_libraries
        .iter()
        .any(|lib| lib == "elephc_tls");
    drop(frontend_phase);
    let eir_phase = fixture_phase_timing("eir");
    let source_catalog = elephc::ir::SourceCatalog::from_units(std::iter::once(elephc::resolver::SourceUnit {
        canonical_path: synthetic_main.canonicalize().unwrap_or_else(|_| synthetic_main.clone()),
        mode: elephc::source::SourceMode::Php,
        source: std::sync::Arc::from(source),
    }).chain(included_sources.source_units.into_values())
      .chain(declaration_source_files.source_units.into_values()))
        .expect("source snapshot merge failed");
    let mut ir_module = lower_and_validate_ir_for_codegen_fixture(
        &optimized, &check_result, &synthetic_main, source_catalog,
    );
    drop(eir_phase);
    ir_module.declared_class_source_files = declaration_source_files.class_likes;
    ir_module.declared_function_source_files = declaration_source_files.functions;
    ir_module.declared_class_source_files.extend(included_sources.class_likes);
    ir_module.declared_function_source_files.extend(included_sources.functions);
    // A fixture that names a display mode through `--ini display_errors=...`
    // (`set_ini_overrides`) gets it; otherwise the runtime keeps php CLI's default (stdout), and
    // the non-raw capture helpers split the display copy back onto stderr.
    ir_module.display_errors_startup = elephc::codegen_support::startup_display_errors();
    // Mirror `pipeline`: the autoload pass already performed these inclusions, and the runtime
    // has to be told so -- otherwise an `include_once` of an autoloaded file redeclares it here
    // while the CLI answers "already included", and the two disagree on the same program.
    elephc::autoload::record_compile_time_inclusions(&mut ir_module, &optimized, &autoloaded_files);
    if no_interpreter {
        // Mirrors `pipeline::compile`: a runtime include is answered from the compiled-source
        // table, and whatever still needs the bridge fails the build with the reasons.
        if elephc::ir_lower::module_has_dynamic_include(&ir_module) {
            ir_module.compiled_includes = Some(elephc::no_interpreter::include_table(&ir_module));
        }
        let mut reasons = elephc::ir_lower::no_interpreter_bridge_reasons(&ir_module);
        let eval_sites = elephc::no_interpreter::computed_eval_sites(&optimized);
        if !eval_sites.is_empty() {
            reasons.push(format!("eval() of a computed string ({})", eval_sites.join(", ")));
        }
        if !reasons.is_empty() {
            // Every reason fails the fixture, as it fails the CLI build; a fixture that needs the
            // interpreter says so through `compile_and_run_with_eval`.
            panic!(
                "the program still needs the interpreter ({} reason(s)):\n  - {}\nhint: {}",
                reasons.len(),
                reasons.join("\n  - "),
                elephc::no_interpreter::ENABLE_EVAL_HINT
            );
        }
    }
    if with_regex {
        ir_module.required_runtime_features.regex = true;
    }
    if with_native_reference_validation {
        elephc::ir_lower::enable_native_reference_validation(&mut ir_module)
            .expect("native reference declaration validators must be valid EIR");
    }
    // Mirror `pipeline`: a user-declared interface is activated at run time through a
    // `_classlike_active_interface_*` cell, and `finalize_user_asm` only DEFINES those cells
    // under `class_introspection`. Without this the fixture emits the reference and the link
    // fails with an undefined symbol for a program the CLI compiles.
    ir_module.required_runtime_features.class_introspection |= ir_module
        .interface_infos
        .values()
        .any(|info| info.declaration_span != elephc::span::Span::dummy());
    // Mirror `pipeline::backend`: the eval catalog exposes the PHP 8.5 URI classes, so the
    // interpreter's compiled method bodies need the URI bridge even when no AOT source names it.
    if check_result
        .required_libraries
        .iter()
        .any(|library| library == "elephc_magician")
        && php_version >= elephc::php_version::PhpVersion::Php85
        && !check_result
            .required_libraries
            .iter()
            .any(|library| library == "elephc_uri")
    {
        check_result.required_libraries.push("elephc_uri".to_string());
    }
    // Mirror `pipeline::backend`: an eval host emits the callable wrapper of every
    // runtime-bridge builtin, so it links the bridges those wrappers call.
    if ir_module.required_runtime_features.eval_bridge
        || check_result
            .required_libraries
            .iter()
            .any(|library| library == "elephc_magician")
    {
        for library in elephc::builtins::registry::eval_runtime_bridge_libraries() {
            if !check_result.required_libraries.iter().any(|required| required == library) {
                check_result.required_libraries.push(library.to_string());
            }
        }
    }
    // Mirror `pipeline::backend`: Core/mbstring INI overrides reach the shared request
    // configuration only when the program uses the shared runtime. This is what makes
    // `ini_get('filter.default_flags')` report the fixture `--INI--` value.
    let configures_mbstring = ir_module.required_runtime_features.mbstring
        || ir_module.required_runtime_features.mbregex
        || ir_module.required_runtime_features.eval_bridge;
    if configures_mbstring {
        ir_module.required_runtime_features.mbstring_mime |= overrides.iter().any(|(name, _)| {
            name == "mbstring.http_output_conv_mimetypes"
        });
        ir_module.mbstring_startup = Some(elephc::mbstring_startup::arguments(&overrides));
    }
    // Mirror `pipeline::backend`: report the bridges this fixture actually links to
    // `extension_loaded()` / `get_loaded_extensions()`. Extension folding happens during
    // instruction lowering, so the seed has to land before `generate_user_asm_*`.
    let mut linked_extensions = test_linked_extensions(&check_result.required_libraries);
    for surface in &linked_php_surfaces {
        if !linked_extensions.iter().any(|existing| existing == surface) {
            linked_extensions.push(surface.clone());
        }
    }
    elephc::codegen::set_linked_extensions(linked_extensions);
    let exported_functions = HashMap::default();
    // Honor ELEPHC_REGALLOC so the whole codegen suite can be run under both
    // the linear-scan allocator (default) and the stack fallback.
    let regalloc_linear = !matches!(std::env::var("ELEPHC_REGALLOC").as_deref(), Ok("stack"));
    let codegen_phase = fixture_phase_timing("codegen");
    let generated_user_asm = elephc::codegen::generate_user_asm_from_ir_with_options_and_features(
        &ir_module,
        gc_stats,
        counters,
        elephc::codegen::Instrumentation::Off, // the exact profiler has its own tests
        false, // probe
        heap_debug,
        requires_elephc_tls,
        elephc::codegen::Emit::Executable,
        &exported_functions,
        regalloc_linear,
        false,
        elephc::codegen::WebIsolation::Worker,
        None, // spill: fixtures are small enough to stay in memory
    );
    drop(codegen_phase);
    let mut runtime_features = ir_module.required_runtime_features;
    if let Ok(output) = &generated_user_asm {
        runtime_features.handler_state |= output.handler_state;
        runtime_features.object_clone |= output.object_clone;
        runtime_features.addcslashes |= output.addcslashes;
    }
    let user_asm = generated_user_asm.map(|output| output.asm.into_string());
    let runtime_phase = fixture_phase_timing("runtime-asm");
    let runtime_asm =
        elephc::codegen::generate_runtime_with_features(heap_size, target(), runtime_features);
    drop(runtime_phase);
    let link_requirements = TestLinkRequirements::new(
        check_result.required_libraries,
        elephc::codegen::link_requirements_for_runtime_features(runtime_features),
    );
    // user assembly is already platform-correct (emitters handle platform at emit time)
    (user_asm, runtime_asm, link_requirements)
}

/// Mirrors the production bridge-to-extension projection before fixture code generation.
fn set_fixture_linked_extensions(libraries: &[String]) {
    let mut extensions = Vec::new();
    for library in libraries {
        let extension = match library.as_str() {
            "elephc_tls" => Some("openssl"),
            "elephc_pdo" => Some("PDO"),
            "elephc_crypto" => Some("hash"),
            "elephc_filter" => Some("filter"),
            "elephc_uri" => Some("uri"),
            "elephc_bcmath" => Some("bcmath"),
            "elephc_gmp" => Some("gmp"),
            "elephc_random" => Some("random"),
            "elephc_mbstring" => Some("mbstring"),
            "elephc_phar" => Some("Phar"),
            "elephc_image" => Some("gd"),
            "elephc_web" => Some("session"),
            "elephc_pcntl" => {
                if !extensions.iter().any(|existing| existing == "posix") {
                    extensions.push("posix".to_string());
                }
                Some("pcntl")
            }
            "elephc_xml" => {
                if !extensions.iter().any(|existing| existing == "xmlwriter") {
                    extensions.push("xmlwriter".to_string());
                }
                Some("xml")
            }
            _ => None,
        };
        if let Some(extension) = extension {
            if !extensions.iter().any(|existing| existing == extension) {
                extensions.push(extension.to_string());
            }
        }
    }
    elephc::codegen::set_linked_extensions(extensions);
}

/// Lowers codegen fixtures to EIR, runs the default-on IR optimizer, and validates the result.
pub(crate) fn lower_and_validate_ir_for_codegen_fixture(
    program: &elephc::parser::ast::Program,
    check_result: &elephc::types::CheckResult,
    source_path: &Path,
    source_catalog: elephc::ir::SourceCatalog,
) -> elephc::ir::Module {
    let lowering_phase = fixture_phase_timing("eir.lower");
    let mut module = elephc::ir_lower::lower_program_with_source_catalog(
        program,
        check_result,
        target(),
        source_path,
        false,
        source_catalog,
    )
        .expect("AST-to-EIR lowering failed for codegen fixture");
    drop(lowering_phase);
    if ir_opt_enabled_for_codegen_fixture() {
        let _phase = fixture_phase_timing("eir.optimize");
        elephc::ir_passes::optimize_module(&mut module);
    }
    let _phase = fixture_phase_timing("eir.validate");
    elephc::ir::validate_module(&module).expect("EIR validation failed for codegen fixture");
    module
}

thread_local! {
    /// Per-test override of the EIR optimizer, installed by [`without_ir_opt`].
    static IR_OPT_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Compiles every fixture inside `body` with the EIR optimizer forced off.
///
/// `ELEPHC_IR_OPT` selects the mode for a whole test PROCESS, and the harness runs tests in
/// parallel, so setting it from one test would change how every other in-flight fixture
/// compiles. The override is a thread-local instead -- the isolation the compiler itself uses
/// for per-compilation state, see `src/codegen_support/compilation_context.rs` -- and fixture
/// compilation runs on the calling thread, so it reaches this test's fixtures and no other
/// test's. It is restored on the way out, panics included.
pub(crate) fn without_ir_opt<T>(body: impl FnOnce() -> T) -> T {
    /// Carries the override this block displaced, so the block cannot leak its own setting
    /// into whatever the harness schedules on this thread next.
    struct Restore(Option<bool>);
    impl Drop for Restore {
        /// Puts the displaced override back, on the panicking path as much as the normal one.
        fn drop(&mut self) {
            IR_OPT_OVERRIDE.with(|cell| cell.set(self.0));
        }
    }

    let _restore = Restore(IR_OPT_OVERRIDE.with(|cell| cell.replace(Some(false))));
    body()
}

/// Returns whether the codegen fixture should run EIR optimization passes.
///
/// A [`without_ir_opt`] block wins for its own thread; otherwise this matches the CLI's
/// `ELEPHC_IR_OPT=off|on` default-on behavior.
fn ir_opt_enabled_for_codegen_fixture() -> bool {
    if let Some(forced) = IR_OPT_OVERRIDE.with(|cell| cell.get()) {
        return forced;
    }
    match std::env::var("ELEPHC_IR_OPT").as_deref() {
        Ok("off") => false,
        Ok("on") => true,
        _ => true,
    }
}

/// Returns the process-exit epilogue emitted for a supported test target.
///
/// `main` leaves through `__rt_exit_code` with status 0 rather than an inline exit syscall, so
/// the needle is that tail call; it occurs once per program. The inline-syscall needles it
/// replaced matched nothing any more, and every harness fixture failed to inject.
fn main_exit_needle(target: Target) -> &'static str {
    match (target.platform, target.arch) {
        (Platform::MacOS, Arch::AArch64) | (Platform::Linux, Arch::AArch64) => {
            "    mov x0, #0\n    b __rt_exit_code"
        }
        (Platform::Linux, Arch::X86_64) => "    mov edi, 0\n    jmp __rt_exit_code",
        (_, Arch::AArch64) => panic!(
            "main exit harness is not implemented yet for target {}",
            target
        ),
        (_, Arch::X86_64) => panic!(
            "main exit harness is not implemented yet for target {}",
            target
        ),
    }
}

/// Injects an exit harness before the target's final process-exit epilogue.
///
/// Transforms macOS-dialect harness assembly for Linux and panics when codegen no
/// longer emits the expected target-specific epilogue.
pub(crate) fn inject_main_exit_harness(asm: &str, harness: &str) -> String {
    let needle = main_exit_needle(target());
    // Harness strings are written in macOS assembly dialect; transform for Linux if needed
    let harness = target().transform_assembly(harness);
    let replacement = format!("{harness}\n{needle}");
    let patched = asm.replacen(needle, &replacement, 1);
    assert_ne!(patched, asm, "failed to inject main exit harness");
    patched
}

// Compiles a PHP source snippet and runs it with an injected harness, expecting a failure.
// Captures stderr from the resulting process and returns it for assertion.
// Used for error-test fixtures that verify compile-time diagnostic messages.
// Cleans up the temporary directory after execution.
/// Provides the Compile harness expect failure helper used by the compiler module.
pub(crate) fn compile_harness_expect_failure(
    source: &str,
    heap_size: usize,
    harness: &str,
) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options(source, &dir, heap_size, false, true);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let patched = inject_main_exit_harness(&user_asm, harness);
    let stderr = assemble_and_run_expect_failure(
        &patched,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    stderr
}

// Compiles a PHP source snippet and runs it with an injected harness, capturing stdout.
// Used for codegen tests that verify output against expected strings. Harness is provided
// by the caller (e.g., a printf replacement). Cleans up the temporary directory after execution.
/// Provides the Compile harness and run helper used by the compiler module.
pub(crate) fn compile_harness_and_run(source: &str, heap_size: usize, harness: &str) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options(source, &dir, heap_size, false, false);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let patched = inject_main_exit_harness(&user_asm, harness);
    let stdout = assemble_and_run(
        &patched,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    stdout
}

// Same as `compile_harness_and_run` but enables heap debug mode for ownership/GC testing.
// Runs with a custom runtime assembled from the provided heap size.
/// Provides the Compile harness and run with heap debug helper used by the compiler module.
pub(crate) fn compile_harness_and_run_with_heap_debug(
    source: &str,
    heap_size: usize,
    harness: &str,
) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options(source, &dir, heap_size, false, true);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let patched = inject_main_exit_harness(&user_asm, harness);
    let stdout = assemble_and_run(
        &patched,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    stdout
}

// Compiles a PHP source snippet and runs it with GC statistics enabled.
// Captures stdout and stderr; stderr is expected to contain `GC: allocs=N frees=N`.
// Uses the default 8_388_608-byte heap and enables gc_stats during codegen.
/// Provides the Compile and run with GC stats helper used by the compiler module.
pub(crate) fn compile_and_run_with_gc_stats(source: &str) -> ProgramOutput {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, true, false);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run_capture(
        &user_asm,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    output
}

// Compiles a PHP source snippet with `--counters` and runs it, capturing stdout and
// stderr; stderr is expected to contain one `elephc-counters: <name> <count>` line per
// non-synthetic PHP function.
/// Provides the Compile and run with call counters helper used by the compiler module.
pub(crate) fn compile_and_run_with_counters(source: &str) -> ProgramOutput {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_counters(source, &dir, 8_388_608, false, true, false);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run_capture(
        &user_asm,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    output
}

// Compiles a PHP source snippet and runs it with the default 8_388_608-byte heap,
// capturing stdout and stderr from the resulting binary. Cleans up the temp directory.
/// Provides the Compile and run capture helper used by the compiler module.
pub(crate) fn compile_and_run_capture(source: &str) -> ProgramOutput {
    compile_and_run_capture_with_optional_regex(source, 8_388_608, false)
}

/// Compiles and captures a fixture while leaving php's display copy on stdout.
///
/// Used by fixtures that pin the released binary's real display surface rather than the
/// codegen suite's historical stdout/stderr split.
pub(crate) fn compile_and_run_capture_raw(source: &str) -> ProgramOutput {
    compile_and_run_capture_with_regex_options(source, 8_388_608, false, false, true)
}

/// Compiles and captures a fixture with an explicit heap capacity.
///
/// Used by the PHPT matrix for `--INI-- memory_limit` fixtures: the heap capacity is the
/// compile-time limit the fixture asks for, and the capture keeps the fatal on stderr.
pub(crate) fn compile_and_run_capture_with_heap_size(
    source: &str,
    heap_size: usize,
) -> ProgramOutput {
    compile_and_run_capture_with_optional_regex(source, heap_size, false)
}

/// Compiles and runs a fixture with extra environment variables for the program.
///
/// The compiler process keeps its own environment: only the produced binary sees
/// these overrides, so runtime policy switches do not leak between parallel tests.
pub(crate) fn compile_and_run_capture_with_env(
    source: &str,
    env: &[(&str, &std::ffi::OsStr)],
) -> ProgramOutput {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options_and_regex(
            source, &dir, 8_388_608, false, false, false, false,
        );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run_capture_with_env(
        &user_asm,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
        env,
    );

    let _ = fs::remove_dir_all(&dir);
    output
}

/// Compiles and runs a fixture with `display_errors` set like `--ini display_errors=<mode>`:
/// `"1"` (php CLI's default, stdout), `"stderr"` or `"0"`.
pub(crate) fn compile_and_run_capture_with_display_errors(source: &str, mode: &str) -> ProgramOutput {
    struct ResetOverrides;
    impl Drop for ResetOverrides {
        fn drop(&mut self) {
            elephc::codegen::set_ini_overrides(Vec::new());
        }
    }
    elephc::codegen::set_ini_overrides(vec![("display_errors".to_string(), mode.to_string())]);
    let _reset = ResetOverrides;
    // Raw capture: a fixture that opts into a display mode wants the binary's stdout exactly as
    // written, without the display copy being split back onto stderr.
    compile_and_run_capture_with_regex_options(source, 8_388_608, false, false, true)
}

/// Compiles and runs a fixture with php CLI's shipped `display_errors=1`: the uncaught report and
/// other fatal diagnostics are on stdout, behind php's blank line, where `php -n` prints them.
/// Alias of `compile_and_run_capture_raw` for the fixtures that name php's stdout form.
pub(crate) fn compile_and_run_capture_php_stdout(source: &str) -> ProgramOutput {
    compile_and_run_capture_raw(source)
}

/// Compiles and runs a fixture with stderr merged onto stdout, preserving write order.
///
/// PHPT `--EXPECT--` records PHP's displayed diagnostics interleaved with program
/// output; elephc displays them on stdout too, and the corpus runner uses this variant so the
/// runtime's own stderr output (fatal reports, heap-debug counters) keeps its position.
pub(crate) fn compile_and_run_capture_merged(source: &str) -> ProgramOutput {
    compile_and_run_capture_merged_with_heap(source, 8_388_608)
}

/// Compiles and runs a fixture with an explicit fixed heap and merged diagnostics.
///
/// The GMP corpus mirrors PHP CLI's 128 MiB `memory_limit`: decimal transport and the
/// prelude's temporary strings need more than the 8 MiB test default to reach `1000!`.
pub(crate) fn compile_and_run_capture_merged_with_heap(
    source: &str,
    heap_size: usize,
) -> ProgramOutput {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options_and_regex(
            source, &dir, heap_size, false, false, false, false,
        );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run_capture_merged(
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

/// Compiles and runs a fixture with an explicit PHP compatibility version and merged output.
pub(crate) fn compile_and_run_capture_merged_with_php_version(
    source: &str,
    php_version: elephc::php_version::PhpVersion,
) -> ProgramOutput {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_defines_repr_and_php_version(
            source,
            &dir,
            &Default::default(),
            8_388_608,
            false,
            false,
            default_null_repr(),
            php_version,
        );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run_capture_merged(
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

/// Compiles and runs a fixture with the same explicit regex capability as `--with-regex`.
pub(crate) fn compile_and_run_capture_with_regex(source: &str) -> ProgramOutput {
    compile_and_run_capture_with_optional_regex(source, 8_388_608, true)
}

/// Compiles and runs a heap-debug fixture with `--with-regex`, so eval'd code reaches the
/// regex provider while the leak summary still covers its allocations.
pub(crate) fn compile_and_run_with_heap_debug_and_regex(source: &str) -> ProgramOutput {
    compile_and_run_capture_with_regex_options(source, 8_388_608, true, true, false)
}

/// Compiles and captures one fixture while optionally enabling managed regex support.
fn compile_and_run_capture_with_optional_regex(
    source: &str,
    heap_size: usize,
    with_regex: bool,
) -> ProgramOutput {
    compile_and_run_capture_with_regex_options(source, heap_size, with_regex, false, false)
}

/// Compiles and captures one fixture with the given heap capacity, regex and heap-debug options.
fn compile_and_run_capture_with_regex_options(
    source: &str,
    heap_size: usize,
    with_regex: bool,
    heap_debug: bool,
    raw: bool,
) -> ProgramOutput {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options_and_regex(
            source, &dir, heap_size, false, false, heap_debug, with_regex,
        );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = if raw {
        assemble_and_run_capture_raw(
            &user_asm,
            &runtime_obj,
            &dir,
            &required_libraries,
            &default_link_paths(),
            &[],
        )
    } else {
        assemble_and_run_capture(
            &user_asm,
            &runtime_obj,
            &dir,
            &required_libraries,
            &default_link_paths(),
            &[],
        )
    };

    output
}

// Compiles a PHP source snippet and runs it with heap debug mode enabled.
// Heap debug adds guard bytes and poisoning around allocations to catch GC bugs.
// Uses the default 8_388_608-byte heap and enables heap_debug during codegen.
/// Provides the Compile and run with heap debug helper used by the compiler module.
pub(crate) fn compile_and_run_with_heap_debug(source: &str) -> ProgramOutput {
    compile_and_run_with_heap_debug_and_asm(source).0
}

/// Compiles `source` ONCE and runs the binary once per argument vector, returning each run's
/// stdout and asserting every run exits successfully.
///
/// `compile_and_run` always starts the program with no arguments, so `$argc` is 1 and a fixture
/// whose control flow branches on `$argc` only ever executes one arm. Passing `&[&[], &["x"]]`
/// runs the same binary at `$argc == 1` and `$argc == 2`, so both arms run under CI.
pub(crate) fn compile_and_run_per_argv(source: &str, argvs: &[&[&str]]) -> Vec<String> {
    compile_and_capture_per_argv(source, false, argvs)
        .0
        .into_iter()
        .zip(argvs)
        .map(|(output, args)| {
            assert!(
                output.success,
                "binary exited with an error for arguments {:?}\nstdout: {}\nstderr: {}",
                args,
                output.stdout,
                output.stderr
            );
            output.stdout
        })
        .collect()
}

/// Compiles once without heap debugging and captures each run, including nonzero exits.
pub(crate) fn compile_and_run_capture_per_argv(
    source: &str,
    argvs: &[&[&str]],
) -> Vec<ProgramOutput> {
    compile_and_capture_per_argv(source, false, argvs).0
}

/// Captures ordinary executions and their exact assembly without enabling heap diagnostics.
pub(crate) fn compile_and_run_capture_and_asm_per_argv(
    source: &str,
    argvs: &[&[&str]],
) -> (Vec<ProgramOutput>, String) {
    compile_and_capture_per_argv(source, false, argvs)
}

/// Heap-debug counterpart of [`compile_and_run_per_argv`]: compiles `source` once with heap
/// debugging and returns every run's captured output, one per argument vector, without asserting
/// success, so a fixture can check each arm's output and leak summary.
pub(crate) fn compile_and_run_with_heap_debug_per_argv(
    source: &str,
    argvs: &[&[&str]],
) -> Vec<ProgramOutput> {
    compile_and_capture_per_argv(source, true, argvs).0
}

/// Captures per-argument heap-debug runs and their shared assembly without recompiling.
pub(crate) fn compile_and_run_with_heap_debug_and_asm_per_argv(
    source: &str,
    argvs: &[&[&str]],
) -> (Vec<ProgramOutput>, String) {
    compile_and_capture_per_argv(source, true, argvs)
}

/// Compiles `source` once and captures one run per argument vector.
fn compile_and_capture_per_argv(
    source: &str,
    heap_debug: bool,
    argvs: &[&[&str]],
) -> (Vec<ProgramOutput>, String) {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_argv_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, heap_debug);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let outputs = assemble_and_run_capture_per_argv(
        &user_asm,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
        argvs,
    );

    if heap_debug {
        let _phase = fixture_phase_timing("diagnostics");
        super::diagnostics::preserve_heap_failures(source, &user_asm, &outputs, argvs);
    }
    let _phase = fixture_phase_timing("cleanup");
    let _ = fs::remove_dir_all(&dir);
    (outputs, user_asm)
}

/// Returns the exact user assembly with a heap-debug fixture's output for target-specific CI diagnostics.
pub(crate) fn compile_and_run_with_heap_debug_and_asm(source: &str) -> (ProgramOutput, String) {
    compile_heap_debug_with_asm(source, 8_388_608)
}

/// Runs a stress fixture with its required live heap while retaining all heap-debug checks.
pub(crate) fn compile_and_run_with_heap_debug_sized(source: &str, heap_size: usize) -> ProgramOutput {
    compile_heap_debug_with_asm(source, heap_size).0
}

/// Shares compilation, exact assembly capture and failure diagnostics across debug heap budgets.
fn compile_heap_debug_with_asm(source: &str, heap_size: usize) -> (ProgramOutput, String) {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options(source, &dir, heap_size, false, true);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run_capture(
        &user_asm,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    super::diagnostics::preserve_heap_failure(source, &user_asm, &output);
    let _ = fs::remove_dir_all(&dir);
    (output, user_asm)
}

/// Runs a heap-debug fixture with the tagged null representation forced on, whatever
/// `ELEPHC_NULL_REPR` selects. A fixture about tagged-scalar boxing would otherwise pass
/// without exercising it when the suite runs under the sentinel representation, where a
/// nullable int is already boxed.
pub(crate) fn compile_and_run_with_heap_debug_tagged(source: &str) -> ProgramOutput {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_hd_tagged_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let (user_asm, runtime_asm, required_libraries) = compile_source_to_asm_with_defines_repr(
        source,
        &dir,
        &HashSet::default(),
        8_388_608,
        false,
        true,
        elephc::codegen::NullRepr::Tagged,
    );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run_capture(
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

// Parses GC statistics from stderr output produced when gc_stats is enabled.
// Expects a line matching `GC: allocs=N frees=N` and returns (allocs, frees).
// Panics if the line is missing or the numbers cannot be parsed.
/// Provides the Parse GC stats helper used by the compiler module.
pub(crate) fn parse_gc_stats(stderr: &str) -> (u64, u64) {
    let line = stderr
        .lines()
        .find(|line| line.starts_with("GC: allocs="))
        .unwrap_or_else(|| panic!("missing gc stats line: {stderr}"));
    let allocs = line
        .split("allocs=")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or_else(|| panic!("missing alloc count: {stderr}"));
    let frees = line
        .split("frees=")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or_else(|| panic!("missing free count: {stderr}"));
    (allocs, frees)
}

// Compile a PHP source string to a native binary, run it, and return stdout.
// Uses the elephc library directly (no subprocess) for tokenize → parse → check → codegen.
// Only spawns as + ld + binary execution.
/// Provides the Compile and run with heap size helper used by the compiler module.
pub(crate) fn compile_and_run_with_heap_size(source: &str, heap_size: usize) -> String {
    compile_and_run_with_heap_size_and_optional_regex(source, heap_size, false)
}

/// Compiles and runs one fixture while optionally enabling managed regex support.
fn compile_and_run_with_heap_size_and_optional_regex(
    source: &str,
    heap_size: usize,
    with_regex: bool,
) -> String {
    compile_and_run_with_options(source, heap_size, with_regex, false)
}

/// Compiles and runs one fixture and returns the binary's raw stdout, diagnostics included.
///
/// php writes its display copy of warning/notice diagnostics through the output layer, and
/// a few fixtures assert that interleaving directly (output buffering flags, for example).
/// Every other fixture keeps the harness split, where diagnostics land on stderr.
pub(crate) fn compile_and_run_raw(source: &str) -> String {
    compile_and_run_with_options(source, 8_388_608, false, true)
}

/// Compiles, runs and either splits php's display diagnostics or returns the raw surface.
fn compile_and_run_with_options(
    source: &str,
    heap_size: usize,
    with_regex: bool,
    raw: bool,
) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());

    let (user_asm, runtime_asm, required_libraries) =
        compile_source_to_asm_with_options_and_regex(
            source, &dir, heap_size, false, false, false, with_regex,
        );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);

    // The raw surface matches what php writes: the PHP cross-check below must see the
    // display copies, and only the harness convention strips them afterwards.
    let elephc_out = assemble_and_run_raw(
        &user_asm,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    // PHP cross-check (opt-in via ELEPHC_PHP_CHECK=1)
    if std::env::var("ELEPHC_PHP_CHECK").is_ok() {
        let php_path = dir.join("test.php");
        fs::write(&php_path, source).unwrap();
        if let Ok(php_output) = Command::new("php").arg(&php_path).output() {
            if php_output.status.success() {
                let php_out = String::from_utf8_lossy(&php_output.stdout);
                if elephc_out != php_out.as_ref() {
                    eprintln!(
                        "PHP compat note: output differs for test.\n  elephc: {:?}\n  php:    {:?}",
                        elephc_out, php_out
                    );
                }
            }
        }
    }

    if raw {
        elephc_out
    } else {
        split_display_diagnostics(elephc_out, String::new()).0
    }
}

// Convenience wrapper that calls `compile_and_run_with_heap_size` with the default
// 8_388_608-byte heap. Most codegen tests use this directly.
/// Provides the Compile and run helper used by the compiler module.
pub(crate) fn compile_and_run(source: &str) -> String {
    compile_and_run_with_heap_size(source, 8_388_608)
}

/// Clears compiler INI overrides on every exit path, including a panicking compile.
struct IniOverrideGuard;

impl Drop for IniOverrideGuard {
    /// Restores the thread-local and process-wide override slots after one fixture.
    fn drop(&mut self) {
        elephc::codegen::set_ini_overrides(Vec::new());
        TEST_INI_OVERRIDES.with(|slot| slot.borrow_mut().clear());
    }
}

/// Compiles and runs a fixture with compiler-level INI overrides, resetting them afterwards.
pub(crate) fn compile_and_run_capture_with_ini(
    source: &str,
    ini: &[(String, String)],
) -> ProgramOutput {
    TEST_INI_OVERRIDES.with(|slot| *slot.borrow_mut() = ini.to_vec());
    elephc::codegen::set_ini_overrides(ini.to_vec());
    let _guard = IniOverrideGuard;
    compile_and_run_capture(source)
}

/// Compiles and runs a fixture with compiler-level INI overrides and an explicit heap capacity.
pub(crate) fn compile_and_run_capture_with_ini_and_heap_size(
    source: &str,
    ini: &[(String, String)],
    heap_size: usize,
) -> ProgramOutput {
    TEST_INI_OVERRIDES.with(|slot| *slot.borrow_mut() = ini.to_vec());
    elephc::codegen::set_ini_overrides(ini.to_vec());
    let _guard = IniOverrideGuard;
    compile_and_run_capture_with_heap_size(source, heap_size)
}

/// Compiles and runs a fixture with the same explicit regex capability as `--with-regex`.
pub(crate) fn compile_and_run_with_regex(source: &str) -> String {
    compile_and_run_with_heap_size_and_optional_regex(source, 8_388_608, true)
}

/// Compiles and runs PHP source with an isolated `PHPRC` file containing `ini`.
pub(crate) fn compile_and_run_with_php_ini(source: &str, ini: &str) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!(
        "elephc_test_php_ini_{}_{:?}_{}",
        pid, tid, id
    ));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());
    let ini_path = dir.join("php.ini");
    fs::write(&ini_path, ini).unwrap();

    let (user_asm, runtime_asm, requirements) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run_with_env(
        &user_asm,
        &runtime_obj,
        &dir,
        &requirements,
        &default_link_paths(),
        &[],
        &[("PHPRC", ini_path.as_os_str())],
    );
    output
}

/// Compiles and runs PHP source with extra environment variables set on the COMPILED
/// PROGRAM's process (not on the compiler's).
///
/// The generalization of `compile_and_run_with_php_ini`, which is the same call with one
/// hard-coded `PHPRC` entry. Fixtures reach for this when the behavior under test is
/// decided by the environment the binary RUNS in — `tests/codegen/curl/easy_ca.rs` uses it
/// for `CURL_CA_BUNDLE`, which the curl bridge reads once per process at the first
/// `curl_init()`, so it has to be in place before the program starts rather than set from
/// inside it.
pub(crate) fn compile_and_run_with_env(
    source: &str,
    env: &[(&str, &std::ffi::OsStr)],
) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_env_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();

    let (user_asm, runtime_asm, requirements) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run_with_env(
        &user_asm,
        &runtime_obj,
        &dir,
        &requirements,
        &default_link_paths(),
        &[],
        env,
    );
    let _ = fs::remove_dir_all(&dir);
    output
}

/// Compiles and runs a fixture for `php_version` with `--with-regex`, so eval'd regex calls
/// reach the provider under that version profile.
pub(crate) fn compile_and_run_with_regex_and_php_version(
    source: &str,
    php_version: elephc::php_version::PhpVersion,
) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!(
        "elephc_test_regex_php_version_{}_{:?}_{}",
        pid, tid, id
    ));
    fs::create_dir_all(&dir).unwrap();
    let (user_asm, runtime_asm, requirements) =
        compile_source_to_asm_with_defines_repr_regex_and_php_version(
            source,
            &dir,
            &HashSet::default(),
            8_388_608,
            false,
            false,
            false,
            default_null_repr(),
            true,
            php_version,
        );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run(
        &user_asm,
        &runtime_obj,
        &dir,
        &requirements,
        &default_link_paths(),
        &[],
    );
    let _ = fs::remove_dir_all(&dir);
    output
}

/// Compiles and runs PHP source with an explicit PHP compatibility version.
pub(crate) fn compile_and_run_with_php_version(
    source: &str,
    php_version: elephc::php_version::PhpVersion,
) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!(
        "elephc_test_php_version_{}_{:?}_{}",
        pid, tid, id
    ));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());

    let (user_asm, runtime_asm, requirements) =
        compile_source_to_asm_with_defines_repr_and_php_version(
            source,
            &dir,
            &HashSet::default(),
            8_388_608,
            false,
            false,
            default_null_repr(),
            php_version,
        );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let output = assemble_and_run(
        &user_asm,
        &runtime_obj,
        &dir,
        &requirements,
        &default_link_paths(),
        &[],
    );
    output
}

/// Compiles and runs a PHP source with the legacy sentinel null representation forced on,
/// regardless of `ELEPHC_NULL_REPR`. Used by the sentinel opt-out guard tests.
pub(crate) fn compile_and_run_sentinel(source: &str) -> String {
    compile_and_run_with_repr(source, elephc::codegen::NullRepr::Sentinel)
}

/// Compiles and runs a PHP source with the tagged null representation forced on,
/// regardless of `ELEPHC_NULL_REPR`. Used by null-sentinel surface tests.
pub(crate) fn compile_and_run_tagged(source: &str) -> String {
    compile_and_run_with_repr(source, elephc::codegen::NullRepr::Tagged)
}

/// Compiles and runs a PHP source with an explicit null representation.
fn compile_and_run_with_repr(source: &str, null_repr: elephc::codegen::NullRepr) -> String {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("elephc_test_tagged_{}_{:?}_{}", pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    let _dir_guard = TestDirGuard::new(dir.clone());

    let (user_asm, runtime_asm, required_libraries) = compile_source_to_asm_with_defines_repr(
        source,
        &dir,
        &HashSet::default(),
        8_388_608,
        false,
        false,
        null_repr,
    );
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);

    // The raw surface matches what php writes: the PHP cross-check below must see the
    // display copies, and only the harness convention strips them afterwards.
    let elephc_out = assemble_and_run_raw(
        &user_asm,
        &runtime_obj,
        &dir,
        &required_libraries,
        &default_link_paths(),
        &[],
    );

    // PHP cross-check (opt-in via ELEPHC_PHP_CHECK=1)
    if std::env::var("ELEPHC_PHP_CHECK").is_ok() {
        let php_path = dir.join("test.php");
        fs::write(&php_path, source).unwrap();
        if let Ok(php_output) = Command::new("php").arg(&php_path).output() {
            if php_output.status.success() {
                let php_out = String::from_utf8_lossy(&php_output.stdout);
                if elephc_out != php_out.as_ref() {
                    eprintln!(
                        "PHP compat note: output differs for tagged test.\n  elephc: {:?}\n  php:    {:?}",
                        elephc_out, php_out
                    );
                }
            }
        }
    }

    normalize_display_stdout(elephc_out)
}

/// Returns `user_asm` with the compiled script's embedded path removed, for needle assertions.
///
/// `_script_source_file` carries the CANONICAL PATH of the compiled script, read by
/// `Throwable::getFile()` and by the ` in <file>:<line>` suffix of the uncaught-exception report.
/// For a fixture that path is the harness's own temp directory — and those directories are named
/// after the test, so a needle the test searches for is often a substring of the path it just
/// compiled from. `!user_asm.contains("pow")` in a fixture compiled under
/// `elephc_constant_folding_pow` matched the DIRECTORY NAME, not a surviving `pow` call.
///
/// Only the path bytes are dropped. Every instruction and every other data literal survives, so an
/// assertion keeps exactly the meaning it had — in particular, string literals an optimizer was
/// supposed to eliminate are still visible, which is what several of these tests actually check.
///
/// This cannot be folded into `compile_source_to_asm_with_options`: callers pass its result on to
/// `assemble_and_run`, and a `_script_source_file` with no bytes would make the assembled program
/// report a garbage filename.
pub(crate) fn asm_without_embedded_script_path(user_asm: &str) -> String {
    let lines: Vec<&str> = user_asm.lines().collect();
    // The path is ALSO embedded in descriptors other than `_script_source_file`, such as a frame
    // reader's entry-file fallback (`{ptr, len}` over the same bytes). Dropping only the first
    // occurrence let the directory name satisfy needles the test meant to search for in code.
    let script_path_line = lines
        .iter()
        .enumerate()
        .find(|(index, line)| {
            line.trim() == "_script_source_file:"
                && lines
                    .get(index + 1)
                    .is_some_and(|next| next.trim_start().starts_with(".ascii"))
        })
        .and_then(|(index, _)| lines.get(index + 1).copied());
    // The same bytes are also spliced into longer literals (`... called in <path>` of the
    // throwable-to-string helper), so every occurrence of the path text is dropped, not only
    // the lines that hold nothing else.
    let path_text = script_path_line.and_then(|line| {
        let start = line.find('"')? + 1;
        let end = line.rfind('"')?;
        (end > start).then(|| &line[start..end])
    });
    lines
        .into_iter()
        .filter(|line| Some(*line) != script_path_line)
        .map(|line| match path_text {
            Some(path) => line.replace(path, ""),
            None => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod exit_harness_tests {
    use super::*;

    /// Verifies each supported target uses the process-wide exit epilogue emitted by codegen.
    #[test]
    fn main_exit_needles_match_supported_target_abis() {
        assert_eq!(
            main_exit_needle(Target::new(Platform::MacOS, Arch::AArch64)),
            "    mov x0, #0\n    b __rt_exit_code"
        );
        assert_eq!(
            main_exit_needle(Target::new(Platform::Linux, Arch::AArch64)),
            "    mov x0, #0\n    b __rt_exit_code"
        );
        assert_eq!(
            main_exit_needle(Target::new(Platform::Linux, Arch::X86_64)),
            "    mov edi, 0\n    jmp __rt_exit_code"
        );
    }
}
