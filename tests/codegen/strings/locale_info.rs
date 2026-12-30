//! Purpose:
//! End-to-end tests for ext/standard's locale queries `localeconv()` and `nl_langinfo()`
//! against php-src 8.5.
//!
//! Called from:
//! - `cargo test` through `tests/codegen/strings.rs`.
//!
//! Key details:
//! - Both read the C library's data for the current locale, so fixtures select `"C"` (or a
//!   German locale) first and assert only values POSIX fixes for it: the date and time
//!   formats differ between C library versions.
//! - A `char` field the locale leaves unset reads `CHAR_MAX`, which is 255 on linux-aarch64
//!   (unsigned `char`) and 127 elsewhere, as PHP built on each target reports.
//! - The item constants carry the target libc's numbers: glibc's on Linux, Apple's on macOS,
//!   where the items Apple's libc lacks are undefined.
//! - The German fixture goes through `locale_available`, which fails instead of skipping
//!   when CI sets `ELEPHC_REQUIRE_TEST_LOCALES`.

use crate::codegen::ctype_php_src::{locale_available, test_locales_required};
use crate::support::*;

/// Returns `CHAR_MAX` of the host target, the value of an unset `struct lconv` `char` field.
fn char_max() -> i64 {
    if cfg!(all(target_os = "linux", target_arch = "aarch64")) { 255 } else { 127 }
}

/// `localeconv()` answers php-src's keys in its order for the C locale: the formatting
/// strings, the `char` fields as `CHAR_MAX`, and empty grouping lists.
#[test]
fn test_localeconv_reports_the_c_locale() {
    let out = compile_and_run(r#"<?php
setlocale(LC_ALL, "C");
foreach (localeconv() as $key => $value) {
    echo $key, "=", is_array($value) ? "[" . implode(",", $value) . "]" : var_export($value, true), "\n";
}
"#);
    let max = char_max();
    assert_eq!(
        out,
        format!(
            "decimal_point='.'\nthousands_sep=''\nint_curr_symbol=''\ncurrency_symbol=''\n\
mon_decimal_point=''\nmon_thousands_sep=''\npositive_sign=''\nnegative_sign=''\n\
int_frac_digits={max}\nfrac_digits={max}\np_cs_precedes={max}\np_sep_by_space={max}\n\
n_cs_precedes={max}\nn_sep_by_space={max}\np_sign_posn={max}\nn_sign_posn={max}\n\
grouping=[]\nmon_grouping=[]\n"
        )
    );
}

/// `nl_langinfo()` answers libc's strings for the C locale's day, month and numeric items.
#[test]
fn test_nl_langinfo_reads_the_c_locale() {
    let out = compile_and_run(r#"<?php
setlocale(LC_ALL, "C");
var_dump(nl_langinfo(ABDAY_1), nl_langinfo(DAY_1), nl_langinfo(ABMON_1), nl_langinfo(MON_12));
var_dump(nl_langinfo(RADIXCHAR), nl_langinfo(THOUSEP), nl_langinfo(AM_STR), is_string(nl_langinfo(CODESET)));
"#);
    assert_eq!(
        out,
        "string(3) \"Sun\"\nstring(6) \"Sunday\"\nstring(3) \"Jan\"\nstring(8) \"December\"\n\
string(1) \".\"\nstring(0) \"\"\nstring(2) \"AM\"\nbool(true)\n"
    );
}

/// An item the target's libc does not define warns php-src's text at the call's line and
/// answers `false`; `@` silences it.
#[test]
fn test_nl_langinfo_warns_for_an_item_the_libc_lacks() {
    let out = compile_and_run(r#"<?php
set_error_handler(function (int $errno, string $message, string $file, int $line): bool {
    echo $errno, " ", $message, " @", $line, "\n";
    return true;
});
var_dump(nl_langinfo(-1));
$item = $argc > 5 ? ABDAY_1 : 70000;
var_dump(nl_langinfo($item));
var_dump(nl_langinfo(PHP_INT_MAX));
restore_error_handler();
var_dump(@nl_langinfo(-5));
"#);
    assert_eq!(
        out,
        "2 nl_langinfo(): Item '-1' is not valid @6\nbool(false)\n\
2 nl_langinfo(): Item '70000' is not valid @8\nbool(false)\n\
2 nl_langinfo(): Item '9223372036854775807' is not valid @9\nbool(false)\nbool(false)\n"
    );
}

/// `$item` binds by PHP's `int` rules (a numeric string and an integral float coerce, an
/// object throws `TypeError`), and both builtins are reachable as callables, through a
/// run-time name, from a namespace and from `eval()`.
#[test]
fn test_locale_info_binds_and_calls_like_php() {
    let out = compile_and_run(r#"<?php
namespace App;
setlocale(LC_ALL, "C");
$item = ABDAY_1;
var_dump(nl_langinfo("$item"), nl_langinfo((float) ABMON_1), \NL_LANGINFO(MON_12));
var_dump(array_map('nl_langinfo', [ABDAY_1, ABMON_1]));
$f = nl_langinfo(...);
var_dump($f(DAY_1));
var_dump(call_user_func('localeconv')["decimal_point"]);
$g = $argc > 5 ? 'strlen' : 'LOCALECONV';
var_dump($g()["decimal_point"]);
$h = $argc > 5 ? 'strlen' : 'nl_langinfo';
var_dump($h(ABMON_1));
var_dump(eval('return nl_langinfo(ABDAY_1) . localeconv()["decimal_point"];'));
try {
    nl_langinfo(new \stdClass());
} catch (\TypeError $e) {
    echo $e->getMessage(), "\n";
}
"#);
    assert_eq!(
        out,
        "string(3) \"Sun\"\nstring(3) \"Jan\"\nstring(8) \"December\"\n\
array(2) {\n  [0]=>\n  string(3) \"Sun\"\n  [1]=>\n  string(3) \"Jan\"\n}\n\
string(6) \"Sunday\"\nstring(1) \".\"\nstring(1) \".\"\nstring(3) \"Jan\"\nstring(4) \"Sun.\"\n\
nl_langinfo(): Argument #1 ($item) must be of type int, stdClass given\n"
    );
}

/// Under `strict_types` a string item throws `TypeError` instead of binding as an int.
///
/// The item is only known at run time, so it reaches the boxed refusal, whose `getLine()` is
/// still 0 for every builtin (issue #3239); the line is left to that issue's tests.
#[test]
fn test_nl_langinfo_strict_rejects_a_string_item() {
    let out = compile_and_run(r#"<?php
declare(strict_types=1);
setlocale(LC_ALL, "C");
var_dump(nl_langinfo(ABDAY_1));
$item = $argc > 5 ? ABDAY_1 : (string) ABDAY_1;
try {
    nl_langinfo($item);
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
"#);
    assert_eq!(
        out,
        "string(3) \"Sun\"\nnl_langinfo(): Argument #1 ($item) must be of type int, string given\n"
    );
}

/// The item constants carry the target libc's numbers, in compiled code and in `eval()`, and
/// the items Apple's libc lacks are undefined on Apple targets, as in PHP built there.
#[test]
fn test_locale_info_item_constants_follow_the_target_libc() {
    let out = compile_and_run(r#"<?php
echo implode(",", [ABDAY_1, MON_12, CODESET, RADIXCHAR, CRNCYSTR]), "\n";
var_dump(defined("ERA_YEAR"), defined("DECIMAL_POINT"));
echo implode(",", eval('return [ABDAY_1, CODESET, (int) defined("INT_CURR_SYMBOL")];')), "\n";
"#);
    let expected = if cfg!(target_vendor = "apple") {
        "14,32,0,50,56\nbool(false)\nbool(false)\n14,0,0\n"
    } else {
        "131072,131109,14,65536,262159\nbool(true)\nbool(true)\n131072,14,1\n"
    };
    assert_eq!(out, expected);
}

/// A German locale's separators and names reach both builtins. The day is the full name because
/// libcs spell the short one differently: `So` in glibc, `So.` in Apple's locale data.
#[test]
fn test_locale_info_reads_a_german_locale() {
    if !locale_available(&["de_DE.ISO8859-1", "de_DE.ISO-8859-1", "de_DE"]) {
        return;
    }
    let out = compile_and_run(r#"<?php
if (setlocale(LC_ALL, "de_DE.ISO8859-1", "de_DE.ISO-8859-1", "de_DE") === false) {
    echo "skip";
} else {
    $conv = localeconv();
    var_dump($conv["decimal_point"], $conv["thousands_sep"], $conv["grouping"][0], $conv["frac_digits"]);
    var_dump(nl_langinfo(RADIXCHAR), nl_langinfo(DAY_1), nl_langinfo(MON_1));
}
"#);
    if out == "skip" && !test_locales_required() {
        return;
    }
    assert_eq!(
        out,
        "string(1) \",\"\nstring(1) \".\"\nint(3)\nint(2)\nstring(1) \",\"\nstring(7) \"Sonntag\"\nstring(6) \"Januar\"\n"
    );
}

/// Repeated queries, the warning path included, leave a balanced heap.
#[test]
fn test_locale_info_leaves_a_clean_heap() {
    let out = compile_and_run_with_gc_stats(r#"<?php
for ($i = 0; $i < 32; $i++) {
    $conv = localeconv();
    $name = nl_langinfo(MON_1);
    $missing = @nl_langinfo(-1);
}
echo count($conv), $name, var_export($missing, true);
"#);
    assert!(out.success, "program failed: {}", out.stderr);
    let (allocs, frees) = parse_gc_stats(&out.stderr);
    assert_eq!(allocs, frees, "expected clean heap, got: {}", out.stderr);
    assert_eq!(out.stdout, "18Januaryfalse");
}
