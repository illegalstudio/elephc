//! Purpose:
//! End-to-end tests for PHP's assertions: `assert()`, `assert_options()` and the
//! `zend.assertions` / `assert.*` directives behind the ini wrappers.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_assert_`.
//!
//! Key details:
//! - Expected output was taken from PHP 8.5.12 (`php -n`, with `-d` for the startup values the
//!   `--ini` fixtures bake). The fixtures print diagnostics through an error handler, so no path
//!   appears in them. PHP's startup deprecations (`PHP Startup: assert.exception INI setting is
//!   deprecated`) are printed by the compiler and are not part of the program's output.
//! - An AssertionError raised by `assert()` has no `#0 assert(...)` frame in its trace, where
//!   PHP 8.5 lists the internal call; the uncaught report is checked around it. The same holds
//!   for the `[internal function]` frame of an `assert.callback` call.
//! - The `assert.callback` fixtures declare the callback's parameters: an untyped variadic
//!   parameter reached through a runtime callable still receives its placeholder element type
//!   (issue #2781).

use crate::support::*;

/// Verifies `assert()` and the `zend.assertions` / `assert.*` arms of `ini_get()`, `ini_set()` and
/// `ini_restore()` against PHP 8.5.12: the generated `assert(<expression>)` description, the
/// AssertionError code and line, a Throwable description thrown as it is, the warning under
/// `assert.exception=0`, the run-time `zend.assertions=0` skip and the refusal to cross below 0,
/// and the deprecations php-src's handlers raise.
#[test]
fn test_core_assert_failures_follow_php_order() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
var_dump(assert(true), assert(1));
try { assert(1 + 1 === 3); } catch (AssertionError $e) { echo get_class($e), "|", $e->getMessage(), "|", $e->getCode(), "|", $e->getLine(), "\n"; }
try { assert(false, "custom message"); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
try { assert(false, new RuntimeException("thrown as is")); } catch (RuntimeException $e) { echo get_class($e), "|", $e->getMessage(), "\n"; }
var_dump(ini_set("assert.exception", "0"), assert(false), assert(0 > 1, "desc"));
var_dump(ini_set("assert.warning", 0), assert(false));
var_dump(ini_set("zend.assertions", "0"), assert(false));
var_dump(ini_set("zend.assertions", "-1"), ini_get("zend.assertions"));
var_dump(ini_restore("zend.assertions"), ini_restore("assert.warning"), ini_get("assert.warning"), ini_get("zend.assertions"));
var_dump(ini_set("assert.active", "off"), assert(false), ini_get("assert.active"));
ini_restore("assert.active");
var_dump(ini_set("assert.bail", "1"), ini_restore("assert.bail"), ini_get("assert.bail"));
var_dump(ini_get("assert.callback"), ini_set("assert.callback", "first"), ini_set("assert.callback", ""), ini_get("assert.callback"));
"##,
    );
    assert_eq!(
        out,
        r##"bool(true)
bool(true)
AssertionError|assert(1 + 1 === 3)|1|4
custom message
RuntimeException|thrown as is
8192|ini_set(): assert.exception INI setting is deprecated
2|assert(): assert(false) failed
2|assert(): desc failed
string(1) "1"
bool(false)
bool(false)
8192|ini_set(): assert.warning INI setting is deprecated
string(1) "1"
bool(false)
string(1) "1"
bool(true)
2|zend.assertions may be completely enabled or disabled only in php.ini
bool(false)
string(1) "0"
NULL
NULL
string(1) "1"
string(1) "1"
8192|ini_set(): assert.active INI setting is deprecated
string(1) "1"
bool(true)
string(3) "off"
8192|ini_set(): assert.bail INI setting is deprecated
string(1) "0"
NULL
string(1) "0"
8192|ini_set(): assert.callback INI setting is deprecated
string(0) ""
string(0) ""
string(5) "first"
string(0) ""
"##
    );
}

/// Verifies `assert_options()` against PHP 8.5.12: the old switch value as an int, the value
/// stored as the directive's text without the ini deprecation, the callback (null forgets it,
/// `ini_set()` replaces it), the ValueError of an unknown option and a dynamic call that omits
/// `$value`.
#[test]
fn test_core_assert_options_reads_and_moves_the_directives() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
var_dump(assert_options(ASSERT_ACTIVE), assert_options(ASSERT_WARNING, 0), ini_get("assert.warning"));
var_dump(assert_options(ASSERT_WARNING, "yes"), ini_get("assert.warning"), assert_options(ASSERT_WARNING));
var_dump(assert_options(ASSERT_EXCEPTION, 2.5), ini_get("assert.exception"));
var_dump(assert_options(ASSERT_BAIL), assert_options(ASSERT_CALLBACK));
var_dump(assert_options(ASSERT_CALLBACK, "my_cb"), assert_options(ASSERT_CALLBACK), ini_get("assert.callback"));
var_dump(assert_options(ASSERT_CALLBACK, null), assert_options(ASSERT_CALLBACK));
ini_set("assert.callback", "from_ini");
var_dump(assert_options(ASSERT_CALLBACK));
try { assert_options(99); } catch (ValueError $e) { echo get_class($e), "|", $e->getMessage(), "\n"; }
var_dump(call_user_func("assert_options", ASSERT_WARNING), ini_get("assert.warning"));
"##,
    );
    assert_eq!(
        out,
        r##"8192|Constant ASSERT_ACTIVE is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
int(1)
int(1)
string(1) "0"
8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
int(0)
string(3) "yes"
int(1)
8192|Constant ASSERT_EXCEPTION is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
int(1)
string(3) "2.5"
8192|Constant ASSERT_BAIL is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
int(0)
NULL
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
NULL
string(5) "my_cb"
string(0) ""
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
string(5) "my_cb"
NULL
8192|ini_set(): assert.callback INI setting is deprecated
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
string(8) "from_ini"
8192|Function assert_options() is deprecated since 8.3
ValueError|assert_options(): Argument #1 ($option) must be an ASSERT_* constant
8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
int(1)
string(3) "yes"
"##
    );
}

/// Verifies the description conversions of PHP 8.5.12: a Stringable object, an int, a float, a
/// NUL byte that ends php's C string, an omitted or null description, and the dynamic call forms,
/// which get no generated description.
#[test]
fn test_core_assert_descriptions_convert_like_php() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
class Label { public function __toString(): string { return "from __toString"; } }
assert_options(ASSERT_EXCEPTION, 0);
var_dump(assert(false, new Label()), assert(0, 42), assert(false, 1.5), assert(false, "cut\0here"));
$none = null;
var_dump(assert(false, $none), assert(true, new Label()));
$text = "dyn" . strlen("abc");
var_dump(assert(false, $text));
var_dump(call_user_func("assert", false), call_user_func("assert", false, "via call_user_func"), call_user_func("assert", 1));
$f = "assert";
var_dump($f(0, "variable callable"));
assert_options(ASSERT_EXCEPTION, 1);
try { call_user_func("assert", false, "dynamic throw"); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
try { assert(false, $none); } catch (AssertionError $e) { var_dump($e->getMessage()); }
"##,
    );
    assert_eq!(
        out,
        r##"8192|Constant ASSERT_EXCEPTION is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
2|assert(): from __toString failed
2|assert(): 42 failed
2|assert(): 1.5 failed
2|assert(): cut failed
bool(false)
bool(false)
bool(false)
bool(false)
2|assert(): Assertion failed
bool(false)
bool(true)
2|assert(): dyn3 failed
bool(false)
2|assert(): Assertion failed
2|assert(): via call_user_func failed
bool(false)
bool(false)
bool(true)
2|assert(): variable callable failed
bool(false)
8192|Constant ASSERT_EXCEPTION is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
dynamic throw
string(0) ""
"##
    );
}

/// Verifies an unqualified call in a namespace falls back to the global `assert()`, a strict
/// `assert_options()` refuses a string option, and `eval()` code reaches the same runtime, as in
/// PHP 8.5.12.
#[test]
fn test_core_assert_namespaced_strict_and_eval_calls() {
    let out = compile_and_run(
        r##"<?php
declare(strict_types=1);
namespace App;
function check(int $n): bool { return assert($n > 0, "n must be positive"); }
var_dump(check(1));
try { check(-1); } catch (\AssertionError $e) { echo $e->getMessage(), "\n"; }
try { \assert(false); } catch (\AssertionError $e) { echo $e->getMessage(), "\n"; }
try { @assert_options("1"); } catch (\TypeError $e) { echo get_class($e), "|", $e->getMessage(), "\n"; }
eval('try { assert(false); } catch (AssertionError $e) { echo "eval|", $e->getMessage(), "\n"; }');
"##,
    );
    assert_eq!(
        out,
        r##"bool(true)
n must be positive
assert(false)
TypeError|assert_options(): Argument #1 ($option) must be of type int, string given
eval|assert(false)
"##
    );
}

/// Verifies the description binds like php's `Throwable|string|null` parameter before the
/// assertion is looked at: an array, a resource, a Closure and a non-`Stringable` object throw
/// `TypeError`, on direct and dynamic calls, while a run-time `zend.assertions=0` skips the
/// check, as in PHP 8.5.12.
#[test]
fn test_core_assert_refuses_descriptions_like_php() {
    let out = compile_and_run(
        r##"<?php
class Plain {}
class Label { public function __toString(): string { return "label"; } }
$r = fopen("php://memory", "r");
$list = $r ? [1] : "never";
foreach ([$list, new Plain(), $r, fn() => 1, new Label(), 5, 1.5, true, null] as $d) {
    try { var_dump(assert(true, $d)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
$f = "assert";
try { $f(false, $list); } catch (TypeError $e) { echo "variable|", $e->getMessage(), "\n"; }
try { call_user_func("assert", true, new Plain()); } catch (TypeError $e) { echo "call_user_func|", $e->getMessage(), "\n"; }
ini_set("zend.assertions", "0");
var_dump($f(false, $list));
"##,
    );
    let refused = "assert(): Argument #2 ($description) must be of type Throwable|string|null, ";
    assert_eq!(
        out,
        format!(
            "{refused}array given\n{refused}Plain given\n{refused}resource given\n{refused}Closure given\n\
             {}variable|{refused}array given\ncall_user_func|{refused}Plain given\nbool(true)\n",
            "bool(true)\n".repeat(5)
        )
    );
}

/// Verifies a caller under `strict_types` binds the description strictly: a scalar or a
/// `Stringable` object is a `TypeError` naming its type, as in PHP 8.5.12.
#[test]
fn test_core_assert_strict_descriptions_bind_like_php() {
    let out = compile_and_run(
        r##"<?php
declare(strict_types=1);
class Label { public function __toString(): string { return "label"; } }
foreach ([5, 1.5, true, false, new Label(), "text", null] as $d) {
    try { var_dump(assert(true, $d)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
"##,
    );
    let refused = "assert(): Argument #2 ($description) must be of type Throwable|string|null, ";
    assert_eq!(
        out,
        format!(
            "{refused}int given\n{refused}float given\n{refused}true given\n{refused}false given\n\
             {refused}Label given\nbool(true)\nbool(true)\n"
        )
    );
}

/// Verifies `use function` imports decide which calls are `assert()`, an `assert()` in the
/// argument of another is printed without its own generated description, and a two-argument
/// call inside an interpolated part keeps both arguments, as in PHP 8.5.12.
#[test]
fn test_core_assert_aliases_and_nested_calls_follow_php() {
    let out = compile_and_run(
        r##"<?php
namespace A {
use function strlen as assert;
var_dump(assert("abc"));
}
namespace {
use function assert as check;
try { check(1 > 2); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
try { assert(!assert(true)); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
try { assert(assert(false, "inner") && true); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
try { assert(assertion: !assert(assertion: true)); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
class Box { public function label(string $text): string { return $text; } }
function pick(string $a, string $b): string { return $a . $b; }
$box = new Box();
try { assert("<{$box->label(pick("a", 'b'))}>" === ""); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
}
"##,
    );
    assert_eq!(
        out,
        "int(3)\nassert(1 > 2)\nassert(!assert(true))\ninner\nassert(assertion: !assert(assertion: true))\n\
         assert(\"<{$box->label(pick('a', 'b'))}>\" === '')\n"
    );
}

/// Verifies the switches parse as `zend_ini_parse_bool()` (`on`, `yes`, `true`, else glibc's
/// `atoi()` truncated to an int) and `zend.assertions` as a quantity with its setting-prefixed
/// warning, as in PHP 8.5.12.
#[test]
fn test_core_assert_directive_values_parse_like_php_src() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
foreach (["on", "ON", "yes", "True", "tru", " 1", "+0", "-3", "0x1", "4294967296", "99999999999999999999", "-99999999999999999999", "", "00", "1e3"] as $v) {
    ini_set("assert.warning", "1");
    @ini_set("assert.warning", $v);
    echo json_encode($v), "|", ini_get("assert.warning"), "|", @assert_options(ASSERT_WARNING), "\n";
}
foreach (["1k", "abc", " 2 ", "0x10"] as $v) {
    var_dump(ini_set("zend.assertions", $v), ini_get("zend.assertions"));
    ini_set("zend.assertions", "1");
}
"##,
    );
    assert_eq!(
        out,
        r##""on"|on|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
1
"ON"|ON|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
1
"yes"|yes|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
1
"True"|True|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
1
8192|ini_set(): assert.warning INI setting is deprecated
"tru"|tru|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
0
" 1"| 1|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
1
8192|ini_set(): assert.warning INI setting is deprecated
"+0"|+0|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
0
"-3"|-3|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
1
8192|ini_set(): assert.warning INI setting is deprecated
"0x1"|0x1|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
0
8192|ini_set(): assert.warning INI setting is deprecated
"4294967296"|4294967296|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
0
"99999999999999999999"|99999999999999999999|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
1
8192|ini_set(): assert.warning INI setting is deprecated
"-99999999999999999999"|-99999999999999999999|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
0
8192|ini_set(): assert.warning INI setting is deprecated
""||8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
0
8192|ini_set(): assert.warning INI setting is deprecated
"00"|00|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
0
"1e3"|1e3|8192|Constant ASSERT_WARNING is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
1
string(1) "1"
string(2) "1k"
2|Invalid "zend.assertions" setting. Invalid quantity "abc": no valid leading digits, interpreting as "0" for backwards compatibility
string(1) "1"
string(3) "abc"
string(1) "1"
string(3) " 2 "
string(1) "1"
string(4) "0x10"
"##
    );
}

/// Verifies a startup `zend.assertions=0` skips the call and its arguments, the startup values
/// of `--ini` reach `ini_get()`, `ini_get_all()` and `assert_options()`, the Core filter lists
/// the `assert.*` directives like the unfiltered one, and a change to `-1` is refused, as PHP
/// 8.5.12 does with `-d`.
#[test]
fn test_core_assert_startup_zero_skips_the_arguments() {
    let out = compile_and_run_capture_with_ini(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function side(): bool { echo "evaluated\n"; return false; }
var_dump(ini_get("zend.assertions"), ini_get("assert.exception"), ini_get("assert.callback"));
var_dump(assert(side()));
$all = ini_get_all();
var_dump($all["zend.assertions"], $all["assert.callback"], $all["assert.exception"]);
var_dump(ini_get_all("core", false)["zend.assertions"], array_keys(array_filter(ini_get_all("standard", false), fn ($key) => str_starts_with($key, "assert."), ARRAY_FILTER_USE_KEY)));
$core = ini_get_all("core", false);
var_dump(array_key_exists("assert.callback", $core), $core === ini_get_all(null, false));
var_dump(assert_options(ASSERT_CALLBACK), ini_set("zend.assertions", "1"), ini_get("zend.assertions"));
var_dump(ini_set("zend.assertions", "-1"));
"##,
        &[("zend.assertions".to_string(), "0".to_string()), ("assert.exception".to_string(), "0".to_string()), ("assert.callback".to_string(), "cb".to_string())],
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"string(1) "0"
string(1) "0"
string(2) "cb"
bool(true)
array(3) {
  ["global_value"]=>
  string(1) "0"
  ["local_value"]=>
  string(1) "0"
  ["access"]=>
  int(7)
}
array(3) {
  ["global_value"]=>
  string(2) "cb"
  ["local_value"]=>
  string(2) "cb"
  ["access"]=>
  int(7)
}
array(3) {
  ["global_value"]=>
  string(1) "0"
  ["local_value"]=>
  string(1) "0"
  ["access"]=>
  int(7)
}
string(1) "0"
array(5) {
  [0]=>
  string(13) "assert.active"
  [1]=>
  string(11) "assert.bail"
  [2]=>
  string(15) "assert.callback"
  [3]=>
  string(16) "assert.exception"
  [4]=>
  string(14) "assert.warning"
}
bool(true)
bool(true)
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
string(2) "cb"
string(1) "0"
string(1) "1"
2|zend.assertions may be completely enabled or disabled only in php.ini
bool(false)
"##
    );
}

/// Verifies a startup `zend.assertions=-1` compiles every call away and refuses to enable
/// assertions at run time, as PHP 8.5.12 does with `-d zend.assertions=-1`.
#[test]
fn test_core_assert_startup_negative_compiles_the_calls_away() {
    let out = compile_and_run_capture_with_ini(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function side(): bool { echo "evaluated\n"; return false; }
var_dump(ini_get("zend.assertions"), ini_get("assert.exception"), ini_get("assert.callback"));
var_dump(assert(side()));
$all = ini_get_all();
var_dump($all["zend.assertions"], $all["assert.callback"], $all["assert.exception"]);
var_dump(ini_get_all("core", false)["zend.assertions"], array_keys(array_filter(ini_get_all("standard", false), fn ($key) => str_starts_with($key, "assert."), ARRAY_FILTER_USE_KEY)));
var_dump(assert_options(ASSERT_CALLBACK), ini_set("zend.assertions", "1"), ini_get("zend.assertions"));
var_dump(ini_set("zend.assertions", "-1"));
"##,
        &[("zend.assertions".to_string(), "-1".to_string())],
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"string(2) "-1"
string(1) "1"
string(0) ""
bool(true)
array(3) {
  ["global_value"]=>
  string(2) "-1"
  ["local_value"]=>
  string(2) "-1"
  ["access"]=>
  int(7)
}
array(3) {
  ["global_value"]=>
  NULL
  ["local_value"]=>
  NULL
  ["access"]=>
  int(7)
}
array(3) {
  ["global_value"]=>
  string(1) "1"
  ["local_value"]=>
  string(1) "1"
  ["access"]=>
  int(7)
}
string(2) "-1"
array(5) {
  [0]=>
  string(13) "assert.active"
  [1]=>
  string(11) "assert.bail"
  [2]=>
  string(15) "assert.callback"
  [3]=>
  string(16) "assert.exception"
  [4]=>
  string(14) "assert.warning"
}
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
2|zend.assertions may be completely enabled or disabled only in php.ini
NULL
bool(false)
string(2) "-1"
string(2) "-1"
"##
    );
}

/// Verifies `assert.bail` without `assert.exception` warns, then ends the program with status 0
/// after the shutdown functions, as PHP 8.5.12's `zend_throw_unwind_exit()` does.
#[test]
fn test_core_assert_bail_exits_after_the_shutdown_functions() {
    let out = compile_and_run_capture(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
register_shutdown_function(function (): void { echo "shutdown ran\n"; });
ini_set("assert.exception", "0");
ini_set("assert.bail", "1");
echo "before\n";
assert(1 === 2);
echo "unreachable\n";
"##,
    );
    assert_eq!(
        out.stdout,
        r##"8192|ini_set(): assert.exception INI setting is deprecated
8192|ini_set(): assert.bail INI setting is deprecated
before
2|assert(): assert(1 === 2) failed
shutdown ran
"##
    );
    assert_eq!(out.status.code(), Some(0), "{}", out.stderr);
}

/// Verifies `assert.bail` with `assert.exception` reports the AssertionError as uncaught, skips
/// the `catch`, runs the shutdown functions and exits with 255, as PHP 8.5.12 does. The raw
/// capture keeps php's display copy of the report on stdout.
#[test]
fn test_core_assert_bail_with_exception_is_uncatchable() {
    let out = compile_and_run_capture_raw(
        r##"<?php
register_shutdown_function(function (): void { echo "shutdown ran\n"; });
@ini_set("assert.bail", "1");
try {
    assert(false, "bail with exception");
} catch (AssertionError $e) {
    echo "caught\n";
}
echo "unreachable\n";
"##,
    );
    assert!(
        out.stdout.starts_with("\nFatal error: Uncaught AssertionError: bail with exception in "),
        "stdout: {}\nstderr: {}",
        out.stdout,
        out.stderr
    );
    assert!(out.stdout.ends_with("shutdown ran\n"), "{}", out.stdout);
    assert!(!out.stdout.contains("caught\n") && !out.stdout.contains("unreachable"), "{}", out.stdout);
    assert_eq!(out.status.code(), Some(255), "{}", out.stderr);
}

/// Verifies the runtime owns and releases every description, converted message, thrown
/// Throwable and callback cell exactly once, under the heap debugger.
#[test]
fn test_core_assert_releases_descriptions_and_callbacks() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class Label { public function __toString(): string { return "label" . strlen("ab"); } }
for ($i = 0; $i < 3; $i++) {
    try { assert($i > 5, "n" . $i); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
    try { assert(false, new Label()); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
    try { assert(false, new LogicException("t" . $i)); } catch (LogicException $e) { echo $e->getMessage(), "\n"; }
    $d = $i % 2 ? null : "x" . $i;
    try { assert(false, $d); } catch (AssertionError $e) { echo "[", $e->getMessage(), "]\n"; }
    var_dump(assert(true, new Label()));
}
@assert_options(ASSERT_EXCEPTION, 0);
@assert_options(ASSERT_WARNING, 0);
for ($i = 0; $i < 2; $i++) {
    var_dump(assert(false, "w" . $i), assert(false, 3.5), assert(false, new Label()));
}
@assert_options(ASSERT_CALLBACK, function () {});
@assert_options(ASSERT_CALLBACK, "s" . strlen("a"));
var_dump(@assert_options(ASSERT_CALLBACK));
@ini_set("assert.callback", "cb" . strlen("a"));
@assert_options(ASSERT_WARNING, "1" . "");
var_dump(@assert_options(ASSERT_WARNING), ini_get("assert.warning"));
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    let rounds: String = (0..3)
        .map(|i| {
            let described = if i % 2 == 1 { String::new() } else { format!("x{i}") };
            format!("n{i}\nlabel2\nt{i}\n[{described}]\nbool(true)\n")
        })
        .collect();
    let quiet = "bool(false)\nbool(false)\nbool(false)\n".repeat(2);
    assert_eq!(out.stdout, format!("{rounds}{quiet}string(2) \"s1\"\nint(1)\nstring(1) \"1\"\n"));
}

/// Verifies an owned description or option cell is released when the object's `__toString()`
/// throws during the conversion, and a refused description leaks nothing, under the heap
/// debugger.
#[test]
fn test_core_assert_releases_cells_when_to_string_throws() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class Boom {
    public function __construct(private int $n) {}
    public function __toString(): string { throw new RuntimeException("boom" . $this->n); }
}
for ($i = 0; $i < 3; $i++) {
    try { assert(true, new Boom($i)); } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
    $mixed = $i > 1 ? new Boom($i) : "text" . $i;
    try { assert(false, $mixed); } catch (Throwable $e) { echo get_class($e), "|", $e->getMessage(), "\n"; }
    $list = $i > 99 ? "never" : [$i, "x" . $i];
    try { assert(false, $list); } catch (TypeError $e) { echo "TypeError\n"; }
    try { @assert_options(ASSERT_ACTIVE, new Boom($i)); } catch (RuntimeException $e) { echo "options|", $e->getMessage(), "\n"; }
}
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    let rounds: String = (0..3)
        .map(|i| {
            let failed = if i > 1 { format!("RuntimeException|boom{i}") } else { format!("AssertionError|text{i}") };
            format!("boom{i}\n{failed}\nTypeError\noptions|boom{i}\n")
        })
        .collect();
    assert_eq!(out.stdout, rounds);
}

/// Verifies `assert.callback` is called when an assertion fails, before the warning or the
/// exception, with the file, the line, null and the description (NUL bytes included, only when
/// there is one), as PHP 8.5.12 does: a function name, a `Class::method` string, an instance
/// array, a closure, a first-class callable, one set by `ini_set()`, a private method installed
/// inside its class, and `ini_restore()` forgetting it. The return value is ignored.
#[test]
fn test_core_assert_callback_receives_the_failure_like_php() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function cb($file, $line, $code, $description = "none") {
    echo "cb ", var_export($file === __FILE__, true), " ", $line, " ", var_export($code, true), " ", str_replace("\0", "\\0", $description), "\n";
    return "ignored";
}
class K {
    public static function s($file, $line, $code, $description = "none") { echo "K::s ", $line, " ", $description, "\n"; }
    public function m($file, $line, $code, $description = "none") { echo "K->m ", $description, "\n"; }
    private function p() { echo "K->p private\n"; }
    public function viaPrivate(): void {
        assert_options(ASSERT_CALLBACK, [$this, "p"]);
        try { assert(false); } catch (AssertionError $e) { echo "caught ", $e->getMessage(), "\n"; }
    }
}
ini_set("assert.exception", "0");
assert_options(ASSERT_CALLBACK, "cb");
var_dump(assert(1 > 2, "with desc"));
var_dump(call_user_func("assert", false));
assert_options(ASSERT_CALLBACK, "K::s");
assert(false);
assert_options(ASSERT_CALLBACK, [new K, "m"]);
assert(false, "arr");
assert_options(ASSERT_CALLBACK, function ($file, $line, $code, $description = null) { echo "closure ", $line, " ", var_export($description, true), "\n"; });
assert(false);
var_dump(assert_options(ASSERT_CALLBACK) instanceof Closure);
assert_options(ASSERT_CALLBACK, cb(...));
assert(false, "first-class");
ini_set("assert.callback", "cb");
assert(false, "from ini");
assert(false, "nul\0byte");
var_dump(assert(true, "passes"));
ini_set("assert.exception", "1");
(new K)->viaPrivate();
ini_restore("assert.callback");
var_dump(ini_get("assert.callback"));
try { assert(false, "restored"); } catch (AssertionError $e) { echo "caught ", $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        r##"8192|ini_set(): assert.exception INI setting is deprecated
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
cb true 18 NULL with desc
2|assert(): with desc failed
bool(false)
cb true 19 NULL none
2|assert(): Assertion failed
bool(false)
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
K::s 21 assert(false)
2|assert(): assert(false) failed
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
K->m arr
2|assert(): arr failed
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
closure 25 'assert(false)'
2|assert(): assert(false) failed
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
bool(true)
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
cb true 28 NULL first-class
2|assert(): first-class failed
8192|ini_set(): assert.callback INI setting is deprecated
cb true 30 NULL from ini
2|assert(): from ini failed
cb true 31 NULL nul\0byte
2|assert(): nul failed
bool(true)
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
K->p private
caught assert(false)
string(0) ""
caught restored
"##
    );
}

/// Verifies a callback that cannot be called raises php-src's `Invalid callback NAME, REASON`
/// Error, which becomes the AssertionError's previous exception, and an exception the callback
/// throws does the same; under `assert.exception=0` either propagates from `assert()`, and the
/// warning is skipped when an error handler would receive it, as PHP 8.5.12 does.
#[test]
fn test_core_assert_callback_errors_chain_like_php() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
foreach (["nope", "K::x", "Nope::x", 5, ["a"], [1, 2], [null, "m"], ["K", 3]] as $cb) {
    @assert_options(ASSERT_CALLBACK, $cb);
    try { assert(false, "d"); } catch (Throwable $e) {
        echo get_class($e), ": ", $e->getMessage();
        $p = $e->getPrevious();
        echo $p ? " <- " . get_class($p) . ": " . $p->getMessage() : "", "\n";
    }
}
class K {}
@assert_options(ASSERT_CALLBACK, function () { throw new RuntimeException("from callback"); });
try { assert(false, "d"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), " <- ", get_class($e->getPrevious()), "\n"; }
@ini_set("assert.exception", "0");
try { var_dump(assert(false, "w")); } catch (Throwable $e) { echo "caught ", get_class($e), ": ", $e->getMessage(), "\n"; }
@assert_options(ASSERT_CALLBACK, "nope");
try { var_dump(assert(false, "w2")); } catch (Throwable $e) { echo "caught ", get_class($e), ": ", $e->getMessage(), "\n"; }
@ini_set("assert.warning", "0");
try { var_dump(assert(false, "w3")); } catch (Throwable $e) { echo "caught ", get_class($e), ": ", $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        r##"8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
AssertionError: d <- Error: Invalid callback nope, function "nope" not found or invalid function name
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
AssertionError: d <- Error: Invalid callback K::x, class K does not have a method "x"
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
AssertionError: d <- Error: Invalid callback Nope::x, class "Nope" not found
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
AssertionError: d <- Error: Invalid callback 5, no array or string given
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
AssertionError: d <- Error: Invalid callback Array, array callback must have exactly two members
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
AssertionError: d <- Error: Invalid callback Array, first array member is not a valid class name or object
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
AssertionError: d <- Error: Invalid callback Array, first array member is not a valid class name or object
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
AssertionError: d <- Error: Invalid callback Array, second array member is not a valid method
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
AssertionError: d <- RuntimeException
8192|ini_set(): assert.exception INI setting is deprecated
caught RuntimeException: from callback
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
caught Error: Invalid callback nope, function "nope" not found or invalid function name
8192|ini_set(): assert.warning INI setting is deprecated
caught Error: Invalid callback nope, function "nope" not found or invalid function name
"##
    );
}

/// Verifies the `Invalid callback NAME, REASON` text php-src raises for an `assert.callback`
/// it cannot call, and the matching `register_shutdown_function()` TypeError, report method
/// visibility (`cannot access private/protected method C::m()`, `non-static method C::m()
/// cannot be called statically`) and the `self`/`parent`/`static` keywords outside a class
/// (`cannot access "self" when no class scope is active`), instead of the generic
/// `class C does not have a method "m"` / `class "self" not found` (#3151).
#[test]
fn test_core_assert_invalid_callback_reason_visibility_and_scope_words() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
class A {
    private function priv() {}
    protected static function prot() {}
}
$a = new A;
foreach ([[$a, 'priv'], ['A', 'prot'], 'A::prot', 'self::x', 'parent::x', 'static::x'] as $cb) {
    @assert_options(ASSERT_CALLBACK, $cb);
    try { assert(false, "d"); } catch (Throwable $e) { $p = $e->getPrevious(); echo "assert: ", $p ? $p->getMessage() : $e->getMessage(), "\n"; }
    try { register_shutdown_function($cb); } catch (Error $e) { echo "shutdown: ", $e->getMessage(), "\n"; }
}
restore_error_handler();
"##,
    );
    assert_eq!(
        out,
        r##"assert: Invalid callback A::priv, cannot access private method A::priv()
shutdown: register_shutdown_function(): Argument #1 ($callback) must be a valid callback, cannot access private method A::priv()
assert: Invalid callback A::prot, cannot access protected method A::prot()
shutdown: register_shutdown_function(): Argument #1 ($callback) must be a valid callback, cannot access protected method A::prot()
assert: Invalid callback A::prot, cannot access protected method A::prot()
shutdown: register_shutdown_function(): Argument #1 ($callback) must be a valid callback, cannot access protected method A::prot()
assert: Invalid callback self::x, cannot access "self" when no class scope is active
shutdown: register_shutdown_function(): Argument #1 ($callback) must be a valid callback, cannot access "self" when no class scope is active
assert: Invalid callback parent::x, cannot access "parent" when no class scope is active
shutdown: register_shutdown_function(): Argument #1 ($callback) must be a valid callback, cannot access "parent" when no class scope is active
assert: Invalid callback static::x, cannot access "static" when no class scope is active
shutdown: register_shutdown_function(): Argument #1 ($callback) must be a valid callback, cannot access "static" when no class scope is active
"##
    );
}

/// Verifies the startup `assert.callback` of `--ini` is called from `{main}`, a run-time value
/// replaces it, and an empty value or null falls back to it, as PHP 8.5.12 does with `-d`.
#[test]
fn test_core_assert_startup_callback_is_called() {
    let out = compile_and_run_capture_with_ini(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function startup_cb($file, $line, $code, $description = null) { echo "startup_cb ", $line, " ", var_export($description, true), "\n"; }
function other_cb($file, $line) { echo "other_cb ", $line, "\n"; }
var_dump(ini_get("assert.callback"));
try { assert(false); } catch (AssertionError $e) { echo "caught ", $e->getMessage(), "\n"; }
ini_set("assert.callback", "other_cb");
try { assert(false); } catch (AssertionError $e) { echo "caught ", $e->getMessage(), "\n"; }
ini_set("assert.callback", "");
try { assert(false, "empty falls back"); } catch (AssertionError $e) { echo "caught ", $e->getMessage(), "\n"; }
assert_options(ASSERT_CALLBACK, null);
try { assert(false, "null falls back"); } catch (AssertionError $e) { echo "caught ", $e->getMessage(), "\n"; }
restore_error_handler();
"##,
        &[("assert.callback".to_string(), "startup_cb".to_string())],
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"string(10) "startup_cb"
startup_cb 6 'assert(false)'
caught assert(false)
8192|ini_set(): assert.callback INI setting is deprecated
other_cb 8
caught assert(false)
startup_cb 10 'empty falls back'
caught empty falls back
8192|Constant ASSERT_CALLBACK is deprecated since 8.3, as assert_options() is deprecated
8192|Function assert_options() is deprecated since 8.3
startup_cb 12 'null falls back'
caught null falls back
"##
    );
}

/// Verifies `assert.bail` reports an exception the callback threw as `Warning: Uncaught ...`,
/// then runs the shutdown functions and exits with status 0, and a shutdown function that throws
/// afterwards is still fatal (255), as PHP 8.5.12's `zend_exception_error(..., E_WARNING)` and
/// `zend_throw_unwind_exit()` do. The raw capture keeps php's display copy on stdout.
#[test]
fn test_core_assert_bail_reports_the_callback_exception_as_a_warning() {
    let bail = r##"<?php
register_shutdown_function(function () { echo "shutdown\n"; });
@assert_options(ASSERT_CALLBACK, function () { throw new RuntimeException("cb throws"); });
@ini_set("assert.exception", "0");
@ini_set("assert.bail", "1");
assert(false);
echo "unreachable\n";
"##;
    let out = compile_and_run_capture_raw(bail);
    assert!(
        out.stdout.starts_with("\nWarning: assert(): assert(false) failed in "),
        "stdout: {}\nstderr: {}",
        out.stdout,
        out.stderr
    );
    assert!(out.stdout.contains("\nWarning: Uncaught RuntimeException: cb throws in "), "{}", out.stdout);
    assert!(out.stdout.ends_with(" on line 3\nshutdown\n"), "{}", out.stdout);
    assert!(!out.stdout.contains("unreachable") && !out.stdout.contains("Fatal error"), "{}", out.stdout);
    assert_eq!(out.status.code(), Some(0), "{}", out.stderr);

    let throwing_shutdown = bail.replace(
        r#"echo "shutdown\n"; }"#,
        r#"echo "shutdown\n"; throw new LogicException("from shutdown"); }"#,
    );
    let out = compile_and_run_capture_raw(&throwing_shutdown);
    assert!(out.stdout.contains("\nWarning: Uncaught RuntimeException: cb throws in "), "{}", out.stdout);
    assert!(
        out.stdout.contains("shutdown\n\nFatal error: Uncaught LogicException: from shutdown in "),
        "{}",
        out.stdout
    );
    assert_eq!(out.status.code(), Some(255), "{}", out.stderr);

    // Under display_errors=stderr only the reports go to stderr: once the warning is written,
    // a shutdown function prints to stdout again, as in PHP 8.5.
    let to_stderr = bail.replace(
        "@ini_set(\"assert.bail\", \"1\");",
        "@ini_set(\"assert.bail\", \"1\");\nini_set(\"display_errors\", \"stderr\");",
    );
    let out = compile_and_run_capture_raw(&to_stderr);
    assert_eq!(out.stdout, "shutdown\n", "stderr: {}", out.stderr);
    assert!(out.stderr.contains("Warning: Uncaught RuntimeException: cb throws in "), "{}", out.stderr);
    assert_eq!(out.status.code(), Some(0), "{}", out.stderr);
}

/// Verifies `@`, `error_reporting()` without `E_WARNING` and `display_errors=0` hide the
/// `Warning: Uncaught ...` report of an exception the callback threw under `assert.bail`, and
/// the program still runs the shutdown functions and exits with status 0, as PHP 8.5.12 does:
/// `zend_exception_error(..., E_WARNING)` goes through `php_error_cb()`.
#[test]
fn test_core_assert_bail_hides_the_callback_exception_like_a_warning() {
    for (setup, call) in [
        ("", "@assert(false);"),
        ("error_reporting(E_ALL & ~E_WARNING);", "assert(false);"),
        ("ini_set(\"display_errors\", \"0\");", "assert(false);"),
    ] {
        let out = compile_and_run_capture_raw(&format!(
            r##"<?php
register_shutdown_function(function () {{ echo "shutdown\n"; }});
@assert_options(ASSERT_CALLBACK, function () {{ throw new RuntimeException("cb throws"); }});
@ini_set("assert.exception", "0");
@ini_set("assert.bail", "1");
@ini_set("assert.warning", "0");
{setup}
echo "before\n";
{call}
echo "unreachable\n";
"##
        ));
        assert_eq!(out.stdout, "before\nshutdown\n", "{setup} {call}\nstderr: {}", out.stderr);
        assert_eq!(out.status.code(), Some(0), "{setup} {call}\nstderr: {}", out.stderr);
    }
}

/// Verifies every binding, argument array, refusal text and thrown exception of the callback
/// calls is released exactly once, under the heap debugger.
#[test]
fn test_core_assert_callback_calls_release_everything() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function cb($file, $line, $code, $description = null) { echo "cb ", $description, "\n"; }
class K {
    public function __construct(private string $tag) {}
    public function m($file, $line, $code, $description = null) { echo $this->tag, " ", $description, "\n"; }
}
for ($i = 0; $i < 3; $i++) {
    @assert_options(ASSERT_CALLBACK, "cb");
    try { assert(false, "s" . $i); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
    @assert_options(ASSERT_CALLBACK, [new K("k" . $i), "m"]);
    try { assert(false, "a" . $i); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
    $suffix = "c" . $i;
    @assert_options(ASSERT_CALLBACK, function ($file, $line, $code, $description = null) use ($suffix) { echo $suffix, " ", $description, "\n"; });
    try { assert(false); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
    @assert_options(ASSERT_CALLBACK, "missing" . $i);
    try { assert(false, "m" . $i); } catch (AssertionError $e) { echo $e->getPrevious()->getMessage(), "\n"; }
    @assert_options(ASSERT_CALLBACK, function () use ($i) { throw new RuntimeException("t" . $i); });
    try { assert(false, "t" . $i); } catch (AssertionError $e) { echo $e->getMessage(), " <- ", $e->getPrevious()->getMessage(), "\n"; }
    @ini_set("assert.exception", "0");
    try { var_dump(@assert(false, "w" . $i)); } catch (RuntimeException $e) { echo "caught ", $e->getMessage(), "\n"; }
    @ini_set("assert.exception", "1");
    @ini_set("assert.callback", "cb");
    try { assert(false, "i" . $i); } catch (AssertionError $e) { echo $e->getMessage(), "\n"; }
}
@assert_options(ASSERT_CALLBACK, null);
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"cb s0
s0
k0 a0
a0
c0 assert(false)
assert(false)
Invalid callback missing0, function "missing0" not found or invalid function name
t0 <- t0
caught t0
cb i0
i0
cb s1
s1
k1 a1
a1
c1 assert(false)
assert(false)
Invalid callback missing1, function "missing1" not found or invalid function name
t1 <- t1
caught t1
cb i1
i1
cb s2
s2
k2 a2
a2
c2 assert(false)
assert(false)
Invalid callback missing2, function "missing2" not found or invalid function name
t2 <- t2
caught t2
cb i2
i2
"##
    );
}

/// Verifies an error handler that throws on an assertion directive's deprecation sees the old
/// state, and the change still completes before the exception leaves `ini_set()`, as php-src's
/// handlers go on with the exception pending (PHP 8.5.12).
#[test]
fn test_core_assert_deprecation_thrown_by_a_handler_completes_the_change() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool {
    echo "handler sees ", var_export(ini_get("assert.warning"), true), " ", var_export(ini_get("assert.callback"), true), " ", var_export(@assert_options(ASSERT_CALLBACK), true), "\n";
    throw new ErrorException($message, 0, $no);
});
foreach (["assert.warning" => "0", "assert.exception" => "0", "assert.callback" => "cb"] as $directive => $value) {
    try { ini_set($directive, $value); } catch (ErrorException $e) { echo "caught ", $e->getMessage(), "\n"; }
    echo $directive, " = ", var_export(ini_get($directive), true), "\n";
}
try { ini_restore("assert.warning"); } catch (ErrorException $e) { echo "caught ", $e->getMessage(), "\n"; }
echo "assert.warning = ", var_export(ini_get("assert.warning"), true), "\n";
restore_error_handler();
var_dump(@assert_options(ASSERT_CALLBACK));
ini_set("assert.callback", "");
var_dump(@assert(false, "quiet"));
"##,
    );
    assert_eq!(
        out,
        r##"handler sees '1' '' NULL
caught ini_set(): assert.warning INI setting is deprecated
assert.warning = '0'
handler sees '0' '' NULL
caught ini_set(): assert.exception INI setting is deprecated
assert.exception = '0'
handler sees '0' '' NULL
caught ini_set(): assert.callback INI setting is deprecated
assert.callback = 'cb'
assert.warning = '1'
string(2) "cb"
bool(false)
"##
    );
}

/// Verifies a callback an error handler installs while the `assert.callback` deprecation runs
/// is released when the outer `ini_set()` stores its own value, under the heap debugger. The
/// value left matches PHP 8.5.12; php-src loses track of the handler's callback instead.
#[test]
fn test_core_assert_callback_installed_by_the_deprecation_handler_is_released() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
set_error_handler(function (int $no, string $message): bool {
    $tag = "h" . strlen($message);
    @assert_options(ASSERT_CALLBACK, function () use ($tag) { echo $tag, "\n"; });
    return true;
});
for ($i = 0; $i < 3; $i++) {
    ini_set("assert.callback", "cb" . $i);
}
restore_error_handler();
var_dump(@assert_options(ASSERT_CALLBACK), ini_get("assert.callback"));
@ini_set("assert.callback", "");
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"string(3) "cb2"
string(3) "cb2"
"##
    );
}

/// Verifies a destructor that throws while `ini_set('assert.callback', ...)` releases the old
/// callback does not stop the change: the new value is stored, then the exception leaves the
/// call, as PHP 8.5.12 does, and nothing leaks under the heap debugger.
#[test]
fn test_core_assert_old_callback_destructor_throwing_completes_the_change() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class Loud {
    public function __construct(public string $name) {}
    public function __invoke($file, $line, $code, $description = null) { echo $this->name, " called\n"; }
    public function __destruct() { echo $this->name, " destroyed\n"; throw new LogicException("from " . $this->name); }
}
for ($i = 0; $i < 2; $i++) {
    @assert_options(ASSERT_CALLBACK, new Loud("old" . $i));
    try { @ini_set("assert.callback", "cb" . $i); } catch (LogicException $e) { echo "caught ", $e->getMessage(), "\n"; }
    var_dump(ini_get("assert.callback"), @assert_options(ASSERT_CALLBACK));
}
@ini_set("assert.callback", "");
echo "end\n";
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"old0 destroyed
caught from old0
string(3) "cb0"
string(3) "cb0"
old1 destroyed
caught from old1
string(3) "cb1"
string(3) "cb1"
end
"##
    );
}

/// Verifies a destructor that throws while the outer `ini_set()` releases the callback its
/// deprecation's error handler installed chains the handler's exception as its previous, as
/// php-src's `zend_objects_destroy_object()` does with a pending exception, and the change
/// still completes without leaking. php-src itself never releases that callback before
/// shutdown (see `docs/php/system-and-io.md`), so there the handler's exception leaves alone.
#[test]
fn test_core_assert_handler_callback_destructor_chains_the_deprecation_exception() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class Loud {
    public function __construct(public string $name) {}
    public function __invoke($file, $line, $code, $description = null) { echo $this->name, " called\n"; }
    public function __destruct() { echo $this->name, " destroyed\n"; throw new LogicException("from " . $this->name); }
}
set_error_handler(function (int $no, string $message): bool {
    if (!str_starts_with($message, "ini_set")) { return true; }
    @assert_options(ASSERT_CALLBACK, new Loud("handler" . strlen($message)));
    throw new ErrorException($message, 0, $no);
});
for ($i = 0; $i < 3; $i++) {
    try {
        ini_set("assert.callback", "cb" . $i);
    } catch (Exception $e) {
        echo get_class($e), " ", $e->getMessage(), " <- ", get_class($e->getPrevious()), " ", $e->getPrevious()->getMessage(), "\n";
    }
    var_dump(ini_get("assert.callback"), @assert_options(ASSERT_CALLBACK));
}
restore_error_handler();
@ini_set("assert.callback", "");
echo "end\n";
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"handler52 destroyed
LogicException from handler52 <- ErrorException ini_set(): assert.callback INI setting is deprecated
string(3) "cb0"
string(3) "cb0"
handler52 destroyed
LogicException from handler52 <- ErrorException ini_set(): assert.callback INI setting is deprecated
string(3) "cb1"
string(3) "cb1"
handler52 destroyed
LogicException from handler52 <- ErrorException ini_set(): assert.callback INI setting is deprecated
string(3) "cb2"
string(3) "cb2"
end
"##
    );
}

/// Verifies an error handler that throws for the `ini_set('assert.callback', ...)` deprecation
/// sees the old callback dropped and the new one not yet called, and the callback is still
/// stored, bound and called by a later failed assertion, as PHP 8.5.12 does.
#[test]
fn test_core_assert_callback_survives_a_throwing_deprecation_handler() {
    let out = compile_and_run(
        r##"<?php
function old_cb($file, $line, $code, $description = null) { echo "old_cb ", $description, "\n"; }
function cb($file, $line, $code, $description = null) { echo "cb ", $description, "\n"; }
@assert_options(ASSERT_CALLBACK, "old_cb");
set_error_handler(function (int $no, string $message): bool {
    echo "handler sees ", var_export(ini_get("assert.callback"), true), " ", var_export(@assert_options(ASSERT_CALLBACK), true), "\n";
    try { assert(false, "inside the handler"); } catch (AssertionError $e) { echo "inner ", $e->getMessage(), "\n"; }
    throw new ErrorException($message, 0, $no);
});
try { ini_set("assert.callback", "cb"); } catch (ErrorException $e) { echo "caught ", $e->getMessage(), "\n"; }
restore_error_handler();
var_dump(ini_get("assert.callback"));
try { assert(false, "after"); } catch (AssertionError $e) { echo "outer ", $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        r##"handler sees '' NULL
inner inside the handler
caught ini_set(): assert.callback INI setting is deprecated
string(2) "cb"
cb after
outer after
"##
    );
}

/// A literal `call_user_func()` or `call_user_func_array()` of `ini_set()`, `ini_alter()` or
/// `assert_options()` stores `assert.callback` as a direct call does, so the callback it names
/// stays in the program even when nothing else calls it, and the next failed assertion calls it
/// as PHP 8.5.12 does (#2875).
#[test]
fn test_core_assert_callback_installed_through_call_user_func_is_kept() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
function a_cb($file, $line, $code, $description = "none") { echo "a_cb ", $description, "\n"; }
function b_cb($file, $line, $code, $description = "none") { echo "b_cb ", $description, "\n"; }
function c_cb($file, $line, $code, $description = "none") { echo "c_cb ", $description, "\n"; }
ini_set("assert.exception", "0");
call_user_func('ini_set', 'assert.callback', 'a_cb');
var_dump(assert(false, "ini_set"));
call_user_func_array('INI_ALTER', ['option' => 'assert.callback', 'value' => 'b_cb']);
var_dump(assert(false, "ini_alter"));
call_user_func('assert_options', ASSERT_CALLBACK, 'c_cb');
var_dump(assert(false, "assert_options"));
"##,
    );
    assert_eq!(
        out,
        "a_cb ini_set\nbool(false)\nb_cb ini_alter\nbool(false)\nc_cb assert_options\nbool(false)\n"
    );
}

/// A call through a literal string callee, `('ini_set')(...)` or `('assert_options')(...)`,
/// stores `assert.callback` as `call_user_func()` does, so the callback it names stays in the
/// program and a failed assertion calls it as PHP 8.5.12 does.
#[test]
fn test_core_assert_callback_installed_through_a_string_callee_is_kept() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
function a_cb($file, $line, $code, $description = "none") { echo "a_cb ", $description, "\n"; }
function c_cb($file, $line, $code, $description = "none") { echo "c_cb ", $description, "\n"; }
ini_set("assert.exception", "0");
('ini_set')('assert.callback', 'a_cb');
var_dump(assert(false, "ini_set"));
('ASSERT_OPTIONS')(ASSERT_CALLBACK, 'c_cb');
var_dump(assert(false, "assert_options"));
"##,
    );
    assert_eq!(out, "a_cb ini_set\nbool(false)\nc_cb assert_options\nbool(false)\n");
}

/// `ini_set()` and `assert_options()` given their arguments through a spread of a literal
/// array, indexed or keyed by parameter name, store `assert.callback` as the written-out call
/// does, so the callback stays in the program and a failed assertion calls it as PHP 8.5.12
/// does.
#[test]
fn test_core_assert_callback_installed_through_a_literal_spread_is_kept() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
function a_cb($file, $line, $code, $description = "none") { echo "a_cb ", $description, "\n"; }
function c_cb($file, $line, $code, $description = "none") { echo "c_cb ", $description, "\n"; }
function e_cb($file, $line, $code, $description = "none") { echo "e_cb ", $description, "\n"; }
ini_set("assert.exception", "0");
ini_set(...["assert.callback", "a_cb"]);
var_dump(assert(false, "indexed"));
ini_set(...["option" => "assert.callback", "value" => "e_cb"]);
var_dump(assert(false, "named"));
assert_options(...[ASSERT_CALLBACK, "c_cb"]);
var_dump(assert(false, "assert_options"));
"##,
    );
    assert_eq!(
        out,
        "a_cb indexed\nbool(false)\ne_cb named\nbool(false)\nc_cb assert_options\nbool(false)\n"
    );
}

/// An option given through a spread keyed by parameter name, followed by a spread of the
/// callback, stores `assert.callback` through `ini_set()`, `assert_options()` and a string
/// callee alike, so the callback stays in the program and a failed assertion calls it as
/// PHP 8.5.12 does.
#[test]
fn test_core_assert_callback_installed_through_a_named_then_indexed_spread_is_kept() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
function f_cb($file, $line, $code, $description = "none") { echo "f_cb ", $description, "\n"; }
function g_cb($file, $line, $code, $description = "none") { echo "g_cb ", $description, "\n"; }
function h_cb($file, $line, $code, $description = "none") { echo "h_cb ", $description, "\n"; }
ini_set("assert.exception", "0");
ini_set(...["option" => "assert.callback"], ...["f_cb"]);
var_dump(assert(false, "ini_set"));
assert_options(...["option" => ASSERT_CALLBACK], ...["g_cb"]);
var_dump(assert(false, "assert_options"));
('ini_set')(...["option" => "assert.callback"], ...["h_cb"]);
var_dump(assert(false, "string callee"));
"##,
    );
    assert_eq!(
        out,
        "f_cb ini_set\nbool(false)\ng_cb assert_options\nbool(false)\nh_cb string callee\nbool(false)\n"
    );
}

/// `forward_static_call()` and `forward_static_call_array()` of `ini_set()`, `ini_alter()` or
/// `assert_options()` store `assert.callback` as `call_user_func*()` does, so callbacks named
/// only there stay in the program and the next failed assertion calls them as PHP 8.5.12 does
/// (#2875).
#[test]
fn test_core_assert_callback_installed_through_forward_static_call_is_kept() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
function f_cb($file, $line, $code, $description = "none") { echo "f_cb ", $description, "\n"; }
function g_cb($file, $line, $code, $description = "none") { echo "g_cb ", $description, "\n"; }
function h_cb($file, $line, $code, $description = "none") { echo "h_cb ", $description, "\n"; }
function k_cb($file, $line, $code, $description = "none") { echo "k_cb ", $description, "\n"; }
ini_set("assert.exception", "0");
class K {
    public static function install(): void {
        forward_static_call('ini_set', 'assert.callback', 'f_cb');
        var_dump(assert(false, "forward ini_set"));
        forward_static_call('assert_options', ASSERT_CALLBACK, 'g_cb');
        var_dump(assert(false, "forward assert_options"));
        forward_static_call_array('ini_alter', ['assert.callback', 'h_cb']);
        var_dump(assert(false, "forward_array ini_alter"));
        forward_static_call_array('assert_options', ['option' => ASSERT_CALLBACK, 'value' => 'k_cb']);
        var_dump(assert(false, "forward_array named"));
    }
}
K::install();
"##,
    );
    assert_eq!(
        out,
        "f_cb forward ini_set\nbool(false)\ng_cb forward assert_options\nbool(false)\n\
         h_cb forward_array ini_alter\nbool(false)\nk_cb forward_array named\nbool(false)\n"
    );
}

/// An `ini_set()` given its arguments through a spread known only at run time may store
/// `assert.callback`, so every callable stays in the program and the failed assertion calls
/// the one it names, as PHP 8.5.12 does.
#[test]
fn test_core_assert_callback_installed_through_a_runtime_spread_is_kept() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
function d_cb($file, $line, $code, $description = "none") { echo "d_cb ", $description, "\n"; }
ini_set("assert.exception", "0");
$args = ["assert.callback", "d_cb"];
ini_set(...$args);
var_dump(assert(false, "dynamic"));
"##,
    );
    assert_eq!(out, "d_cb dynamic\nbool(false)\n");
}

/// An `ini_set()` whose directive is known only at run time can store `assert.callback`, so
/// the callback it names stays in the program even when nothing else calls it, and a failed
/// assertion calls it as PHP 8.5.12 does.
#[test]
fn test_core_assert_callback_set_through_a_dynamic_directive_is_kept() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
function only_cb($file, $line, $code, $description = "none") {
    echo "only_cb ", $line, " ", $description, "\n";
}
ini_set("assert.exception", "0");
ini_set($argc > 0 ? "assert.callback" : "other", "only_cb");
var_dump(assert(false, "dynamic"));
"##,
    );
    assert_eq!(out, "only_cb 8 dynamic\nbool(false)\n");
}

/// A failed direct `assert()` resolves the callback in the scope of the code that called it, as
/// PHP 8.5.12 does: a private method installed from the global scope is called from inside its
/// class, from a static method, a closure, an arrow function, a closure bound to the class, and
/// a method a trait gives the class (#2875). The resolvers stay invisible to PHP names, and
/// every binding is released under the heap debugger.
#[test]
fn test_core_assert_callback_resolves_in_the_scope_of_the_failing_assert() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
ini_set("assert.exception", "0");
ini_set("assert.warning", "0");
class A {
    private function priv($file, $line, $code, $description = null) { echo "A::priv ", $description, "\n"; }
    private static function sp($file, $line, $code, $description = null) { echo "A::sp ", $description, "\n"; }
    public function inst() { var_dump(assert(false, "instance method")); }
    public static function stat() { var_dump(assert(false, "static method")); }
    public function viaClosure() { $f = function () { var_dump(assert(false, "closure")); }; $f(); }
    public function viaArrow() { $f = fn() => assert(false, "arrow function"); var_dump($f()); }
}
trait T { public function fromTrait() { var_dump(assert(false, "trait method")); } }
class U { use T; private function up($file, $line, $code, $description = null) { echo "U::up ", $description, "\n"; } }
$a = new A;
assert_options(ASSERT_CALLBACK, [$a, 'priv']);
$a->inst();
A::stat();
$a->viaClosure();
$a->viaArrow();
$bound = Closure::bind(function () { var_dump(assert(false, "bound closure of " . get_class($this))); }, $a, A::class);
$bound();
call_user_func('assert_options', ASSERT_CALLBACK, ['A', 'sp']);
A::stat();
$u = new U;
assert_options(ASSERT_CALLBACK, [$u, 'up']);
$u->fromTrait();
var_dump(is_callable('@assert_callback'), function_exists('@assert_callback'));
assert_options(ASSERT_CALLBACK, null);
restore_error_handler();
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "A::priv instance method\nbool(false)\nA::priv static method\nbool(false)\n\
         A::priv closure\nbool(false)\nA::priv arrow function\nbool(false)\n\
         A::priv bound closure of A\nbool(false)\nA::sp static method\nbool(false)\n\
         U::up trait method\nbool(false)\nbool(false)\nbool(false)\n"
    );
}

/// A callback stored through `call_user_func()` or `eval()` is called by the next failed
/// assertion, direct or not, as PHP 8.5.12 does (#2875): a direct `assert()` resolves it in its
/// caller's scope, and an `assert()` called through `call_user_func()` or inside `eval()` keeps
/// the binding a direct install made, else resolves it in the global scope.
#[test]
fn test_core_assert_callback_stored_dynamically_is_called_by_the_next_failure() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
function cb($file, $line, $code, $description = null) { echo "cb ", $description, "\n"; }
class K {
    private function priv($file, $line, $code, $description = null) { echo "K::priv ", $description, "\n"; }
    public function install() { call_user_func('assert_options', ASSERT_CALLBACK, [$this, 'priv']); }
    public function fail() { var_dump(assert(false, "in K")); }
}
ini_set("assert.exception", "0");
call_user_func('assert_options', ASSERT_CALLBACK, 'cb');
var_dump(assert(false, "direct"));
var_dump(call_user_func('assert', false, "through call_user_func"));
assert_options(ASSERT_CALLBACK, 'cb');
var_dump(call_user_func('assert', false, "bound by a direct install"));
$k = new K;
$k->install();
$k->fail();
eval($argc > 0 ? 'assert_options(ASSERT_CALLBACK, function ($file, $line, $code, $description = null) { echo "eval cb ", $description, "\n"; });' : '');
var_dump(assert(false, "after eval"));
eval($argc > 0 ? 'var_dump(assert(false, "inside eval"));' : '');
assert_options(ASSERT_CALLBACK, null);
restore_error_handler();
"##,
    );
    assert_eq!(
        out,
        "cb direct\nbool(false)\ncb through call_user_func\nbool(false)\n\
         cb bound by a direct install\nbool(false)\nK::priv in K\nbool(false)\n\
         eval cb after eval\nbool(false)\neval cb inside eval\nbool(false)\n"
    );
}

/// A failed assertion's binding is released once the callback returned: a callback object that
/// replaces itself while it runs is destroyed then, and an exception its destructor throws takes
/// the callback's exception as its previous. php-src destroys it inside the `assert_options()`
/// call that replaces it (where PHP 8.5.12 can read the freed object), so elephc's order is the
/// documented difference; every binding is released under the heap debugger.
#[test]
fn test_core_assert_failure_binding_releases_a_callback_replaced_while_it_runs() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
ini_set("assert.exception", "0");
ini_set("assert.warning", "0");
class Cb {
    public function __construct(private string $name) {}
    public function __invoke($file, $line, $code, $description = null) {
        echo $this->name, " ", $description, "\n";
        assert_options(ASSERT_CALLBACK, 'other');
        echo $this->name, " replaced\n";
    }
    public function __destruct() { echo "destruct ", $this->name, "\n"; }
}
class Thrower {
    public function __invoke($file, $line, $code, $description = null) {
        assert_options(ASSERT_CALLBACK, null);
        throw new RuntimeException("from the callback");
    }
    public function __destruct() { throw new LogicException("from the destructor"); }
}
function other($file, $line, $code, $description = null) { echo "other ", $description, "\n"; }
class K { public static function run() { assert(false, "in K"); } }
call_user_func('assert_options', ASSERT_CALLBACK, new Cb("one"));
assert(false, "first");
assert(false, "second");
call_user_func('assert_options', ASSERT_CALLBACK, new Cb("two"));
K::run();
call_user_func('assert_options', ASSERT_CALLBACK, new Thrower);
try { assert(false, "third"); } catch (Throwable $e) {
    echo get_class($e), ": ", $e->getMessage(), " <- ", $e->getPrevious()->getMessage(), "\n";
}
restore_error_handler();
"##,
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "one first\none replaced\ndestruct one\nother second\ntwo in K\ntwo replaced\n\
         destruct two\nLogicException: from the destructor <- from the callback\n"
    );
}

/// A global helper's `assert()` resolves the callback in the global scope even when the EIR
/// inliner could splice the helper into a method, as PHP 8.5.12 does: a private method the class
/// installed is called by the method's own failed assertion and refused by the helper's, with
/// the optimizer on and off. The fixture catches nothing, since a module that catches keeps
/// every raising callee a call.
#[test]
fn test_core_assert_callback_of_an_inlinable_global_helper_resolves_globally() {
    let source = r##"<?php
ini_set("assert.exception", "0");
ini_set("assert.warning", "0");
function fail(): void { assert(false, "global helper"); }
class A {
    private function priv($file, $line, $code, ?string $description = null): void { echo "A::priv ", $description, "\n"; }
    public function install(): void { assert_options(ASSERT_CALLBACK, [$this, "priv"]); }
    public function direct(): void { assert(false, "method"); }
    public function viaHelper(): void { fail(); }
}
$a = new A;
$a->install();
$a->direct();
$a->viaHelper();
echo "unreachable\n";
"##;
    for out in [compile_and_run_capture(source), without_ir_opt(|| compile_and_run_capture(source))] {
        // The codegen harness reports the uncaught fatal on stderr.
        let all = format!("{}{}", out.stdout, out.stderr);
        assert!(all.contains("A::priv method\n"), "{all}");
        assert!(all.contains("Uncaught Error: Invalid callback A::priv, "), "{all}");
        assert!(!all.contains("global helper\n"), "{all}");
        assert!(!all.contains("unreachable"), "{all}");
    }
}

/// A private method installed from inside its class is refused by a failed direct `assert()`
/// outside the class, as PHP 8.5.12 does: the callback is resolved where the assertion fails,
/// not where it was installed, and the method's own failures still call it (#2875).
#[test]
fn test_core_assert_private_callback_installed_in_its_class_is_refused_outside() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
ini_set("assert.exception", "0");
ini_set("assert.warning", "0");
class A {
    private function priv($file, $line, $code, ?string $description = null): void { echo "A::priv ", $description, "\n"; }
    public function install(): void { assert_options(ASSERT_CALLBACK, [$this, "priv"]); }
    public function direct(): void { var_dump(assert(false, "method")); }
}
function outside(): void { assert(false, "function"); }
$a = new A;
$a->install();
$a->direct();
foreach (["global scope", "function"] as $where) {
    try {
        $where === "function" ? outside() : assert(false, $where);
        echo $where, ": called\n";
    } catch (Error $e) {
        echo $where, ": ", get_class($e), str_starts_with($e->getMessage(), "Invalid callback A::priv, ") ? " refused" : " " . $e->getMessage(), "\n";
    }
}
$a->direct();
assert_options(ASSERT_CALLBACK, null);
restore_error_handler();
"##,
    );
    assert_eq!(
        out,
        "A::priv method\nbool(false)\nglobal scope: Error refused\nfunction: Error refused\n\
         A::priv method\nbool(false)\n"
    );
}

/// A failed assertion's warning and `AssertionError` name the `assert()` line even when the
/// failure binding's drop runs the replaced callback's destructor, which reports its own notice,
/// as PHP 8.5.12 does.
#[test]
fn test_core_assert_failure_binding_drop_keeps_the_assert_site() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message, string $file, int $line): bool {
    if ($no === E_WARNING || $no === E_USER_NOTICE) { echo $message, " (line ", $line, ")\n"; }
    return true;
});
class Cb {
    public function __invoke($file, $line, $code, $description = null) { echo "callback ", $description, "\n"; assert_options(ASSERT_CALLBACK, null); }
    public function __destruct() { trigger_error("destructor notice", E_USER_NOTICE); }
}
class K {
    public static function warn() {
        assert(false, "warning");
    }
    public static function raise() {
        try {
            assert(false, "exception");
        } catch (AssertionError $e) { echo get_class($e), " (line ", $e->getLine(), ")\n"; }
    }
}
ini_set("assert.exception", "0");
ini_set("assert.warning", "1");
call_user_func('assert_options', ASSERT_CALLBACK, new Cb);
K::warn();
ini_set("assert.exception", "1");
call_user_func('assert_options', ASSERT_CALLBACK, new Cb);
K::raise();
restore_error_handler();
"##,
    );
    assert_eq!(
        out,
        "callback warning\ndestructor notice (line 8)\nassert(): warning failed (line 12)\n\
         callback exception\ndestructor notice (line 8)\nAssertionError (line 16)\n"
    );
}

/// A callback stored by invoking a declared `callable` parameter named `assert_options` is called
/// by the next failed assertion, as PHP 8.5.12 does: the parameter can name any builtin, so the
/// program gets its resolvers although nothing else in it can store a callback.
#[test]
fn test_core_assert_callback_stored_through_a_callable_parameter_is_called() {
    let out = compile_and_run(
        r##"<?php
function cb($file, $line, $code, $description = null) { echo "cb ", $description, "\n"; }
function install(callable $f): void { @$f(ASSERT_CALLBACK, "cb"); }
class K { public static function run(): void { assert(false, "in K"); } }
install("assert_options");
try { K::run(); } catch (AssertionError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(out, "cb in K\nAssertionError: in K\n");
}

/// `assert()` reached through `call_user_func('assert')`, `call_user_func_array('assert')` or a
/// variable holding `'assert'` is compiled as a direct call, so it resolves the callback in the
/// caller's scope and binds its description by the calling file, as PHP 8.5.10 does: a private
/// callback installed globally is called inside its class, and `strict_types` refuses an int
/// description. An `assert()` named only at run time keeps the installing binding, which here
/// was made inside the class.
#[test]
fn test_core_assert_statically_named_wrapper_forms_resolve_in_the_caller_scope() {
    let out = compile_and_run(
        r##"<?php
declare(strict_types=1);
set_error_handler(function (int $no, string $message): bool { return true; });
ini_set("assert.exception", "0");
ini_set("assert.warning", "0");
class K {
    private function priv($file, $line, $code, $description = null) { echo "K::priv ", $description, "\n"; }
    public function direct() { assert(false, 'direct'); }
    public function viaLiteral() { call_user_func('assert', false, 'literal'); }
    public function viaArray() { call_user_func_array('assert', [false, 'array']); }
    public function viaVariable() { $f = 'assert'; $f(false, 'variable'); }
    public function viaName() { $name = trim(' assert '); $name(false, 'run-time name'); }
    public function install() { assert_options(ASSERT_CALLBACK, [$this, 'priv']); }
    public function strict() {
        try { call_user_func('assert', false, 1); } catch (TypeError $e) { echo "literal: ", $e->getMessage(), "\n"; }
        try { call_user_func_array('assert', [false, 2]); } catch (TypeError $e) { echo "array: ", $e->getMessage(), "\n"; }
        try { $f = 'assert'; $f(false, 3); } catch (TypeError $e) { echo "variable: ", $e->getMessage(), "\n"; }
    }
}
$k = new K;
assert_options(ASSERT_CALLBACK, [$k, 'priv']);
$k->direct();
$k->viaLiteral();
$k->viaArray();
$k->viaVariable();
$k->strict();
$k->install();
$k->viaLiteral();
$k->viaName();
"##,
    );
    let refused = "assert(): Argument #2 ($description) must be of type Throwable|string|null, int given";
    assert_eq!(
        out,
        format!(
            "K::priv direct\nK::priv literal\nK::priv array\nK::priv variable\n\
             literal: {refused}\narray: {refused}\nvariable: {refused}\n\
             K::priv literal\nK::priv run-time name\n"
        )
    );
}

/// `call_user_func('assert')` with named arguments or a spread, and `call_user_func_array('assert')`
/// with a run-time array, reach `assert()` through the callable wrapper and keep the installing
/// binding: a private callback installed globally is refused inside its class, where PHP 8.5.10
/// calls it (#3156), while a binding made inside the class is kept. A variable holding `'assert'`
/// called with named arguments stays a direct call and resolves in the caller's scope.
#[test]
fn test_core_assert_wrapper_reached_call_user_func_forms_keep_the_installing_binding() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { return true; });
ini_set("assert.exception", "0");
ini_set("assert.warning", "0");
class K {
    private function priv($file, $line, $code, $description = null) { echo "K::priv ", $description, "\n"; }
    public function named() { call_user_func('assert', assertion: false, description: 'named'); }
    public function spread() { call_user_func('assert', ...[false, 'spread']); }
    public function runtimeArray() { $args = [false, 'runtime array']; call_user_func_array('assert', $args); }
    public function callbackNamed() { call_user_func(callback: 'assert', assertion: false, description: 'callback named'); }
    public function variableNamed() { $f = 'assert'; $f(assertion: false, description: 'variable named'); }
    public function install() { assert_options(ASSERT_CALLBACK, [$this, 'priv']); }
}
$k = new K;
$forms = ['named', 'spread', 'runtimeArray', 'callbackNamed', 'variableNamed'];
assert_options(ASSERT_CALLBACK, [$k, 'priv']);
foreach ($forms as $m) {
    try { $k->$m(); } catch (Error $e) { echo $m, ": ", $e->getMessage(), "\n"; }
}
$k->install();
foreach ($forms as $m) {
    try { $k->$m(); } catch (Error $e) { echo $m, ": ", $e->getMessage(), "\n"; }
}
"##,
    );
    let refused = "Invalid callback K::priv, class K does not have a method \"priv\"";
    assert_eq!(
        out,
        format!(
            "named: {refused}\nspread: {refused}\nruntimeArray: {refused}\ncallbackNamed: {refused}\n\
             K::priv variable named\nK::priv named\nK::priv spread\nK::priv runtime array\n\
             K::priv callback named\nK::priv variable named\n"
        )
    );
}
