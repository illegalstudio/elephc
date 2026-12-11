//! Purpose:
//! End-to-end tests for PHP's ini configuration functions: the `include_path` directive
//! behind `get_include_path()` / `set_include_path()` and the ini wrappers, `ini_alter()`,
//! `ini_parse_quantity()`, `get_cfg_var()`, `php_ini_loaded_file()` and
//! `php_ini_scanned_files()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_ini_config_`.
//!
//! Key details:
//! - Expected output was taken from PHP 8.5.10 (`php -n`), with `-d include_path=.` where the
//!   fixture prints the startup path: a compiled program starts at `.` unless `--ini` says
//!   otherwise, while a PHP build bakes in its own default.
//! - The quantity fixture prints each input as hex so the expected text stays plain ASCII,
//!   and collects the warnings through an error handler, which also proves they reach one.

use crate::support::*;

/// Verifies `get_include_path()`, `set_include_path()` and the `include_path` arms of
/// `ini_get()`, `ini_set()`, `ini_alter()`, `ini_restore()` and `ini_get_all()`, including
/// the empty-path refusal, the `ValueError` for a NUL byte that `ini_set()` stores instead,
/// the dynamic call forms and the two php.ini file functions, against PHP 8.5.10.
#[test]
fn test_core_ini_config_include_path_round_trips() {
    let out = compile_and_run(
        r##"<?php
$start = get_include_path();
echo $start === ini_get("include_path") ? "same" : "differs", "\n";
var_dump(set_include_path("/a:/b") === $start);
var_dump(get_include_path(), ini_get("include_path"));
var_dump(ini_set("include_path", "/c"), get_include_path());
var_dump(set_include_path(""), get_include_path());
var_dump(ini_set("include_path", ""), get_include_path());
var_dump(ini_set("include_path", 5), ini_set("include_path", true), ini_set("include_path", false), ini_set("include_path", null), get_include_path());
var_dump(ini_alter("include_path", "/d"), get_include_path());
var_dump(ini_set("include_path", "x\0y"), strlen(get_include_path()), bin2hex(get_include_path()));
try {
    set_include_path("p\0q");
} catch (ValueError $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
echo bin2hex(get_include_path()), "\n";
ini_restore("include_path");
var_dump(get_include_path() === $start);
$row = ini_get_all("core")["include_path"];
var_dump($row["global_value"] === $start, $row["local_value"] === $start, $row["access"]);
set_include_path("/e");
$row = ini_get_all(null, false)["include_path"];
var_dump($row);
$f = "set_include_path";
var_dump($f("/f"));
$g = "get_include_path";
var_dump($g(), call_user_func("get_include_path"));
var_dump(php_ini_loaded_file(), php_ini_scanned_files());
var_dump(get_cfg_var("cfg_file_path"), get_cfg_var("no_such_directive"));
var_dump(get_cfg_var("display_errors"), get_cfg_var("max_input_time"), get_cfg_var("register_argc_argv"));
ini_restore("include_path");
var_dump(get_include_path() === $start);
"##,
    );
    assert_eq!(
        out,
        r##"same
bool(true)
string(5) "/a:/b"
string(5) "/a:/b"
string(5) "/a:/b"
string(2) "/c"
bool(false)
string(2) "/c"
bool(false)
string(2) "/c"
string(2) "/c"
string(1) "5"
bool(false)
bool(false)
string(1) "1"
string(1) "1"
string(2) "/d"
string(2) "/d"
int(3)
string(6) "780079"
ValueError: set_include_path(): Argument #1 ($include_path) must not contain any null bytes
780079
bool(true)
bool(true)
bool(true)
int(7)
string(2) "/e"
string(2) "/e"
string(2) "/f"
string(2) "/f"
bool(false)
bool(false)
bool(false)
bool(false)
string(1) "1"
string(2) "-1"
bool(false)
bool(true)
"##
    );
}

/// Verifies the startup `include_path` and the `get_cfg_var()` table come from the `--ini`
/// overrides, with the last value of a name winning, names compared exactly and the CLI's own
/// configuration entries overridden, against
/// `php -n -d include_path=/opt/lib -d foo=bar -d foo=baz -d empty= -d output_buffering=4096`.
#[test]
fn test_core_ini_config_reads_the_ini_overrides() {
    let ini = [("include_path", "/opt/lib"), ("foo", "bar"), ("foo", "baz"), ("empty", ""), ("output_buffering", "4096")]
        .map(|(name, value)| (name.to_string(), value.to_string()));
    let output = compile_and_run_capture_with_ini(
        r##"<?php
var_dump(get_include_path(), ini_get("include_path"));
var_dump(set_include_path("/x"));
ini_restore("include_path");
var_dump(get_include_path());
var_dump(ini_get_all("core")["include_path"]["global_value"]);
var_dump(get_cfg_var("foo"), get_cfg_var("FOO"), get_cfg_var("include_path"), get_cfg_var("empty"), get_cfg_var("fo"), get_cfg_var("fooo"));
$f = "get_cfg_var";
var_dump($f("foo"));
var_dump(get_cfg_var("output_buffering"), get_cfg_var("html_errors"), get_cfg_var("implicit_flush"), get_cfg_var("max_execution_time"));
"##,
        &ini,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        r##"string(8) "/opt/lib"
string(8) "/opt/lib"
string(8) "/opt/lib"
string(8) "/opt/lib"
string(8) "/opt/lib"
string(3) "baz"
bool(false)
string(8) "/opt/lib"
string(0) ""
bool(false)
bool(false)
string(3) "baz"
string(4) "4096"
string(1) "0"
string(1) "1"
string(1) "0"
"##
    );
}

/// Verifies the ini configuration functions resolve case-insensitively and from a namespace
/// through the global fallback, `ini_alter()` included, which the compiler injects only when the
/// program names it. Compiled through the CLI so the real pipeline's prelude probe decides, and
/// compared with `php -n -d include_path=.`.
#[test]
fn test_core_ini_config_names_resolve_from_a_namespace() {
    let out = compile_cli_file_and_run(
        r#"<?php
namespace App;
var_dump(SET_INCLUDE_PATH("/n") === ".", Get_Include_Path());
var_dump(INI_PARSE_QUANTITY("2K"), Get_Cfg_Var(option: "nope"), PHP_INI_LOADED_FILE(), Php_Ini_Scanned_Files());
var_dump(INI_ALTER("include_path", "/m"), \get_include_path());
"#,
        &[],
    );
    assert_eq!(
        out,
        "bool(true)\nstring(2) \"/n\"\nint(2048)\nbool(false)\nbool(false)\nbool(false)\nstring(2) \"/n\"\nstring(2) \"/m\"\n"
    );
}

/// Verifies the injected `ini_alter()` keeps PHP's signature: a missing or surplus argument and
/// an array option fail to compile. Through the CLI, whose pipeline declares the wrapper's helpers.
#[test]
fn test_core_ini_config_ini_alter_argument_errors() {
    for (call, expected) in [
        ("ini_alter(\"include_path\")", "expects 2 arguments, got 1"),
        ("ini_alter(\"include_path\", \"a\", \"b\")", "expects 2 arguments, got 3"),
        ("ini_alter([], \"x\")", "parameter $option expects string"),
    ] {
        let error = compile_cli_file_with_flags_expect_failure(&format!("<?php {call};\n"), &[]);
        assert!(error.contains("ini_alter") && error.contains(expected), "{call}: {error}");
    }
}

/// Verifies `ini_parse_quantity()` against PHP 8.5.10 on every branch of php-src's parser:
/// prefixes, signs, whitespace, multipliers, `strtoul` overflow, and each warning with its
/// escaped quoting, also through dynamic calls and an integer argument.
#[test]
fn test_core_ini_config_parse_quantity_matches_php() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function ($no, $str) { echo "[", $no, "] ", $str, "\n"; return true; });
$inputs = ["1K", "1k", "2M", "1G", "1g", "0x10", "0X1f", "0b11", "0B1", "017", "0o17", " 12 ", "-1", "+5", "-2M", " -0x1F", "\t3\n", "", "  ", "00", "0", "1 K", "0k", "0g",
    "12x", "1KB", "1e3", "1.5M", "k", "-", "--1", "0x", "0o", "0x-1", "9223372036854775807K", "08", "0 5", "0\x005", "1\x01K", "\\5", "5\\", "1 KK",
    "-0x10", "0x0b1", "0b102", "-9223372036854775808", "-9223372036854775809", "18446744073709551615", "18446744073709551616", "-18446744073709551616",
    "9223372036854775808", "0x8000000000000000", "-0x8000000000000000", "1\xffM", "0xffffffffffffffffK", "8796093022208M", "-8796093022209M", " 1 \x0b",
    "0o9", "0b", "0X", "0x 5", "0x+5", "0x0x1", "12 3", "0xZ", "0q", "1\x1bG", "\x7f", "0B101k", "7 m", "077777777777777777777777"];
foreach ($inputs as $q) {
    echo bin2hex($q), " => ";
    var_dump(ini_parse_quantity($q));
}
$f = "ini_parse_quantity";
var_dump($f("4k"));
var_dump(call_user_func("ini_parse_quantity", "1x"));
var_dump(ini_parse_quantity(42));
"##,
    );
    assert_eq!(
        out,
        r##"314b => int(1024)
316b => int(1024)
324d => int(2097152)
3147 => int(1073741824)
3167 => int(1073741824)
30783130 => int(16)
30583166 => int(31)
30623131 => int(3)
304231 => int(1)
303137 => int(15)
306f3137 => int(15)
20313220 => int(12)
2d31 => int(-1)
2b35 => int(5)
2d324d => int(-2097152)
202d30783146 => int(-31)
09330a => int(3)
 => int(0)
2020 => int(0)
3030 => int(0)
30 => int(0)
31204b => int(1024)
306b => int(0)
3067 => int(0)
313278 => [2] Invalid quantity "12x": unknown multiplier "x", interpreting as "12" for backwards compatibility
int(12)
314b42 => [2] Invalid quantity "1KB": unknown multiplier "B", interpreting as "1" for backwards compatibility
int(1)
316533 => [2] Invalid quantity "1e3": unknown multiplier "3", interpreting as "1" for backwards compatibility
int(1)
312e354d => [2] Invalid quantity "1.5M", interpreting as "1M" for backwards compatibility
int(1048576)
6b => [2] Invalid quantity "k": no valid leading digits, interpreting as "0" for backwards compatibility
int(0)
2d => [2] Invalid quantity "-": no valid leading digits, interpreting as "0" for backwards compatibility
int(0)
2d2d31 => [2] Invalid quantity "--1": no valid leading digits, interpreting as "0" for backwards compatibility
int(0)
3078 => [2] Invalid quantity "0x": no digits after base prefix, interpreting as "0" for backwards compatibility
int(0)
306f => [2] Invalid quantity "0o": no digits after base prefix, interpreting as "0" for backwards compatibility
int(0)
30782d31 => [2] Invalid quantity "0x-1": no digits after base prefix, interpreting as "0" for backwards compatibility
int(0)
393232333337323033363835343737353830374b => [2] Invalid quantity "9223372036854775807K": value is out of range, using overflow result for backwards compatibility
int(-1024)
3038 => [2] Invalid quantity "08": unknown multiplier "8", interpreting as "0" for backwards compatibility
int(0)
302035 => [2] Invalid prefix "0 ", interpreting as "0" for backwards compatibility
int(0)
300035 => [2] Invalid prefix "0
int(0)
31014b => [2] Invalid quantity "1\x01K", interpreting as "1K" for backwards compatibility
int(1024)
5c35 => [2] Invalid quantity "\\5": no valid leading digits, interpreting as "0" for backwards compatibility
int(0)
355c => [2] Invalid quantity "5\\": unknown multiplier "\\", interpreting as "5" for backwards compatibility
int(5)
31204b4b => [2] Invalid quantity "1 KK", interpreting as "1 K" for backwards compatibility
int(1024)
2d30783130 => int(-16)
3078306231 => int(177)
3062313032 => [2] Invalid quantity "0b102": unknown multiplier "2", interpreting as "0b10" for backwards compatibility
int(2)
2d39323233333732303336383534373735383038 => int(-9223372036854775808)
2d39323233333732303336383534373735383039 => [2] Invalid quantity "-9223372036854775809": value is out of range, using overflow result for backwards compatibility
int(-9223372036854775807)
3138343436373434303733373039353531363135 => [2] Invalid quantity "18446744073709551615": value is out of range, using overflow result for backwards compatibility
int(-1)
3138343436373434303733373039353531363136 => [2] Invalid quantity "18446744073709551616": value is out of range, using overflow result for backwards compatibility
int(-1)
2d3138343436373434303733373039353531363136 => [2] Invalid quantity "-18446744073709551616": value is out of range, using overflow result for backwards compatibility
int(-1)
39323233333732303336383534373735383038 => [2] Invalid quantity "9223372036854775808": value is out of range, using overflow result for backwards compatibility
int(-9223372036854775808)
307838303030303030303030303030303030 => [2] Invalid quantity "0x8000000000000000": value is out of range, using overflow result for backwards compatibility
int(-9223372036854775808)
2d307838303030303030303030303030303030 => int(-9223372036854775808)
31ff4d => [2] Invalid quantity "1\xFFM", interpreting as "1M" for backwards compatibility
int(1048576)
3078666666666666666666666666666666664b => [2] Invalid quantity "0xffffffffffffffffK": value is out of range, using overflow result for backwards compatibility
int(-1024)
383739363039333032323230384d => [2] Invalid quantity "8796093022208M": value is out of range, using overflow result for backwards compatibility
int(-9223372036854775808)
2d383739363039333032323230394d => [2] Invalid quantity "-8796093022209M": value is out of range, using overflow result for backwards compatibility
int(9223372036853727232)
2031200b => int(1)
306f39 => [2] Invalid quantity "0o9": no valid leading digits, interpreting as "0" for backwards compatibility
int(0)
3062 => [2] Invalid quantity "0b": no digits after base prefix, interpreting as "0" for backwards compatibility
int(0)
3058 => [2] Invalid quantity "0X": no digits after base prefix, interpreting as "0" for backwards compatibility
int(0)
30782035 => [2] Invalid quantity "0x 5": no digits after base prefix, interpreting as "0" for backwards compatibility
int(0)
30782b35 => [2] Invalid quantity "0x+5": no digits after base prefix, interpreting as "0" for backwards compatibility
int(0)
3078307831 => [2] Invalid quantity "0x0x1": no digits after base prefix, interpreting as "0" for backwards compatibility
int(0)
31322033 => [2] Invalid quantity "12 3": unknown multiplier "3", interpreting as "12 " for backwards compatibility
int(12)
30785a => [2] Invalid quantity "0xZ": no valid leading digits, interpreting as "0" for backwards compatibility
int(0)
3071 => [2] Invalid prefix "0q", interpreting as "0" for backwards compatibility
int(0)
311b47 => [2] Invalid quantity "1\eG", interpreting as "1G" for backwards compatibility
int(1073741824)
7f => [2] Invalid quantity "\x7F": no valid leading digits, interpreting as "0" for backwards compatibility
int(0)
30423130316b => int(5120)
37206d => int(7340032)
303737373737373737373737373737373737373737373737 => [2] Invalid quantity "077777777777777777777777": value is out of range, using overflow result for backwards compatibility
int(-1)
int(4096)
[2] Invalid quantity "1x": unknown multiplier "x", interpreting as "1" for backwards compatibility
int(1)
int(42)
"##
    );
}

/// Verifies a quantity warning takes PHP's default path: displayed with the call site,
/// silenced by `@`, recorded for `error_get_last()` either way.
#[test]
fn test_core_ini_config_parse_quantity_warns_at_the_call_site() {
    let output = compile_and_run_capture_raw(
        r#"<?php
var_dump(ini_parse_quantity("12x"));
var_dump(@ini_parse_quantity("0z"));
echo error_get_last()["message"], "\n";
"#,
    );
    assert!(output.success, "{}", output.stderr);
    let warning = "\nWarning: Invalid quantity \"12x\": unknown multiplier \"x\", interpreting as \"12\" for backwards compatibility in ";
    assert!(output.stdout.starts_with(warning), "{}", output.stdout);
    let tail = output.stdout.split_once(" on line 2\n").map(|(_, tail)| tail);
    assert_eq!(
        tail,
        Some("int(12)\nint(0)\nInvalid prefix \"0z\", interpreting as \"0\" for backwards compatibility\n"),
        "{}",
        output.stdout
    );
}

/// Verifies `eval()` reaches the native functions through the runtime bridge and shares the
/// compiled program's `include_path`.
#[test]
fn test_core_ini_config_runs_inside_eval() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function ($no, $str) { echo $str, "\n"; return true; });
eval('var_dump(ini_parse_quantity("3 KB"));');
eval('var_dump(set_include_path("/ev"), get_include_path());');
var_dump(get_include_path());
eval('var_dump(php_ini_loaded_file(), php_ini_scanned_files(), get_cfg_var("nope"));');
try {
    eval('set_include_path("a\0b");');
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}
restore_error_handler();
"#,
    );
    assert_eq!(
        out,
        "Invalid quantity \"3 KB\": unknown multiplier \"B\", interpreting as \"3 \" for backwards compatibility\nint(3)\nstring(1) \".\"\nstring(3) \"/ev\"\nstring(3) \"/ev\"\nbool(false)\nbool(false)\nbool(false)\nset_include_path(): Argument #1 ($include_path) must not contain any null bytes\n"
    );
}
