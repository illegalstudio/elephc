//! Purpose:
//! Diagnostic test root wiring and shared helpers for compile-time error reporting suites.
//!
//! Called from:
//! - `cargo test --test integration error_tests::` through Rust's test harness.
//!
//! Key details:
//! - Helpers run frontend checks over inline or multi-file PHP fixtures and assert reported diagnostics.

use elephc::lexer::tokenize;
use elephc::parser::parse;
use elephc::parser::parse_with_recovery;
use elephc::types;
use elephc::types::PhpType;
use elephc::fast_hash::FastSet as HashSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "error_tests/buffer_record_copy.rs"]
mod buffer_record_copy;
#[path = "error_tests/cell_widening.rs"]
mod cell_widening;

static TEST_PROJECT_ID: AtomicUsize = AtomicUsize::new(0);

/// Runs the full frontend pipeline (tokenize → parse → conditional → autoload → name-resolve → optimize → type-check)
/// on `src` and returns `Ok` if no errors were reported.
fn check_source(src: &str) -> Result<(), String> {
    check_source_with_defines(src, &[])
}

/// Like [`check_source`] but also applies conditional defines from `defines` before type-checking.
fn check_source_with_defines(src: &str, defines: &[&str]) -> Result<(), String> {
    check_source_with_defines_and_options(src, defines, types::CheckOptions::default())
}

/// Like [`check_source`] but type-checks with `--strict-locals` semantics.
///
/// Mirrors the same frontend pipeline so the only difference a strict-mode assertion can
/// observe is the `CheckOptions` handed to the checker.
fn check_source_strict(src: &str) -> Result<(), String> {
    check_source_with_defines_and_options(
        src,
        &[],
        types::CheckOptions {
            strict_locals: true,
            ..Default::default()
        },
    )
}

/// The frontend pipeline (tokenize → parse → conditional → autoload → name-resolve → optimize →
/// type-check) shared by every `check_source*` helper above, parameterized by the conditional
/// defines and the `CheckOptions` the two callers otherwise hand-duplicated. Keeping ONE copy of
/// this pipeline means [`check_source_with_defines`] and [`check_source_strict`] cannot drift out
/// of step with each other — the full suite exercising both is the proof they still agree.
/// Returns the host platform the locale prelude must be specialized for.
fn host_platform() -> elephc::codegen_support::platform::Platform {
    if cfg!(target_os = "macos") {
        elephc::codegen_support::platform::Platform::MacOS
    } else {
        elephc::codegen_support::platform::Platform::Linux
    }
}

/// Runs the frontend on `src` with the supplied defines and check options.
fn check_source_with_defines_and_options(
    src: &str,
    defines: &[&str],
    options: types::CheckOptions,
) -> Result<(), String> {
    let tokens = tokenize(src).map_err(|e| e.message.clone())?;
    let ast = parse(&tokens).map_err(|e| e.message.clone())?;
    let define_set: HashSet<String> = defines.iter().map(|define| (*define).to_string()).collect();
    let ast = elephc::conditional::apply(ast, &define_set);
    // Mirrors `source::finalize_physical_program`: `goto` is lowered per physical file.
    let ast = elephc::goto_lowering::lower_program(ast, "test.php")
        .map_err(|error| error.message.clone())?;
    let ast = elephc::autoload::collect_aliases(ast).map_err(|error| error.message)?;
    // Mirrors `pipeline::compile`: the hash prelude declares `HashContext` and the
    // `hash_*` context wrappers, and is injected between alias collection and name
    // resolution so a namespaced caller resolves to it. Without this the four
    // prelude-declared functions report `Undefined function` instead of their real
    // arity diagnostics. Injection is gated on usage, so no other test is affected.
    let mut prelude_inventory = elephc::optimize::reachability::PreludeInventory::new();
    let ast = elephc::hash_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::filter_prelude::inject_if_used(ast, &mut prelude_inventory);
    // The locale surface is a prelude too: without it `setlocale()` reports `Undefined
    // function` before its arity diagnostic can run.
    let locale_used = elephc::locale_prelude::program_uses_locale(&ast);
    let ast = elephc::locale_prelude::inject_if_used(ast, locale_used, host_platform());
    let ast = elephc::core_prelude::inject_if_used(ast, false, false, &mut prelude_inventory);
    let ast = elephc::parse_str_prelude::inject_if_used(ast, &[], &mut prelude_inventory);
    let ast = elephc::bcmath_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::random_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::testing_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::curl_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::xml_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::fileinfo_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::ftp_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::readline_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::pgsql_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::tokenizer_prelude::inject_if_used_with_web(ast, false, 134_217_728, false, &mut prelude_inventory);
    let ast = elephc::pcre_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::dom_html_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    // The curl prelude's OpenBaseDir guard reads ini_get/ini_set; the ini wrappers are
    // pay-for-use prelude functions the production pipeline injects for a program that
    // references them (here: through the curl prelude itself).
    let ast = elephc::opcache_prelude::inject_ini_wrappers(
        ast,
        elephc::web_prelude::PhpVersion::default(),
        &elephc::codegen_support::ini_overrides(),
        &mut prelude_inventory,
    );
    let ast = elephc::dom_modern_prelude::inject_if_used(
        ast,
        elephc::php_version::PhpVersion::default(),
        false,
        &mut prelude_inventory,
    );
    let ast = elephc::name_resolver::resolve(ast).map_err(|e| e.message.clone())?;
    // Mirrors `pipeline::compile`: the object-cast prelude is injected past name resolution,
    // so a `(object)` cast has the helper it is lowered to and a program that declares that
    // helper's own name is rejected here rather than reaching the checker as a duplicate.
    let ast = elephc::object_cast_prelude::inject_if_used(ast, &mut prelude_inventory)
        .map_err(|e| e.message.clone())?;
    // Mirrors `pipeline::compile`: `func_num_args`/`func_get_args`/`func_get_arg` are
    // desugared into a hidden variadic parameter plus plain PHP before the checker runs, so
    // their own diagnostics reach this harness instead of a bare `Undefined function`.
    let ast = elephc::func_args::desugar(ast).map_err(|e| e.message.clone())?;
    // Mirrors `pipeline::compile`: guard the direct `assert()` calls with `zend.assertions`.
    let ast = elephc::assertions::apply(ast);
    let ast = elephc::optimize::fold_constants(ast);
    // Mirrors `pipeline::compile`: checking runs to a generic-instantiation fixpoint. A generic
    // CLASS is instantiated by that driver, not by the checker, so a plain `check_with_options`
    // here would hand the checker a template and report `Unknown type: T` in place of whatever
    // the test is actually about.
    elephc::generics::monomorphize(ast, |program, bounds| {
        types::check_with_options_and_bounds(program, options, bounds)
    })
    .map_err(|e| e.message.clone())?;
    Ok(())
}

/// Checks source full for this module, with the PHP-divergent lints enabled.
fn check_source_full(src: &str) -> Result<elephc::types::CheckResult, elephc::errors::CompileError> {
    check_source_full_with(
        src,
        types::CheckOptions { lint: true, ..Default::default() },
    )
}

/// Checks source with caller-selected options, e.g. the default php-silent build.
fn check_source_full_with(
    src: &str,
    options: types::CheckOptions,
) -> Result<elephc::types::CheckResult, elephc::errors::CompileError> {
    let tokens = tokenize(src).map_err(|e| elephc::errors::CompileError::new(e.span, &e.message))?;
    let ast = parse(&tokens)?;
    let ast = elephc::autoload::collect_aliases(ast)?;
    let mut prelude_inventory = elephc::optimize::reachability::PreludeInventory::new();
    let ast = elephc::hash_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::filter_prelude::inject_if_used(ast, &mut prelude_inventory);
    // The locale surface is a prelude too: without it `setlocale()` reports `Undefined
    // function` before its arity diagnostic can run.
    let locale_used = elephc::locale_prelude::program_uses_locale(&ast);
    let ast = elephc::locale_prelude::inject_if_used(ast, locale_used, host_platform());
    let ast = elephc::core_prelude::inject_if_used(ast, false, false, &mut prelude_inventory);
    let ast = elephc::bcmath_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::random_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::testing_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::curl_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::xml_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::fileinfo_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::ftp_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::readline_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::pgsql_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::tokenizer_prelude::inject_if_used_with_web(ast, false, 134_217_728, false, &mut prelude_inventory);
    let ast = elephc::pcre_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::dom_html_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::dom_modern_prelude::inject_if_used(
        ast,
        elephc::php_version::PhpVersion::default(),
        false,
        &mut prelude_inventory,
    );
    let ast = elephc::name_resolver::resolve(ast)?;
    let ast = elephc::object_cast_prelude::inject_if_used(ast, &mut prelude_inventory)?;
    let ast = elephc::func_args::desugar(ast)?;
    // Mirrors `pipeline::compile`: guard the direct `assert()` calls with `zend.assertions`.
    let ast = elephc::assertions::apply(ast);
    let ast = elephc::optimize::fold_constants(ast);
    let (_, result) = elephc::generics::monomorphize(ast, |program, bounds| {
        types::check_with_options_and_bounds(program, options, bounds)
    })?;
    Ok(result)
}

/// Resolves files error for this module.
fn resolve_files_error(
    files: &[(&str, &str)],
    main_file: &str,
) -> elephc::errors::CompileError {
    let id = TEST_PROJECT_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("elephc_error_test_{}_{}", std::process::id(), id));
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

    let result = (|| -> Result<(), elephc::errors::CompileError> {
        let tokens = tokenize(&source)?;
        let ast = parse(&tokens)?;
        let _ = elephc::resolver::resolve(ast, base_dir)?;
        Ok(())
    })();

    let _ = fs::remove_dir_all(&dir);
    result.expect_err("expected resolve to fail")
}

/// Verifies expect error.
fn expect_error(src: &str, expected_substr: &str) {
    match check_source(src) {
        Ok(_) => panic!(
            "Expected error containing '{}', but got Ok",
            expected_substr
        ),
        Err(msg) => {
            assert!(
                msg.contains(expected_substr),
                "Error '{}' doesn't contain '{}'",
                msg,
                expected_substr,
            );
        }
    }
}

/// Verifies expect error under an explicit PHP compatibility profile, for a diagnostic that
/// only exists on that profile (an 8.6 built-in name, say). The profile is thread-local, so it
/// is restored to the default before returning.
fn expect_error_with_php_version(
    src: &str,
    expected_substr: &str,
    php_version: elephc::php_version::PhpVersion,
) {
    elephc::codegen::set_compile_profile(php_version, false);
    let result = check_source(src);
    elephc::codegen::set_compile_profile(elephc::php_version::PhpVersion::default(), false);
    match result {
        Ok(_) => panic!("Expected error containing '{}', but got Ok", expected_substr),
        Err(msg) => assert!(
            msg.contains(expected_substr),
            "Error '{}' doesn't contain '{}'",
            msg,
            expected_substr,
        ),
    }
}

/// Verifies a snippet that php accepts is accepted by the checker too.
///
/// Used where this test once pinned a compile-time refusal that the checker no longer makes:
/// `php -n` accepts the program and reports any problem only when it runs, so the compiler must
/// compile it and leave the failure (if there is one) to run time. `former_diagnostic` is the
/// message the refusal used to carry, kept for traceability.
fn expect_php_accepts(src: &str, former_diagnostic: &str) {
    if let Err(msg) = check_source(src) {
        panic!(
            "php accepts this program, but the checker refused it ({msg}); it used to say '{former_diagnostic}'"
        );
    }
}

/// Verifies a snippet fails under `--strict-locals` with the given substring.
fn expect_error_strict(src: &str, expected_substr: &str) {
    match check_source_strict(src) {
        Ok(_) => panic!(
            "Expected --strict-locals error containing '{}', but got Ok",
            expected_substr
        ),
        Err(msg) => {
            assert!(
                msg.contains(expected_substr),
                "--strict-locals error '{}' doesn't contain '{}'",
                msg,
                expected_substr,
            );
        }
    }
}

/// Verifies that a snippet type-checks without any diagnostic.
///
/// Used for regressions where checker acceptance is itself the contract; runtime
/// behavior is covered separately by focused codegen tests when applicable.
fn expect_no_error(src: &str) {
    if let Err(msg) = check_source(src) {
        panic!("Expected source to type-check, but got error: {}", msg);
    }
}

/// Verifies that a snippet type-checks under `--strict-locals`.
///
/// The mirror of [`expect_error_strict`], for the shapes whose acceptance must be
/// MODE-INDEPENDENT: `--strict-locals` only tightens the two permissive retype shapes, so a
/// construct that never went through them has to be accepted in both modes. Without this helper
/// such a claim could only be pinned in permissive mode, where it proves nothing about the flag.
fn expect_no_error_strict(src: &str) {
    if let Err(msg) = check_source_strict(src) {
        panic!(
            "Expected source to type-check under --strict-locals, but got error: {}",
            msg
        );
    }
}

/// Verifies expect warning.
fn expect_warning(src: &str, expected_substr: &str) {
    let result = check_source_full(src).expect("expected source to type-check");
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.message.contains(expected_substr)),
        "Warnings {:?} do not contain '{}'",
        result
            .warnings
            .iter()
            .map(|warning| warning.message.clone())
            .collect::<Vec<_>>(),
        expected_substr,
    );
}

/// Verifies expect no warning.
fn expect_no_warning(src: &str, unexpected_substr: &str) {
    let result = check_source_full(src).expect("expected source to type-check");
    assert!(
        !result
            .warnings
            .iter()
            .any(|warning| warning.message.contains(unexpected_substr)),
        "Warnings {:?} unexpectedly contain '{}'",
        result
            .warnings
            .iter()
            .map(|warning| warning.message.clone())
            .collect::<Vec<_>>(),
        unexpected_substr,
    );
}

macro_rules! expect_builtin_arity_error {
    ($test_name:ident, $src:expr, $expected:expr) => {
        /// Verifies the builtin arity diagnostic supplied by this fixture.
        #[test]
        fn $test_name() {
            expect_error($src, $expected);
        }
    };
}

/// Like [`expect_builtin_arity_error`] for a diagnostic only `--strict-locals` keeps: php throws it at run time.
macro_rules! expect_builtin_strict_error {
    ($test_name:ident, $src:expr, $expected:expr) => {
        /// Verifies the strict-mode refusal supplied by this fixture.
        #[test]
        fn $test_name() {
            expect_error_strict($src, $expected);
        }
    };
}

/// Verifies resolver error.
fn resolver_error(src: &str) -> elephc::errors::CompileError {
    resolve_main_source(src).expect_err("expected resolver to fail")
}

/// Verifies that the include resolver accepts `src`, e.g. an `include`/`require` whose path is
/// only known at run time.
fn resolver_ok(src: &str) {
    if let Err(err) = resolve_main_source(src) {
        panic!("Expected the resolver to accept the source, but got error: {}", err.message);
    }
}

/// Runs the include resolver over `src` as the main file of a throwaway project directory.
fn resolve_main_source(src: &str) -> Result<(), elephc::errors::CompileError> {
    let id = TEST_PROJECT_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "elephc_resolver_err_{}_{}",
        std::process::id(),
        id
    ));
    fs::create_dir_all(&dir).unwrap();
    let main_path = dir.join("main.php");
    fs::write(&main_path, src).unwrap();

    let result = (|| -> Result<(), elephc::errors::CompileError> {
        let tokens = tokenize(src)?;
        let ast = parse(&tokens)?;
        let ast = elephc::magic_constants::substitute_file_and_scope_constants(ast, &main_path);
        let _ = elephc::resolver::resolve(ast, &dir)?;
        Ok(())
    })();

    let _ = fs::remove_dir_all(&dir);
    result
}

#[path = "support/locals_retype_fixtures.rs"]
mod locals_retype_fixtures;
#[path = "error_tests/syntax.rs"]
mod syntax;
#[path = "error_tests/recovery.rs"]
mod recovery;
#[path = "error_tests/warnings.rs"]
mod warnings;
#[path = "error_tests/core_symbols.rs"]
mod core_symbols;
#[path = "error_tests/type_system.rs"]
mod type_system;
#[path = "error_tests/reference_detach.rs"]
mod reference_detach;
#[path = "error_tests/loop_counter_bindings.rs"]
mod loop_counter_bindings;
#[path = "error_tests/exceptions_enums_magic.rs"]
mod exceptions_enums_magic;
#[path = "error_tests/classes_traits.rs"]
mod classes_traits;
#[path = "error_tests/property_default_scope.rs"]
mod property_default_scope;
#[path = "error_tests/generics_review.rs"]
mod generics_review;
#[path = "error_tests/typed_object_arrays.rs"]
mod typed_object_arrays;
#[path = "error_tests/declared_map_loops.rs"]
mod declared_map_loops;
#[path = "error_tests/list_hash_param_binding.rs"]
mod list_hash_param_binding;
#[path = "error_tests/extensions.rs"]
mod extensions;
#[path = "error_tests/buffer_merges.rs"]
mod buffer_merges;
#[path = "error_tests/data_widths.rs"]
mod data_widths;
#[path = "error_tests/strict_php.rs"]
mod strict_php;
#[path = "error_tests/math_builtins.rs"]
mod math_builtins;
#[path = "error_tests/random.rs"]
mod random;
#[path = "error_tests/bcmath_number.rs"]
mod bcmath_number;
#[path = "error_tests/string_builtins.rs"]
mod string_builtins;
#[path = "error_tests/parse_str.rs"]
mod parse_str;
#[path = "error_tests/reference_arrays.rs"]
mod reference_arrays;
#[path = "error_tests/mbstring.rs"]
mod mbstring;
#[path = "error_tests/io_builtins/mod.rs"]
mod io_builtins;
#[path = "error_tests/array_builtins.rs"]
mod array_builtins;
#[path = "error_tests/nested_write_review.rs"]
mod nested_write_review;
#[path = "error_tests/registry_arity.rs"]
mod registry_arity;
#[path = "error_tests/ini_config.rs"]
mod ini_config;
#[path = "error_tests/memory_metrics.rs"]
mod memory_metrics;
#[path = "error_tests/time_limit.rs"]
mod time_limit;
#[path = "error_tests/assert.rs"]
mod assert;
#[path = "error_tests/callables.rs"]
mod callables;
#[path = "error_tests/never.rs"]
mod never;
#[path = "error_tests/spl_builtins.rs"]
mod spl_builtins;
#[path = "error_tests/misc.rs"]
mod misc;
#[path = "error_tests/narrowing.rs"]
mod narrowing;
#[path = "error_tests/nullable_fallback_flow.rs"]
mod nullable_fallback_flow;
#[path = "error_tests/image.rs"]
mod image;
#[path = "error_tests/mysqli.rs"]
mod mysqli;

/// `ext/curl` prelude diagnostics: `CurlHandle`'s object model and the `curl_*`
/// wrappers' argument contracts.
#[path = "error_tests/curl.rs"]
mod curl;

/// `ext/xml` / `ext/xmlwriter` prelude diagnostics: `XMLParser`'s object model, the
/// wrappers' argument contracts and `xml_parse_into_struct()`'s output requirements.
#[path = "error_tests/xml.rs"]
mod xml;
#[path = "error_tests/tokenizer.rs"]
mod tokenizer;

// --- Iterator-related errors ---

/// A by-value `foreach` over a plain object walks its accessible properties, as in php, so it is
/// accepted; a by-reference walk over a plain object outside its declaring scope is still rejected.
#[test]
fn test_foreach_over_plain_object_by_value_is_accepted_by_reference_rejected() {
    expect_no_error(
        "<?php class Plain { public int $x = 1; } foreach (new Plain() as $v) { echo $v; }",
    );
    expect_error(
        "<?php class Plain { public int $x = 1; } $o = new Plain(); foreach ($o as &$v) { echo $v; }",
        "foreach over object requires Plain to implement Iterator",
    );
}

/// Verifies the error diagnostic for iterator cannot be redeclared.
#[test]
fn test_error_iterator_cannot_be_redeclared() {
    expect_error(
        "<?php interface Iterator { public function current(): mixed; }",
        "Cannot redeclare built-in interface: Iterator",
    );
}

/// Verifies the error diagnostic for iterator aggregate cannot be redeclared.
#[test]
fn test_error_iterator_aggregate_cannot_be_redeclared() {
    expect_error(
        "<?php interface IteratorAggregate { public function getIterator(): Iterator; }",
        "Cannot redeclare built-in interface: IteratorAggregate",
    );
}

/// Verifies an undeclared `Iterator::current()` return is a DEPRECATION, not an error.
///
/// `Iterator::current(): mixed` is one of the return types PHP 8.1 declared TENTATIVELY: `php -n`
/// 8.5 runs this class and prints "Return type of Bad::current() should either be compatible with
/// Iterator::current(): mixed, or the #[\ReturnTypeWillChange] attribute should be used to
/// temporarily suppress the notice". Refusing it outright is what stopped `Twig\Node\Node` — and
/// with it every Twig node class — from registering at all.
#[test]
fn test_error_iterator_method_requires_declared_return_type() {
    let source = "<?php
class Bad implements Iterator {
    public function current() { return 1; }
    public function key(): mixed { return 0; }
    public function next(): void {}
    public function valid(): bool { return true; }
    public function rewind(): void {}
}";
    expect_no_error(source);
    expect_warning(
        source,
        "Return type of Bad::current() should either be compatible with Iterator::current(): mixed",
    );
}

/// Verifies `#[\ReturnTypeWillChange]` suppresses the tentative-return deprecation, as in PHP.
///
/// Silencing the notice is the whole of what the attribute does: it does NOT make an undeclared
/// return legal against a userland parent, which is why acceptance is decided by the declaring
/// interface instead.
#[test]
fn test_return_type_will_change_suppresses_the_tentative_notice() {
    let source = r"<?php
class Ok implements Iterator {
    #[\ReturnTypeWillChange]
    public function current() { return 1; }
    public function key(): mixed { return 0; }
    public function next(): void {}
    public function valid(): bool { return true; }
    public function rewind(): void {}
}";
    expect_no_error(source);
    expect_no_warning(source, "should either be compatible with");
}

/// Tentative interface validation does not repeat for an already checked source hierarchy.
#[test]
fn test_tentative_notice_inherited_source_contract_is_not_repeated() {
    let source = r"<?php
class NoticeParent implements Countable {
    #[\ReturnTypeWillChange]
    public function count() { return 1; }
}
class NoticeChild extends NoticeParent {}
class NoticeGrandchild extends NoticeChild implements Countable {}
class NoticeOverride extends NoticeParent {
    public function count() { return 2; }
}
";
    expect_no_error(source);
    expect_no_warning(source, "should either be compatible with");
}

/// A new interface checks the actual inherited method's attributes, as php-src does.
#[test]
fn test_tentative_notice_new_interface_reads_inherited_attributes() {
    let source = r"<?php
class NoticePlainParent {
    #[\ReturnTypeWillChange]
    public function count() { return 1; }
}
class NoticeAddsInterface extends NoticePlainParent implements Countable {}
";
    expect_no_error(source);
    expect_no_warning(source, "should either be compatible with");
}

/// A missing declaration still warns at its actual owner, without one notice per descendant.
#[test]
fn test_tentative_notice_names_the_declaring_method_once() {
    let source = "<?php
class NoticeBareParent { public function count() { return 1; } }
class NoticeFirstInterface extends NoticeBareParent implements Countable {}
class NoticeDescendant extends NoticeFirstInterface {}
";
    let result = check_source_full(source).expect("valid tentative implementation");
    let notices: Vec<_> = result
        .warnings
        .iter()
        .filter(|warning| warning.message.contains("should either be compatible with"))
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].message.starts_with("Return type of NoticeBareParent::count()"));
}

/// The attribute does not weaken a newly introduced userland return contract.
#[test]
fn test_tentative_notice_attribute_does_not_waive_userland_contract() {
    expect_error(
        r"<?php
interface NoticeStrictContract { public function count(): int; }
class NoticeStrictParent {
    #[\ReturnTypeWillChange]
    public function count() { return 1; }
}
class NoticeStrictChild extends NoticeStrictParent implements NoticeStrictContract {}
",
        "without declaring a compatible return type",
    );
}

/// Verifies the error diagnostic for iterator method rejects incompatible return type.
#[test]
fn test_error_iterator_method_rejects_incompatible_return_type() {
    expect_error(
        "<?php
class Bad implements Iterator {
    public function current(): mixed { return 1; }
    public function key(): mixed { return 0; }
    public function next(): void {}
    public function valid(): int { return 1; }
    public function rewind(): void {}
}",
        "Cannot implement interface method Bad::valid with incompatible return type int",
    );
}

// --- Generator-related errors ---

/// Verifies the error diagnostic for generator cannot be redeclared.
#[test]
fn test_error_generator_cannot_be_redeclared() {
    expect_error(
        "<?php class Generator { public function current(): mixed { return null; } }",
        "Cannot redeclare built-in class: Generator",
    );
}

/// Verifies the error diagnostic for yield outside function.
#[test]
fn test_error_yield_outside_function() {
    expect_error(
        "<?php yield 1;",
        "yield can only be used inside a function or method body",
    );
}

/// Verifies the error diagnostic for yield outside function in pipe value.
#[test]
fn test_error_yield_outside_function_in_pipe_value() {
    expect_error(
        "<?php function id($v) { return $v; } $x = (yield 1) |> id(...);",
        "yield can only be used inside a function or method body",
    );
}

/// Verifies the error diagnostic for yield outside function in pipe callable.
#[test]
fn test_error_yield_outside_function_in_pipe_callable() {
    expect_error(
        "<?php $x = 1 |> (yield 2);",
        "yield can only be used inside a function or method body",
    );
}

/// Verifies the error diagnostic for yield from outside function.
#[test]
fn test_error_yield_from_outside_function() {
    expect_error(
        "<?php yield from [1, 2, 3];",
        "yield can only be used inside a function or method body",
    );
}

/// Verifies the error diagnostic for yield from rejects non generator call.
#[test]
fn test_error_yield_from_rejects_non_generator_call() {
    expect_error(
        "<?php
function not_gen(): int { return 1; }
function gen() { yield from not_gen(); }
",
        "yield from expects an array or Traversable, got int",
    );
}

#[path = "error_tests/fileinfo.rs"]
mod fileinfo;

#[path = "error_tests/filter.rs"]
mod filter;

#[path = "error_tests/ftp.rs"]
mod ftp;
#[path = "error_tests/readline.rs"]
mod readline;

#[path = "error_tests/pgsql.rs"]
mod pgsql;
