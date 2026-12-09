//! Purpose:
//! End-to-end proof that `ext/curl` integer constants are real, stable PHP values.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext curl` through Rust's test harness.
//!
//! Key details:
//! - `CURLOPT_URL` is one of the four frozen constant prefixes
//!   (`src/curl_prelude/detect.rs`), so merely mentioning it still injects the curl
//!   prelude and links the `elephc_curl` bridge, which in turn needs the managed native
//!   `curl`/`openssl`/`zlib` archives — hence the same `skip_without_curl_native` gate the
//!   rest of `tests/codegen/curl/` uses. That linkage is a side effect of *detection*, not
//!   of the constant itself: the constant's VALUE is a compile-time literal from
//!   `crate::types::curl_constants::CURL_INT_CONSTANTS`, resolved without ever touching
//!   libcurl at runtime (see the module doc comment on `src/types/curl_constants.rs`).

use crate::support::*;

/// `CURLOPT_URL` resolves to its frozen libcurl value (10002) and stays that value across
/// compilations — the constant is a baked literal, not something read from the linked
/// libcurl at runtime.
#[test]
fn curlopt_url_is_defined_and_stable() {
    if skip_without_curl_native("curlopt_url_is_defined_and_stable") {
        return;
    }
    let out = compile_and_run("<?php echo CURLOPT_URL;");
    let expected = 10002;
    assert_eq!(out, expected.to_string());
}

/// `CURLOPT_BINARYTRANSFER` is deprecated since PHP 8.4: a read raises php-src's message and
/// still yields 19914.
#[test]
fn curlopt_binarytransfer_read_deprecation() {
    if skip_without_curl_native("curlopt_binarytransfer_read_deprecation") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $level, string $message, string $file, int $line): bool {
    echo "[", $level, "] ", $message, " @", $line, "\n";
    return true;
});
echo CURLOPT_BINARYTRANSFER, "\n";
"#,
    );
    assert_eq!(
        out,
        "[8192] Constant CURLOPT_BINARYTRANSFER is deprecated since 8.4, as it had no effect since 5.1.2 @6\n19914\n"
    );
}

/// `CURLOPT_BINARYTRANSFER`'s deprecation starts at PHP 8.4; earlier profiles stay silent.
#[test]
fn curlopt_binarytransfer_deprecation_follows_php_profile() {
    if skip_without_curl_native("curlopt_binarytransfer_deprecation_follows_php_profile") {
        return;
    }
    let source = r#"<?php
set_error_handler(function (int $level, string $message): bool {
    echo "[", $level, "] ", $message, "\n";
    return true;
});
echo CURLOPT_BINARYTRANSFER, "\n";
"#;
    assert_eq!(
        compile_and_run_with_php_version(source, elephc::php_version::PhpVersion::Php83),
        "19914\n"
    );
    assert_eq!(
        compile_and_run_with_php_version(source, elephc::php_version::PhpVersion::Php84),
        "[8192] Constant CURLOPT_BINARYTRANSFER is deprecated since 8.4, as it had no effect since 5.1.2\n19914\n"
    );
}

/// An array handed to `new CURLFile()` is `TypeError` at run time with php's exact message.
#[test]
fn curlfile_array_filename_throws_type_error() {
    if skip_without_curl_native("curlfile_array_filename_throws_type_error") {
        return;
    }
    let out = compile_and_run(r#"<?php
try { new CURLFile([1, 2]); echo "no error\n"; }
catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
"#);
    assert_eq!(
        out,
        "TypeError: CURLFile::__construct(): Argument #1 ($filename) must be of type string, array given\n"
    );
}
