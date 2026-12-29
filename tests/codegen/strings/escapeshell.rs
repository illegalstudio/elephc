//! Purpose:
//! End-to-end tests for PHP's startup `LC_CTYPE` and the two functions that classify bytes
//! with it, `escapeshellarg()` and `escapeshellcmd()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data escapeshell` through `tests/codegen/strings.rs`.
//!
//! Key details:
//! - Expected output was taken from PHP 8.6.0 on glibc, where the CLI starts with
//!   `LC_CTYPE=C.UTF-8` and every other category `C`.
//! - The length limits are `sysconf(_SC_ARG_MAX)`, which depends on the stack limit of the
//!   machine; the tests read it from libc and size their inputs from it.
//! - How libc's `C` locale classifies bytes above 127 differs between glibc and Darwin, so
//!   the assertions made after `setlocale(LC_CTYPE, "C")` run on Linux only.

use crate::support::*;

/// Returns `sysconf(_SC_ARG_MAX)` the way php-src's `cmd_max_len` reads it.
fn cmd_max_len() -> usize {
    let limit = unsafe { libc::sysconf(libc::_SC_ARG_MAX) };
    if limit == -1 { 4096 } else { limit as usize }
}

/// Verifies a compiled program starts in PHP's locale: `LC_CTYPE` is `C.UTF-8` when the
/// libc has it, otherwise `C`, and every other category stays `C`.
#[test]
fn test_program_starts_with_php_startup_lc_ctype() {
    let out = compile_and_run(
        r#"<?php
$startup = setlocale(LC_CTYPE, 0);
$numeric = setlocale(LC_NUMERIC, 0);
$utf8 = setlocale(LC_CTYPE, "C.UTF-8");
var_dump($startup === ($utf8 === false ? "C" : "C.UTF-8"), $numeric);
"#,
    );
    assert_eq!(out, "bool(true)\nstring(1) \"C\"\n");
}

/// Verifies `escapeshellarg()` quotes, escapes single quotes, keeps valid multibyte
/// characters and drops invalid bytes under the startup locale.
///
/// `"x\xC3"` comes last among the non-ASCII sources: it ends inside a UTF-8 sequence, and
/// Darwin's `mblen()`, like PHP's there, keeps that pending byte and joins it with the next
/// call's first bytes (`"\u{20ac} ok"` would become `'\x82 ok'`), while glibc starts every
/// call afresh. Only the ASCII sources that skip `mblen()` follow it.
#[test]
fn test_escapeshellarg_matches_php() {
    let out = compile_and_run(
        r#"<?php
foreach (["", "abc", "it's", "a'b'c", "caff\u{e8}", "a\xFFb", '$HOME `id` "q" \\\\', "\u{20ac} ok", "x\xC3"] as $s) {
    var_dump(escapeshellarg($s));
}
var_dump(escapeshellarg(arg: "n'a"), array_map('escapeshellarg', ["a b", "'"]), (escapeshellarg(...))("f"));
"#,
    );
    assert_eq!(
        out,
        "string(2) \"''\"\n\
         string(5) \"'abc'\"\n\
         string(9) \"'it'\\''s'\"\n\
         string(13) \"'a'\\''b'\\''c'\"\n\
         string(8) \"'caff\u{e8}'\"\n\
         string(4) \"'ab'\"\n\
         string(19) \"'$HOME `id` \"q\" \\\\'\"\n\
         string(8) \"'\u{20ac} ok'\"\n\
         string(3) \"'x'\"\n\
         string(8) \"'n'\\''a'\"\n\
         array(2) {\n  [0]=>\n  string(5) \"'a b'\"\n  [1]=>\n  string(6) \"''\\'''\"\n}\n\
         string(3) \"'f'\"\n"
    );
}

/// Verifies `escapeshellcmd()` backslashes metacharacters, pairs quotes like php-src,
/// keeps valid multibyte characters and drops invalid bytes under the startup locale.
#[test]
fn test_escapeshellcmd_matches_php() {
    let out = compile_and_run(
        r##"<?php
foreach (["ls -la; rm -rf /", 'echo "hello"', "echo 'a", "a\"b'c\"d'", "\"'", "#&;`|*?~<>^()[]{}\$\\\\\n", "\xFF", "caff\u{e8}", "a\xFFb", "", "'a\"b'\"c", 'a"b"c"', "x%!y"] as $s) {
    var_dump(escapeshellcmd($s));
}
var_dump(escapeshellcmd(command: "a&b"), call_user_func('escapeshellcmd', "x|y"));
"##,
    );
    assert_eq!(
        out,
        "string(17) \"ls -la\\; rm -rf /\"\n\
         string(12) \"echo \"hello\"\"\n\
         string(8) \"echo \\'a\"\n\
         string(10) \"a\"b\\'c\"d\\'\"\n\
         string(4) \"\\\"\\'\"\n\
         string(42) \"\\#\\&\\;\\`\\|\\*\\?\\~\\<\\>\\^\\(\\)\\[\\]\\{\\}\\$\\\\\\\\\\\n\"\n\
         string(0) \"\"\n\
         string(6) \"caff\u{e8}\"\n\
         string(2) \"ab\"\n\
         string(0) \"\"\n\
         string(9) \"'a\\\"b'\\\"c\"\n\
         string(7) \"a\"b\"c\\\"\"\n\
         string(4) \"x%!y\"\n\
         string(4) \"a\\&b\"\n\
         string(4) \"x\\|y\"\n"
    );
}

/// Verifies both functions refuse a NUL byte with PHP's parameter `ValueError`, also through
/// `eval()` and a callable.
#[test]
fn test_escapeshell_functions_reject_nul_bytes() {
    let out = compile_and_run(
        r#"<?php
try { escapeshellarg("a\0b"); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { escapeshellcmd("a\0b"); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { array_map('escapeshellarg', ["\0"]); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { eval('escapeshellcmd("\0");'); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
var_dump(eval('return escapeshellarg("it\'s") . escapeshellcmd("a;b");'));
"#,
    );
    assert_eq!(
        out,
        "escapeshellarg(): Argument #1 ($arg) must not contain any null bytes\n\
         escapeshellcmd(): Argument #1 ($command) must not contain any null bytes\n\
         escapeshellarg(): Argument #1 ($arg) must not contain any null bytes\n\
         escapeshellcmd(): Argument #1 ($command) must not contain any null bytes\n\
         string(13) \"'it'\\''s'a\\;b\"\n"
    );
}

/// Verifies the `sysconf(_SC_ARG_MAX)` limits: a source longer than `limit - 3` and an
/// escaped result longer than `limit + 1` raise PHP's `ValueError`s, and a source of exactly
/// `limit - 3` plain bytes is still escaped. The first two calls go through a function name
/// known only at run time. The inputs and escaped results are each about `limit` bytes, so
/// the heap is sized from it: a 16 MiB stack limit gives a 4 MiB `limit`, and several such
/// strings no longer fit in the default 8 MiB test heap.
#[test]
fn test_escapeshell_functions_enforce_the_arg_max_limits() {
    let limit = cmd_max_len();
    let quotes = limit / 4 + 1;
    let source = format!(
        r#"<?php
foreach (['escapeshellarg', 'escapeshellcmd'] as $f) {{
    try {{ $f(str_repeat("a", {too_long})); }} catch (ValueError $e) {{ echo $e->getMessage(), "\n"; }}
}}
try {{ escapeshellarg(str_repeat("'", {quotes})); }} catch (ValueError $e) {{ echo $e->getMessage(), "\n"; }}
try {{ escapeshellcmd(str_repeat(";", {semicolons})); }} catch (ValueError $e) {{ echo $e->getMessage(), "\n"; }}
echo strlen(escapeshellcmd(str_repeat("a", {longest}))), "\n";
"#,
        too_long = limit - 2,
        semicolons = limit / 2 + 1,
        longest = limit - 3,
    );
    let out = compile_and_run_with_heap_size(&source, (limit * 8).max(8_388_608));
    assert_eq!(
        out,
        format!(
            "Argument exceeds the allowed length of {limit} bytes\n\
             Command exceeds the allowed length of {limit} bytes\n\
             Escaped argument exceeds the allowed length of {limit} bytes\n\
             Escaped command exceeds the allowed length of {limit} bytes\n\
             {}\n",
            limit - 3
        )
    );
}

/// Verifies the libc-backed functions follow `setlocale()`: `fnmatch()`'s `?` matches one
/// UTF-8 character under the startup locale and one byte under `C`; under glibc's `C` every
/// byte above 127 is invalid, so the escapers drop the `è`; and `iconv()`'s `//TRANSLIT`
/// falls back to `?` instead of the bridge reinstalling a UTF-8 `LC_CTYPE` behind the
/// program's back.
#[test]
fn test_libc_locale_functions_follow_setlocale() {
    if !cfg!(target_os = "linux") {
        return;
    }
    let out = compile_and_run(
        r#"<?php
var_dump(fnmatch("caff?", "caff\u{e8}"));
var_dump(setlocale(LC_CTYPE, "C"), fnmatch("caff?", "caff\u{e8}"));
var_dump(escapeshellarg("caff\u{e8}"), escapeshellcmd("caff\u{e8}\xFF"), iconv("UTF-8", "ASCII//TRANSLIT", "caff\u{e8}"));
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nstring(1) \"C\"\nbool(false)\n\
         string(6) \"'caff'\"\nstring(4) \"caff\"\nstring(5) \"caff?\"\n"
    );
}

/// Verifies the startup locale leaves the regex character tables at PCRE2's built-in ones,
/// as php-src does until `setlocale()` selects another `LC_CTYPE`: `\w` and `/i` stay
/// ASCII-only on every target, including Darwin, whose `C.UTF-8` maps Latin-1.
#[test]
fn test_startup_locale_keeps_builtin_regex_tables() {
    let out = compile_and_run(
        r#"<?php
var_dump(preg_match('/^\w$/', "\xE9"), preg_match("/^\xC9$/i", "\xE9"), preg_match('/^\w+$/', "abc_1"));
"#,
    );
    assert_eq!(out, "int(0)\nint(0)\nint(1)\n");
}

/// Under `declare(strict_types=1)` a builtin's plain `string` parameter refuses an `int`,
/// `float` or `bool` argument with PHP's `TypeError` — for a literal, a function result, a
/// union-typed local and a run-time callable name alike (#3250). Coercive mode keeps coercing.
#[test]
fn test_strict_types_builtin_string_parameter_refuses_scalar_arguments() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
function i(): int { return 5; }
$v = $argc > 5 ? "x" : 5;
foreach ([
    'md5(5)' => fn() => md5(5),
    'strtoupper(1.5)' => fn() => strtoupper(1.5),
    'escapeshellarg(true)' => fn() => escapeshellarg(true),
    'md5(i())' => fn() => md5(i()),
    'md5($v)' => fn() => md5($v),
] as $label => $call) {
    try { echo $label, ": ", $call(), "\n"; } catch (\TypeError $e) { echo "TypeError: ", $e->getMessage(), "\n"; }
}
$f = $argc > 5 ? 'strlen' : 'escapeshellarg';
try { var_dump($f(123)); } catch (\TypeError $e) { echo "runtime name: TypeError: ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "md5(5): TypeError: md5(): Argument #1 ($string) must be of type string, int given\n\
         strtoupper(1.5): TypeError: strtoupper(): Argument #1 ($string) must be of type string, float given\n\
         escapeshellarg(true): TypeError: escapeshellarg(): Argument #1 ($arg) must be of type string, true given\n\
         md5(i()): TypeError: md5(): Argument #1 ($string) must be of type string, int given\n\
         md5($v): TypeError: md5(): Argument #1 ($string) must be of type string, int given\n\
         runtime name: TypeError: escapeshellarg(): Argument #1 ($arg) must be of type string, int given\n"
    );
}

/// The same calls in coercive mode keep PHP's weak conversions, including through a run-time
/// callable name (#3250 leaves coercive mode untouched).
#[test]
fn test_coercive_mode_keeps_coercing_builtin_string_arguments() {
    let out = compile_and_run(
        r#"<?php
function i(): int { return 5; }
$v = $argc > 5 ? "x" : 5;
var_dump(md5(5), strtoupper(1.5), escapeshellarg(true), md5(i()), md5($v));
$f = $argc > 5 ? 'strlen' : 'escapeshellarg';
var_dump($f(123));
"#,
    );
    assert_eq!(
        out,
        "string(32) \"e4da3b7fbbce2345d7772b0674a318d5\"\n\
         string(3) \"1.5\"\n\
         string(3) \"'1'\"\n\
         string(32) \"e4da3b7fbbce2345d7772b0674a318d5\"\n\
         string(32) \"e4da3b7fbbce2345d7772b0674a318d5\"\n\
         string(5) \"'123'\"\n"
    );
}
