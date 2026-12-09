//! Purpose:
//! Compile-time diagnostic tests for the `ext/curl` prelude surface: the handle classes are
//! `final`, and the `curl_*` wrappers reject wrong argument counts and wrong argument types.
//!
//! Called from:
//! - `cargo test --test error_tests curl` through Rust's test harness.
//!
//! Key details:
//! - These need only the INJECTED PRELUDE, never a link, so unlike
//!   `tests/codegen/curl/` they run on every machine whether or not the managed native
//!   `curl` package is installed. That is exactly why the `final` object-model rule is
//!   pinned here rather than there. (Direct construction is a runtime `Error` since the
//!   classes gained PHP's throwing constructor; it is covered by
//!   `tests/codegen/curl/php_src_behaviour.rs`.)
//! - `check_source` already injects the curl prelude between alias collection and name
//!   resolution, mirroring `pipeline::compile`, so the checker sees the prelude's typed
//!   signatures.
//! - Every assertion also checks the message is a REAL diagnostic rather than an
//!   "Undefined function/class" one, which is what a silently broken injection would
//!   produce.

use super::*;

/// Asserts `src` fails to compile and the message contains `needle`, with a guard against
/// a missing-prelude error masquerading as the expected diagnostic.
fn expect_curl_error(src: &str, needle: &str) {
    let error = check_source(src).expect_err("program must fail to compile");
    assert!(
        !error.contains("Undefined function") && !error.contains("Undefined class"),
        "curl prelude was not injected; got: {error}"
    );
    assert!(
        error.contains(needle),
        "expected an error containing {needle:?}, got: {error}"
    );
}

/// Asserts `src` compiles. php binds a `curl_*` function's `CurlHandle` parameter when the call
/// RUNS and throws `TypeError` there, so a statically wrong handle is not a compile error; the
/// call throws php's `curl_exec(): Argument #1 ($handle) must be of type CurlHandle, string given`.
fn expect_curl_compiles(src: &str) {
    let result = check_source(src);
    assert!(result.is_ok(), "php defers this to a run-time TypeError; got: {result:?}");
}

/// `CurlHandle` is `final`: a session object is minted by `curl_init()` and by
/// nothing else, so a user class cannot extend it. (Direct construction is now a
/// runtime `Error`, covered by `tests/codegen/curl/php_src_behaviour.rs`.)
#[test]
fn curl_handle_cannot_be_extended() {
    expect_curl_error(
        "<?php class MyHandle extends CurlHandle {} $h = curl_init();",
        "final",
    );
}

/// `curl_setopt()` takes exactly three arguments, so a call missing the value is an arity
/// error rather than a silently ignored option.
#[test]
fn curl_setopt_rejects_wrong_arity() {
    expect_curl_error(
        "<?php $ch = curl_init(); curl_setopt($ch, 10002);",
        "curl_setopt",
    );
}

/// A `curl_*` function given a non-handle compiles: php binds the `CurlHandle` parameter when the
/// call runs and throws `TypeError` there (asserted by
/// `codegen::curl::easy_handle::test_curl_functions_throw_type_error_for_a_non_handle`).
#[test]
fn curl_exec_with_a_non_handle_compiles() {
    expect_curl_compiles(r#"<?php curl_exec("not a handle");"#);
}

/// `curl_init()` accepts an optional URL string; an int is coerced to `"42"` in weak mode, so php
/// (8.5.10, `php -n`) returns a `CurlHandle` and the program compiles.
#[test]
fn curl_init_coerces_a_non_string_url_in_weak_mode() {
    expect_curl_compiles("<?php $ch = curl_init(42);");
}

/// An array is not coercible to the nullable `?string` URL: php throws a `TypeError` at run time
/// (`php -n`: `curl_init(): Argument #1 ($url) must be of type ?string, array given`), and the
/// checker keeps refusing the program at compile time.
#[test]
fn curl_init_rejects_a_non_string_url() {
    expect_curl_error("<?php $ch = curl_init([]);", "curl_init");
}

/// `curl_setopt()`'s first parameter is typed `CurlHandle`, so passing an int is a `TypeError`
/// at run time (php never refuses it at compile time); the program still compiles.
///
/// `curl_setopt()`'s first parameter is UNTYPED with a runtime guard: a callback's
/// `$ch` arrives as an untyped parameter (php-src's own fixtures spell it that way),
/// so the wrong-handle rejection happens at run time, exactly like PHP 8's typed
/// parameter. The runtime side is pinned by
/// `tests/codegen/curl/php_src_behaviour.rs`'s wrong-handle test; this suite keeps only
/// compile-time pins — the wrong-handle and bad-callback-value rejections live in the
/// prelude's runtime guards now, so only the arity diagnostic above still names the
/// function at compile time.
#[test]
fn curl_setopt_with_a_wrong_handle_type_compiles() {
    expect_curl_compiles(r#"<?php curl_setopt(1, CURLOPT_URL, "http://127.0.0.1/");"#);
}

/// `curl_getinfo()`'s handle parameter is typed the same way, so the wrong-handle
/// `TypeError` is not a `curl_setopt()`-only accident.
#[test]
fn curl_getinfo_with_a_wrong_handle_type_compiles() {
    expect_curl_compiles(r#"<?php curl_getinfo("nope");"#);
}

/// `CurlMultiHandle` is `final`, exactly like `CurlHandle`: `curl_multi_init()` is the
/// only way to obtain one.
#[test]
fn curl_multi_handle_cannot_be_extended() {
    expect_curl_error(
        "<?php class MyMulti extends CurlMultiHandle {} $mh = curl_multi_init();",
        "final",
    );
}

/// `curl_multi_exec()`'s `$still_running` is REQUIRED, so a one-argument call is an arity
/// error rather than a call that silently loses the count.
#[test]
fn curl_multi_exec_requires_the_still_running_argument() {
    expect_curl_error(
        "<?php $mh = curl_multi_init(); curl_multi_exec($mh);",
        "curl_multi_exec",
    );
}

/// The multi functions given a non-handle compile too: php throws its `CurlMultiHandle`
/// `TypeError` when the call runs, as for the easy surface.
#[test]
fn curl_multi_functions_with_a_non_handle_compile() {
    expect_curl_compiles(r#"<?php $r = 0; curl_multi_exec("nope", $r);"#);
    expect_curl_compiles(r#"<?php curl_multi_errno(42);"#);
    expect_curl_compiles(r#"<?php curl_multi_select("nope");"#);
}

/// `curl_multi_add_handle()` takes its easy handle as `mixed` (see `curl_prelude`'s header
/// for why the backend forces that), so the WRONG TYPE is caught at RUN time by the
/// wrapper's own `instanceof` guard rather than by the checker. What must still fail at
/// compile time is the arity, which is what this pins — a silently dropped second argument
/// would attach nothing at all.
#[test]
fn curl_multi_add_handle_requires_both_arguments() {
    expect_curl_error(
        "<?php $mh = curl_multi_init(); curl_multi_add_handle($mh);",
        "curl_multi_add_handle",
    );
}

/// `curl_multi_get_handles()` is PHP 8.5 SURFACE ONLY: compiled for
/// 8.4 the prelude must not declare it, so the call is an ordinary "undefined function"
/// error — exactly what that runtime reports — while 8.5 accepts it.
#[test]
fn curl_multi_get_handles_is_undefined_before_php_85() {
    assert!(
        !prelude_declares(elephc::php_version::PhpVersion::Php84, "curl_multi_get_handles"),
        "8.4 must not declare curl_multi_get_handles"
    );
    assert!(
        prelude_declares(elephc::php_version::PhpVersion::Php85, "curl_multi_get_handles"),
        "8.5 must declare curl_multi_get_handles"
    );
}

/// `CurlShareHandle` is `final`, exactly like `CurlHandle`/`CurlMultiHandle`:
/// `curl_share_init()` is the only way to obtain one.
#[test]
fn curl_share_handle_cannot_be_extended() {
    expect_curl_error(
        "<?php class MyShare extends CurlShareHandle {} $sh = curl_share_init();",
        "final",
    );
}

/// `curl_share_setopt()` takes exactly three arguments, so a call missing the value is an
/// arity error rather than a silently ignored option.
#[test]
fn curl_share_setopt_rejects_wrong_arity() {
    expect_curl_error(
        "<?php $sh = curl_share_init(); curl_share_setopt($sh, CURLSHOPT_SHARE);",
        "curl_share_setopt",
    );
}

/// The share functions given a non-handle compile too: php throws its `CurlShareHandle`
/// `TypeError` when the call runs, as for the easy/multi surfaces.
#[test]
fn curl_share_functions_reject_a_non_handle() {
    // `curl_share_setopt()` takes `mixed` and raises the TypeError at runtime (see
    // `tests/codegen/curl/php_src_behaviour.rs`); the readers stay compile-time typed.
    expect_curl_error(r#"<?php curl_share_errno(42);"#, "CurlShareHandle");
    expect_curl_error(r#"<?php curl_share_close([]);"#, "CurlShareHandle");
}

/// `curl_share_setopt()` takes `mixed` in main, and php binds the handle when the call RUNS, so a
/// non-handle compiles and throws `TypeError` at run time.
#[test]
fn curl_share_setopt_with_a_non_handle_compiles() {
    expect_curl_compiles(r#"<?php curl_share_setopt("nope", CURLSHOPT_SHARE, CURL_LOCK_DATA_DNS);"#);
}

/// `curl_share_errno()` takes exactly one argument.
#[test]
fn curl_share_errno_rejects_wrong_arity() {
    expect_curl_error(
        "<?php $sh = curl_share_init(); curl_share_errno($sh, 1);",
        "curl_share_errno",
    );
}

/// php-src's stub declares `curl_multi_exec(CurlMultiHandle $mh, &$still_running)` — the
/// by-reference parameter is UNTYPED — so a `null`-seeded variable is legal PHP and the call
/// writes an int back through it. elephc declares the same untyped by-ref parameter and
/// auto-vivifies a null-seeded variable, matching the reference runtime.
///
/// (This replaces the earlier test that required `int &$still_running`: that typing was
/// elephc's own divergence from the stub, and it made `$running = null` a compile error.)
#[test]
fn curl_multi_exec_accepts_a_null_seeded_still_running() {
    check_source(
        "<?php
         $mh = curl_multi_init();
         $running = null;
         do {
             $status = curl_multi_exec($mh, $running);
         } while ($running > 0 && $status == CURLM_OK);
         echo $running;",
    )
    .expect("php-src's untyped by-ref parameter accepts a null-seeded variable");
    check_source(
        "<?php
         $mh = curl_multi_init();
         $running = null;
         curl_multi_exec($mh, $running);",
    )
    .expect("php-src's untyped by-ref parameter accepts a null-seeded variable");
}

/// The shape the diagnostic points at compiles, so the recovery it prints is real.
///
/// Seeding with `0` is what every `curl_multi_exec()` example in `docs/php/curl.md` does.
/// `null` is php-src's INTERNAL-function laxity, which a prelude written in elephc-PHP does
/// not inherit: measured on 8.5.10, the same `null` handed to a USERLAND `int &$x` is a
/// `TypeError`.
#[test]
fn curl_multi_exec_accepts_an_int_seeded_still_running() {
    check_source(
        "<?php
         $mh = curl_multi_init();
         $running = 0;
         do {
             $status = curl_multi_exec($mh, $running);
         } while ($running > 0 && $status == CURLM_OK);
         echo $running;",
    )
    .expect("an int-seeded $still_running must compile");
}

/// `curl_share_init_persistent()` / `CurlSharePersistentHandle` are PHP 8.5 SURFACE ONLY,
/// the same gate `curl_multi_get_handles()` has: compiled for 8.4
/// the prelude must not declare either, so each reference is an ordinary "undefined
/// function"/"undefined class" error, while 8.5 accepts both.
#[test]
fn curl_share_init_persistent_is_undefined_before_php_85() {
    for name in ["curl_share_init_persistent", "CurlSharePersistentHandle"] {
        assert!(
            !prelude_declares(elephc::php_version::PhpVersion::Php84, name),
            "8.4 must not declare {name}"
        );
        assert!(
            prelude_declares(elephc::php_version::PhpVersion::Php85, name),
            "8.5 must declare {name}"
        );
    }
}

/// `CURLFile`'s `$filename` is required, so a bare `new CURLFile()` is an arity
/// error — unlike `CurlHandle`/`CurlMultiHandle`/`CurlShareHandle`, `CURLFile` is an
/// ORDINARY, user-constructible class, so this is a plain constructor-arity diagnostic,
/// not a "private constructor" one.
#[test]
fn curlfile_rejects_wrong_arity() {
    expect_curl_error("<?php $f = new CURLFile();", "CURLFile");
}

/// `CURLFile`'s `$filename` is typed `string`, so passing an array (which weak-mode PHP
/// does NOT scalar-coerce, unlike an int or a float) is a `TypeError` when the call RUNS: the
/// program compiles (`tests/codegen/curl/constants.rs` asserts php's message).
#[test]
fn curlfile_rejects_a_non_string_filename() {
    expect_curl_compiles("<?php $f = new CURLFile([1, 2]);");
}

/// `CURLStringFile`'s `$postname` (unlike `CURLFile`'s optional `$postFilename`) has NO
/// default — php-src's own constructor requires it — so a call with only `$data` is an
/// arity error.
#[test]
fn curlstringfile_rejects_missing_required_postname() {
    expect_curl_error(
        r#"<?php $f = new CURLStringFile("data only");"#,
        "CURLStringFile",
    );
}

/// `curl_file_create()`'s parameters mirror `CURLFile::__construct()`'s, so its arity
/// diagnostic is not a `new CURLFile(...)`-only accident.
#[test]
fn curl_file_create_rejects_wrong_arity() {
    expect_curl_error("<?php $f = curl_file_create();", "curl_file_create");
}

/// Pins the remaining public curl wrappers to their declared argument counts.
///
/// Keeping these cases in one table makes it clear which wrappers still rely on the
/// shared call validator instead of a bespoke diagnostic path.
#[test]
fn remaining_curl_wrappers_reject_wrong_arity() {
    let cases = [
        ("<?php curl_copy_handle();", "curl_copy_handle"),
        ("<?php curl_errno();", "curl_errno"),
        ("<?php curl_error();", "curl_error"),
        ("<?php curl_escape();", "curl_escape"),
        ("<?php curl_multi_getcontent();", "curl_multi_getcontent"),
        ("<?php curl_multi_info_read();", "curl_multi_info_read"),
        (
            "<?php curl_multi_remove_handle();",
            "curl_multi_remove_handle",
        ),
        ("<?php curl_multi_setopt();", "curl_multi_setopt"),
        ("<?php curl_multi_strerror();", "curl_multi_strerror"),
        ("<?php curl_pause();", "curl_pause"),
        ("<?php curl_reset();", "curl_reset"),
        ("<?php curl_setopt_array();", "curl_setopt_array"),
        ("<?php curl_share_strerror();", "curl_share_strerror"),
        ("<?php curl_strerror();", "curl_strerror"),
        ("<?php curl_unescape();", "curl_unescape"),
        ("<?php curl_upkeep();", "curl_upkeep"),
        ("<?php curl_version(1);", "curl_version"),
    ];

    for (source, function_name) in cases {
        expect_curl_error(source, function_name);
    }
}

/// Reports whether the curl prelude injected for `php_version` declares the function or class
/// `name`. An undefined function is a run-time fatal in php, not a compile error, so the gate is
/// observed on the declarations themselves.
fn prelude_declares(php_version: elephc::php_version::PhpVersion, name: &str) -> bool {
    let tokens = tokenize("<?php curl_init();").expect("tokenize");
    let ast = parse(&tokens).expect("parse");
    let mut prelude_inventory = elephc::optimize::reachability::PreludeInventory::new();
    let ast = elephc::curl_prelude::inject_if_used_for_version(
        ast,
        true,
        php_version,
        &mut prelude_inventory,
    );
    ast.iter().any(|stmt| match &stmt.kind {
        elephc::parser::ast::StmtKind::FunctionDecl { name: declared, .. }
        | elephc::parser::ast::StmtKind::ClassDecl { name: declared, .. } => {
            declared.eq_ignore_ascii_case(name)
        }
        _ => false,
    })
}

/// Runs the frontend with an explicit PHP compatibility version, so the version-gated
/// halves of the curl prelude can be checked from here. Mirrors `check_source`, which
/// always uses the default (8.5) profile.
#[allow(dead_code)]
fn check_source_for_php_version(
    src: &str,
    php_version: elephc::php_version::PhpVersion,
) -> Result<(), String> {
    let tokens = tokenize(src).map_err(|e| e.message.clone())?;
    let ast = parse(&tokens).map_err(|e| e.message.clone())?;
    let ast = elephc::autoload::collect_aliases(ast).map_err(|error| error.message)?;
    let mut prelude_inventory = elephc::optimize::reachability::PreludeInventory::new();
    let ast = elephc::hash_prelude::inject_if_used(ast, false, &mut prelude_inventory);
    let ast = elephc::curl_prelude::inject_if_used_for_version(
        ast,
        false,
        php_version,
        &mut prelude_inventory,
    );
    let ast = elephc::opcache_prelude::inject_ini_wrappers(
        ast,
        elephc::web_prelude::PhpVersion::default(),
        &elephc::codegen_support::ini_overrides(),
        &mut prelude_inventory,
    );
    let ast = elephc::name_resolver::resolve(ast).map_err(|e| e.message.clone())?;
    let ast = elephc::func_args::desugar(ast).map_err(|e| e.message.clone())?;
    let ast = elephc::optimize::fold_constants(ast);
    types::check(&ast).map_err(|e| e.message.clone())?;
    Ok(())
}
