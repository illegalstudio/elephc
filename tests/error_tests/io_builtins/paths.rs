//! Purpose:
//! Integration or regression tests for diagnostic coverage of I/O builtin paths, including rewind wrong args, ftell wrong args, and fseek wrong args.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Invalid PHP snippets are checked through shared diagnostic helpers for messages, spans, and recovery behavior.

use super::*;

/// Verifies rewind() rejects zero arguments — expects "takes exactly 1 argument".
#[test]
fn test_error_rewind_wrong_args() {
    expect_error("<?php rewind();", "rewind() takes exactly 1 argument");

// Verifies ftell() rejects zero arguments — expects "takes exactly 1 argument".

// Verifies fseek() rejects one argument (needs 2 or 3) — expects "takes 2 or 3 arguments".

// Verifies file() rejects zero arguments — expects "takes exactly 1 argument".

// Verifies readline() rejects two arguments (accepts 0 or 1) — expects "takes 0 or 1 arguments".

// Verifies fgetcsv() rejects zero arguments (accepts 1 to 5) — expects "takes 1 to 5 arguments".

// Verifies fputcsv() rejects one argument (accepts 2 to 6) — expects "takes 2 to 6 arguments".

// Verifies dirname() rejects zero arguments (accepts 1 or 2) — expects "takes 1 or 2 arguments".

// Verifies basename() rejects zero arguments (accepts 1 or 2) — expects "takes 1 or 2 arguments".

// Verifies dirname() rejects a static levels value of 0 — expects "levels must be greater than or equal to 1".

// Verifies fnmatch() rejects one argument (accepts 2 or 3) — expects "takes 2 or 3 arguments".

// Verifies fnmatch() rejects a non-integer flags string — expects "flags must be int".

// Verifies pathinfo() rejects a non-integer flag via variable — expects "flag must be int".

// Verifies realpath() rejects zero arguments — expects "takes exactly 1 argument".

// Verifies touch() rejects a non-integer mtime and a null mtime when atime is provided.
}

/// Verifies the error diagnostic for ftell wrong args.
#[test]
fn test_error_ftell_wrong_args() {
    expect_error("<?php ftell();", "ftell() takes exactly 1 argument");
}

/// Verifies the error diagnostic for fseek wrong args.
#[test]
fn test_error_fseek_wrong_args() {
    expect_error("<?php fseek(1);", "fseek() takes 2 or 3 arguments");
}

/// Verifies the error diagnostic for file wrong args.
///
/// PHP's signature is `file(string $filename, int $flags = 0, $context = null)`; elephc declares
/// the first two parameters, so a no-argument call is short by one and a three-argument call
/// passes a stream context elephc does not model.
#[test]
fn test_error_file_wrong_args() {
    expect_error("<?php file();", "file() takes 1 or 2 arguments");
    expect_error(
        r#"<?php file("a.txt", 0, null);"#,
        "file() takes 1 or 2 arguments",
    );
}

/// Verifies the error diagnostic for readline wrong args.
#[test]
fn test_error_readline_wrong_args() {
    expect_error(
        r#"<?php readline(1, 2);"#,
        "readline() takes 0 or 1 arguments",
    );
}

/// Verifies the error diagnostic for fgetcsv wrong args.
#[test]
fn test_error_fgetcsv_wrong_args() {
    expect_error("<?php fgetcsv();", "fgetcsv() takes 1 to 5 arguments");
}

/// Verifies the error diagnostic for fputcsv wrong args.
#[test]
fn test_error_fputcsv_wrong_args() {
    expect_error("<?php fputcsv(1);", "fputcsv() takes 2 to 6 arguments");
}

/// Verifies the error diagnostics for str_getcsv() argument counts outside 1 to 4.
#[test]
fn test_error_str_getcsv_wrong_args() {
    expect_error("<?php str_getcsv();", "str_getcsv() takes 1 to 4 arguments");
    expect_error(
        r#"<?php str_getcsv("a", ",", "\"", "", 1);"#,
        "str_getcsv() takes 1 to 4 arguments",
    );
}

/// Verifies the CSV builtins refuse a statically mistyped argument with php's `TypeError`
/// wording instead of reaching EIR lowering: an array at a string parameter, a scalar at
/// `fputcsv()`'s `$fields`, and an array at `fgetcsv()`'s `$length`.
#[test]
fn test_error_csv_builtins_argument_types() {
    expect_error(
        "<?php print_r(str_getcsv([1, 2]));",
        "str_getcsv(): Argument #1 ($string) must be of type string, array given",
    );
    expect_error(
        r#"<?php print_r(str_getcsv("a,b", escape: [""]));"#,
        "str_getcsv(): Argument #4 ($escape) must be of type string, array given",
    );
    expect_error(
        r#"<?php $f = fopen("php://memory", "w+"); fputcsv($f, ["a"], [","]);"#,
        "fputcsv(): Argument #3 ($separator) must be of type string, array given",
    );
    expect_error(
        r#"<?php $f = fopen("php://memory", "w+"); fputcsv($f, "abc", ",", "\"", "");"#,
        "fputcsv(): Argument #2 ($fields) must be of type array, string given",
    );
    expect_error(
        "<?php print_r(fgetcsv(STDIN, [1]));",
        "fgetcsv(): Argument #2 ($length) must be of type ?int, array given",
    );
}

/// Verifies `fputcsv()`'s `$fields` names a literal `true`/`false`/`null` as php does ("true
/// given", not "bool given"; `null` used to reach an EIR backend error), keeps "bool" for a
/// non-literal bool, and that `fgetcsv()`'s `$length` refuses a string literal php cannot bind
/// to `?int`, positional or named, including a leading-numeric one.
#[test]
fn test_error_csv_builtins_literal_argument_names() {
    for (fields, given) in [("true", "true"), ("false", "false"), ("null", "null"), ("$argc > 3", "bool")] {
        expect_error(
            &format!(r#"<?php $f = fopen("php://memory", "w+"); fputcsv($f, {fields}, escape: "");"#),
            &format!("fputcsv(): Argument #2 ($fields) must be of type array, {given} given"),
        );
    }
    expect_error(
        r#"<?php $f = fopen("php://memory", "w+"); fputcsv(fields: null, stream: $f, escape: "");"#,
        "fputcsv(): Argument #2 ($fields) must be of type array, null given",
    );
    for length in [r#""abc""#, r#""5x""#, r#""""#] {
        expect_error(
            &format!("<?php print_r(fgetcsv(STDIN, {length}, escape: \"\"));"),
            "fgetcsv(): Argument #2 ($length) must be of type ?int, string given",
        );
    }
    expect_error(
        r#"<?php print_r(fgetcsv(STDIN, escape: "", length: "abc"));"#,
        "fgetcsv(): Argument #2 ($length) must be of type ?int, string given",
    );
}

/// Verifies the error diagnostic for dirname wrong args.
#[test]
fn test_error_dirname_wrong_args() {
    expect_error("<?php dirname();", "dirname() takes 1 or 2 arguments");
}

/// Verifies the error diagnostic for basename wrong args.
#[test]
fn test_error_basename_wrong_args() {
    expect_error("<?php basename();", "basename() takes 1 or 2 arguments");
}

/// Verifies the error diagnostic for dirname rejects static levels below one.
#[test]
fn test_error_dirname_rejects_static_levels_below_one() {
    expect_error(
        r#"<?php dirname("/tmp/file", 0);"#,
        "dirname() levels must be greater than or equal to 1",
    );
}

/// Verifies the error diagnostic for fnmatch wrong args.
#[test]
fn test_error_fnmatch_wrong_args() {
    expect_error("<?php fnmatch(\"*.txt\");", "fnmatch() takes 2 or 3 arguments");
}

/// Verifies the error diagnostic for fnmatch rejects non int flags.
#[test]
fn test_error_fnmatch_rejects_non_int_flags() {
    expect_error(
        r#"<?php fnmatch("*.TXT", "file.txt", "casefold");"#,
        "fnmatch() flags must be int",
    );
}

/// Verifies the error diagnostic for pathinfo rejects non int flags.
#[test]
fn test_error_pathinfo_rejects_non_int_flags() {
    expect_error(
        r#"<?php
$flag = "extension";
echo pathinfo("foo.txt", $flag);
"#,
        "pathinfo() flag must be int",
    );
}

/// Verifies the error diagnostic for realpath wrong args.
#[test]
fn test_error_realpath_wrong_args() {
    expect_error("<?php realpath();", "realpath() takes exactly 1 argument");
}

/// Verifies the error diagnostics for realpath cache helper wrong args.
#[test]
fn test_error_realpath_cache_wrong_args() {
    expect_error(
        "<?php realpath_cache_get(true);",
        "realpath_cache_get() takes exactly 0 arguments",
    );
    expect_error(
        "<?php realpath_cache_size(true);",
        "realpath_cache_size() takes exactly 0 arguments",
    );
}

/// Verifies the error diagnostic for touch rejects invalid timestamp args.
#[test]
fn test_error_touch_rejects_invalid_timestamp_args() {
    expect_error(
        r#"<?php touch("file.txt", "now");"#,
        "touch() timestamp arguments must be int or null",
    );
    expect_error(
        r#"<?php touch("file.txt", null, 1000);"#,
        "touch() mtime cannot be null when atime is provided",
    );
    expect_error(
        r#"<?php
$mtime = null;
touch("file.txt", $mtime, 1000);
"#,
        "touch() mtime cannot be null when atime is provided",
    );
}
