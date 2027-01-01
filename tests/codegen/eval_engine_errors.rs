//! Purpose:
//! End-to-end tests for engine errors that code run through `eval()` can catch: refused
//! parameter and return types, division by zero, operand types, builtin arguments and invalid
//! regular expressions.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Expected output is the real output of `php` 8.5 for the same program.
//! - The eval source is chosen at run time (`$argc > 0 ? ... : ''`) so the Magician interpreter,
//!   not the ahead-of-time compiler, executes it.
//! - Every program catches errors inside the fragment and goes on; the bundle also catches some
//!   in the calling code. Before, each of them ended the program with
//!   `Fatal error: eval() runtime failed`.

use crate::support::*;

/// Refused arguments and returns of eval-declared functions and methods.
const TYPES_PHP: &str = r#"<?php
$source = $argc > 0 ? '
class EvalErrBox {
    public function take(int $n): int { return $n; }
    public static function lost(): int { }
    public static function wrong(): int { return "x"; }
    public static function quit(): never { }
}
function eval_err_message(Throwable $e): string {
    return get_class($e) . ": " . explode(", called", $e->getMessage())[0];
}
function eval_err_probe(string $label, callable $call): void {
    try {
        $call();
        echo $label, ": no error\n";
    } catch (Error $e) {
        echo $label, ": ", eval_err_message($e), "\n";
    }
}
eval_err_probe("method", function () { return (new EvalErrBox)->take("abc"); });
eval_err_probe("array", function () { return (new EvalErrBox)->take([]); });
eval_err_probe("numeric", function () { return (new EvalErrBox)->take("12"); });
eval_err_probe("missing return", function () { return EvalErrBox::lost(); });
eval_err_probe("wrong return", function () { return EvalErrBox::wrong(); });
eval_err_probe("never", function () { return EvalErrBox::quit(); });
eval_err_probe("missing class", function () { return EvalErrNowhere::go(); });
eval_err_probe("intersection", function () {
    $f = "eval_err_both";
    return $f(new ArrayObject([]));
});
function eval_err_both(Countable&Stringable $v): void { }
' : '';
eval($source);
function outer_probe(string $code): void {
    try {
        eval($code);
        echo "outer: no error\n";
    } catch (TypeError $e) {
        echo "outer: ", explode(", called", $e->getMessage())[0], "\n";
    } finally {
        echo "finally\n";
    }
}
outer_probe($argc > 0 ? '(new EvalErrBox)->take("abc");' : '');
echo "still running\n";
"#;

/// PHP 8.5's output for [`TYPES_PHP`].
const TYPES_PHP_OUTPUT: &str = r#"method: TypeError: EvalErrBox::take(): Argument #1 ($n) must be of type int, string given
array: TypeError: EvalErrBox::take(): Argument #1 ($n) must be of type int, array given
numeric: no error
missing return: TypeError: EvalErrBox::lost(): Return value must be of type int, none returned
wrong return: TypeError: EvalErrBox::wrong(): Return value must be of type int, string returned
never: TypeError: EvalErrBox::quit(): never-returning method must not implicitly return
missing class: Error: Class "EvalErrNowhere" not found
intersection: TypeError: eval_err_both(): Argument #1 ($v) must be of type Countable&Stringable, ArrayObject given
outer: EvalErrBox::take(): Argument #1 ($n) must be of type int, string given
finally
still running
"#;

/// Arithmetic operands, divisors and shift counts PHP refuses.
const ARITHMETIC_PHP: &str = r#"<?php
$source = $argc > 0 ? '
function eval_arith(string $label, callable $call): void {
    try {
        echo $label, " = ", json_encode($call()), "\n";
    } catch (Error $e) {
        echo $label, ": ", get_class($e), ": ", $e->getMessage(), "\n";
    }
}
$zero = 0; $list = [1]; $object = new stdClass; $min = PHP_INT_MIN; $minus = -1;
eval_arith("1 / 0", function () use ($zero) { return 1 / $zero; });
eval_arith("1 / 0.0", function () { return 1 / 0.0; });
eval_arith("1 % 0", function () use ($zero) { return 1 % $zero; });
eval_arith("min % -1", function () use ($min, $minus) { return $min % $minus; });
eval_arith("1 << -1", function () use ($minus) { return 1 << $minus; });
eval_arith("1 >> -1", function () use ($minus) { return 1 >> $minus; });
eval_arith("intdiv zero", function () use ($zero) { return intdiv(1, $zero); });
eval_arith("intdiv min", function () use ($min, $minus) { return intdiv($min, $minus); });
eval_arith("intdiv", function () { return intdiv(-7, 2); });
eval_arith("call_user_func", function () use ($zero) { return call_user_func("intdiv", 1, $zero); });
eval_arith("array + int", function () use ($list) { return $list + 1; });
eval_arith("int - array", function () use ($list) { return 1 - $list; });
eval_arith("array + array", function () use ($list) { return $list + [5, 6]; });
eval_arith("object * int", function () use ($object) { return $object * 2; });
eval_arith("array % null", function () use ($list) { return $list % null; });
eval_arith("bool ** array", function () use ($list) { return true ** $list; });
eval_arith("-array", function () use ($list) { return -$list; });
$n = 10;
try { $n /= $zero; } catch (DivisionByZeroError $zeroed) { echo "assign: ", $zeroed->getMessage(), ", kept ", $n, "\n"; }
try { $list *= 2; } catch (TypeError $refused) { echo "assign: ", $refused->getMessage(), ", kept ", count($list), "\n"; }
' : '';
eval($source);
try {
    eval($argc > 0 ? 'echo 5 % 0;' : '');
} catch (DivisionByZeroError $outer) {
    echo "outer: ", $outer->getMessage(), "\n";
}
echo "still running\n";
"#;

/// PHP 8.5's output for [`ARITHMETIC_PHP`].
const ARITHMETIC_PHP_OUTPUT: &str = r#"1 / 0 = 1 / 0: DivisionByZeroError: Division by zero
1 / 0.0 = 1 / 0.0: DivisionByZeroError: Division by zero
1 % 0 = 1 % 0: DivisionByZeroError: Modulo by zero
min % -1 = 0
1 << -1 = 1 << -1: ArithmeticError: Bit shift by negative number
1 >> -1 = 1 >> -1: ArithmeticError: Bit shift by negative number
intdiv zero = intdiv zero: DivisionByZeroError: Division by zero
intdiv min = intdiv min: ArithmeticError: Division of PHP_INT_MIN by -1 is not an integer
intdiv = -3
call_user_func = call_user_func: DivisionByZeroError: Division by zero
array + int = array + int: TypeError: Unsupported operand types: array + int
int - array = int - array: TypeError: Unsupported operand types: int - array
array + array = [1,6]
object * int = object * int: TypeError: Unsupported operand types: stdClass * int
array % null = array % null: TypeError: Unsupported operand types: array % null
bool ** array = bool ** array: TypeError: Unsupported operand types: bool ** array
-array = -array: TypeError: Unsupported operand types: array * int
assign: Division by zero, kept 10
assign: Unsupported operand types: array * int, kept 1
outer: Modulo by zero
still running
"#;

/// Builtin arguments of a type PHP does not convert.
const BUILTIN_ARGUMENTS_PHP: &str = r#"<?php
$source = $argc > 0 ? '
function eval_arg(string $label, callable $call): void {
    try {
        echo $label, " = ", json_encode($call()), "\n";
    } catch (Error $e) {
        echo $label, ": ", get_class($e), ": ", $e->getMessage(), "\n";
    }
}
eval_arg("stream_isatty", function () { return stream_isatty(1.5); });
eval_arg("intdiv", function () { return intdiv("a", 1); });
eval_arg("intdiv numeric", function () { return intdiv(" 8", "2"); });
eval_arg("count", function () { return count(5); });
eval_arg("strlen", function () { return strlen([]); });
eval_arg("strlen int", function () { return strlen(1234); });
eval_arg("str_repeat", function () { return str_repeat("a", "b"); });
eval_arg("str_repeat named", function () { return str_repeat(times: "b", string: "a"); });
eval_arg("array_keys", function () { return array_keys("x"); });
eval_arg("in_array", function () { return in_array(1, "x"); });
eval_arg("call_user_func", function () { return call_user_func("strlen", []); });
eval_arg("variable call", function () { $f = "count"; return $f("x"); });
eval_arg("spread", function () { return strrev(...[[1]]); });
eval_arg("abs", function () { return abs("x"); });
eval_arg("implode", function () { return implode(",", ["a", "b"]); });
eval_arg("object", function () { return strtoupper(new stdClass); });
' : '';
eval($source);
echo "still running\n";
"#;

/// PHP 8.5's output for [`BUILTIN_ARGUMENTS_PHP`].
const BUILTIN_ARGUMENTS_PHP_OUTPUT: &str = r#"stream_isatty = stream_isatty: TypeError: stream_isatty(): Argument #1 ($stream) must be of type resource, float given
intdiv = intdiv: TypeError: intdiv(): Argument #1 ($num1) must be of type int, string given
intdiv numeric = 4
count = count: TypeError: count(): Argument #1 ($value) must be of type Countable|array, int given
strlen = strlen: TypeError: strlen(): Argument #1 ($string) must be of type string, array given
strlen int = 4
str_repeat = str_repeat: TypeError: str_repeat(): Argument #2 ($times) must be of type int, string given
str_repeat named = str_repeat named: TypeError: str_repeat(): Argument #2 ($times) must be of type int, string given
array_keys = array_keys: TypeError: array_keys(): Argument #1 ($array) must be of type array, string given
in_array = in_array: TypeError: in_array(): Argument #2 ($haystack) must be of type array, string given
call_user_func = call_user_func: TypeError: strlen(): Argument #1 ($string) must be of type string, array given
variable call = variable call: TypeError: count(): Argument #1 ($value) must be of type Countable|array, string given
spread = spread: TypeError: strrev(): Argument #1 ($string) must be of type string, array given
abs = abs: TypeError: abs(): Argument #1 ($num) must be of type int|float, string given
implode = "a,b"
object = object: TypeError: strtoupper(): Argument #1 ($string) must be of type string, stdClass given
still running
"#;

/// A fragment that declares strict types.
const STRICT_PHP: &str = r#"<?php
$source = $argc > 0 ? 'declare(strict_types=1);
function eval_strict_take(string $s): int { return $s; }
try { eval_strict_take(5); } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
try { eval_strict_take("5"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
' : '';
eval($source);
echo "still running\n";
"#;

/// PHP 8.5's output for [`STRICT_PHP`].
const STRICT_PHP_OUTPUT: &str = r#"eval_strict_take(): Argument #1 ($s) must be of type string, int given
eval_strict_take(): Return value must be of type int, string returned
still running
"#;

/// Invalid patterns in every `preg_*` function eval implements.
const REGEX_PHP: &str = r#"<?php
$source = $argc > 0 ? '
set_error_handler(function ($level, $message) { echo "[", $level, " ", $message, "] "; return true; });
$upper = function ($m) { return strtoupper($m[0]); };
$kept = "untouched";
var_dump(preg_match("/(/", "abc", $kept));
var_dump($kept, preg_last_error());
var_dump(preg_match("/b/", "abc", $kept));
var_dump($kept[0], preg_last_error());
var_dump(preg_match_all("/[/", "abc"));
var_dump(preg_replace("/a{2,1}/", "x", "abc"));
var_dump(preg_replace_callback("/(/", $upper, "abc"));
var_dump(preg_replace_callback("/b/", $upper, "abc"));
var_dump(preg_split("/(?<n/", "abc"));
var_dump(preg_grep("/(/", ["abc"]));
var_dump(preg_match("abc", "abc"));
var_dump(preg_match("/abc", "abc"));
var_dump(preg_match("(abc", "abc"));
var_dump(preg_match("/abc/k", "abc"));
var_dump(preg_match("", "abc"));
var_dump(preg_match("{a{1}}", "ab"));
var_dump(call_user_func("preg_match", "/(/", "abc"));
try { preg_match([], "abc"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { preg_match("/a/", []); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
restore_error_handler();
' : '';
eval($source);
echo "still running\n";
"#;

/// PHP 8.5's output for [`REGEX_PHP`].
const REGEX_PHP_OUTPUT: &str = r#"[2 preg_match(): Compilation failed: missing closing parenthesis at offset 1] bool(false)
string(9) "untouched"
int(1)
int(1)
string(1) "b"
int(0)
[2 preg_match_all(): Compilation failed: missing terminating ] for character class at offset 1] bool(false)
[2 preg_replace(): Compilation failed: numbers out of order in {} quantifier at offset 5] NULL
[2 preg_replace_callback(): Compilation failed: missing closing parenthesis at offset 1] NULL
string(3) "aBc"
[2 preg_split(): Compilation failed: syntax error in subpattern name (missing terminator?) at offset 4] bool(false)
[2 preg_grep(): Compilation failed: missing closing parenthesis at offset 1] bool(false)
[2 preg_match(): Delimiter must not be alphanumeric, backslash, or NUL byte] bool(false)
[2 preg_match(): No ending delimiter '/' found] bool(false)
[2 preg_match(): No ending matching delimiter ')' found] bool(false)
[2 preg_match(): Unknown modifier 'k'] bool(false)
[2 preg_match(): Empty regular expression] bool(false)
int(1)
[2 preg_match(): Compilation failed: missing closing parenthesis at offset 1] bool(false)
preg_match(): Argument #1 ($pattern) must be of type string, array given
preg_match(): Argument #2 ($subject) must be of type string, array given
still running
"#;

/// Numeric strings at typed boundaries, array union indexes, missing callback classes, and the
/// values `file_put_contents()` takes.
const CONVERSIONS_PHP: &str = r#"<?php
$code = $argc > 0 ? <<<'CODE'
function conv_show($label, $run) {
    try { $value = $run(); echo $label, ': '; var_dump($value); }
    catch (\Throwable $e) { echo $label, ': ', get_class($e), ': ', explode(', called in', $e->getMessage())[0], "\n"; }
}
function conv_int(int $x) { return $x; }
function conv_num(int|float $x) { return $x; }
function conv_num_reversed(float|int $x) { return $x; }
function conv_bool(int|bool $x) { return $x; }
function conv_return(): int { return "1e30"; }
function conv_return_num(): int|float { return " 5.5"; }
foreach (["7", " 7 ", "+7", "1e3", "1e30", "99999999999999999999", "x"] as $text) {
    conv_show("int '$text'", function () use ($text) { return conv_int($text); });
    conv_show("int|float '$text'", function () use ($text) { return conv_num($text); });
    conv_show("float|int '$text'", function () use ($text) { return conv_num_reversed($text); });
}
conv_show("int|float '5.5 '", function () { return conv_num("5.5 "); });
conv_show("int 1e30", function () { return conv_int(1e30); });
conv_show("int 3.0", function () { return conv_int(3.0); });
conv_show("int|bool '1e30'", function () { return conv_bool("1e30"); });
conv_show("return int", function () { return conv_return(); });
conv_show("return int|float", function () { return conv_return_num(); });

$left = [1, 2, 3]; unset($left[2]);
$union = $left + ['x' => 1]; $union[] = 4; echo json_encode($union), "\n";
$left = [5 => 1]; unset($left[5]);
$union = $left + []; $union[] = 2; echo json_encode($union), "\n";
$union = [1, 2] + [7 => 3]; $union[] = 4; echo json_encode($union), "\n";

conv_show("callback string", function () { return call_user_func('ConvNope::x'); });
conv_show("callback array", function () { return call_user_func(['ConvNope', 'x']); });
conv_show("static call", function () { return ConvNope::x(); });
conv_show("callback reflection", function () { return get_class(call_user_func('ReflectionMethod::createFromMethodName', 'Exception::getMessage')); });
$make = call_user_func('Closure::fromCallable', 'strrev'); echo $make("abc"), "\n";
conv_show("number_format", function () { return number_format("x"); });

$file = sys_get_temp_dir() . '/elephc_conv_' . getmypid();
echo file_put_contents($file, ['ab', 1, 'cd']), file_get_contents($file), "\n";
$stream = fopen($file, 'r');
echo file_put_contents($file . 'b', $stream), file_get_contents($file . 'b'), "\n";
fclose($stream); unlink($file); unlink($file . 'b');
CODE : '';
eval($code);
"#;

/// PHP 8.5's output for [`CONVERSIONS_PHP`].
const CONVERSIONS_PHP_OUTPUT: &str = r#"int '7': int(7)
int|float '7': int(7)
float|int '7': int(7)
int ' 7 ': int(7)
int|float ' 7 ': int(7)
float|int ' 7 ': int(7)
int '+7': int(7)
int|float '+7': int(7)
float|int '+7': int(7)
int '1e3': int(1000)
int|float '1e3': float(1000)
float|int '1e3': float(1000)
int '1e30': TypeError: conv_int(): Argument #1 ($x) must be of type int, string given
int|float '1e30': float(1.0E+30)
float|int '1e30': float(1.0E+30)
int '99999999999999999999': TypeError: conv_int(): Argument #1 ($x) must be of type int, string given
int|float '99999999999999999999': float(1.0E+20)
float|int '99999999999999999999': float(1.0E+20)
int 'x': TypeError: conv_int(): Argument #1 ($x) must be of type int, string given
int|float 'x': TypeError: conv_num(): Argument #1 ($x) must be of type int|float, string given
float|int 'x': TypeError: conv_num_reversed(): Argument #1 ($x) must be of type int|float, string given
int|float '5.5 ': float(5.5)
int 1e30: TypeError: conv_int(): Argument #1 ($x) must be of type int, float given
int 3.0: int(3)
int|bool '1e30': bool(true)
return int: TypeError: conv_return(): Return value must be of type int, string returned
return int|float: float(5.5)
{"0":1,"1":2,"x":1,"3":4}
{"6":2}
{"0":1,"1":2,"7":3,"8":4}
callback string: TypeError: call_user_func(): Argument #1 ($callback) must be a valid callback, class "ConvNope" not found
callback array: TypeError: call_user_func(): Argument #1 ($callback) must be a valid callback, class "ConvNope" not found
static call: Error: Class "ConvNope" not found
callback reflection: string(16) "ReflectionMethod"
cba
number_format: TypeError: number_format(): Argument #1 ($num) must be of type int|float, string given
5ab1cd
5ab1cd
"#;

/// A fragment can catch refused types, divisors, operands and builtin arguments, and so can the
/// code around it; the program continues either way.
#[test]
fn test_eval_engine_errors_are_catchable_bundle() {
    assert_bundle(&[
        BundleCase { name: "types", source: TYPES_PHP, expected: TYPES_PHP_OUTPUT },
        BundleCase { name: "arithmetic", source: ARITHMETIC_PHP, expected: ARITHMETIC_PHP_OUTPUT },
        BundleCase {
            name: "builtin arguments",
            source: BUILTIN_ARGUMENTS_PHP,
            expected: BUILTIN_ARGUMENTS_PHP_OUTPUT,
        },
        BundleCase {
            name: "conversions",
            source: CONVERSIONS_PHP,
            expected: CONVERSIONS_PHP_OUTPUT,
        },
        BundleCase { name: "strict types", source: STRICT_PHP, expected: STRICT_PHP_OUTPUT },
    ]);
}

/// An invalid pattern warns with PCRE2's own message and returns the builtin's failure value,
/// and leaves `$matches` alone.
#[test]
fn test_eval_invalid_patterns_warn_and_return_the_failure_value() {
    assert_eq!(compile_and_run_with_regex(REGEX_PHP), REGEX_PHP_OUTPUT);
}
