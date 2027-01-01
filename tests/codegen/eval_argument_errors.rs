//! Purpose:
//! End-to-end tests for arguments PHP refuses, converts or cannot bind in interpreted calls.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Every fragment depends on `$argc`, so the interpreter runs it instead of the compiler.
//! - Cases follow php-src: `scalar_basic`, `scalar_null`, `named_params/*`, `arg_unpack/*`, `intdiv`,
//!   `explode`, `str_repeat`, `array_fill_error`, `wordwrap_error`, `setcookie_error`, `ob_gzhandler_legacy`.

use super::eval_fragment_programs::*;
use crate::support::*;

/// User functions, methods and compiled functions convert scalars, or throw a catchable error.
#[test]
fn test_eval_user_function_arguments_follow_their_types() {
    let out = evaluated(r##"function caught(callable $call): void {
    try {
        var_dump($call());
    } catch (Error $e) {
        echo get_class($e), ": ", str_replace(MAIN, "MAIN", $e->getMessage()), "\n";
    }
}
function takes_int(int $i) { return $i; }
function takes_float(float $f) { return $f; }
function takes_string(string $s) { return $s; }
function takes_bool(bool $b) { return $b; }
function takes_nullable(?int $i) { return $i; }
class Text { public function __toString() { return "foobar"; } }
class Plain {}
$values = [1, "1", 1.0, 1.5, "1a", "a", "", true, false, null, [], new Text, new Plain];
foreach (["takes_int", "takes_float", "takes_string", "takes_bool", "takes_nullable"] as $name) {
    echo "Testing ", $name, "\n";
    foreach ($values as $value) {
        caught(function () use ($name, $value) { return $name($value); });
    }
}
function two($a, $b) { return $a; }
function optional($a, $b = 2) { return $a; }
class Methods {
    public function __construct(int $id = 0) {}
    public function method(array $list) {}
    public static function fixed(self $other, $more) {}
}
caught(function () { return two(1); });
caught(function () { return two(); });
caught(function () { return optional(); });
caught(function () { return (new Methods)->method("x"); });
caught(function () { return (new Methods)->method(); });
caught(function () { return Methods::fixed(new Plain, 1); });
caught(function () { return Methods::fixed(new Methods); });
caught(function () { return new Methods("none"); });
caught(function () { return compiled_int("none"); });
caught(function () { return compiled_int(); });
"##);
    assert_eq!(out, r##"Testing takes_int
int(1)
int(1)
int(1)
Implicit conversion from float 1.5 to int loses precision @ MAIN(51) : eval()'d code:8
int(1)
TypeError: takes_int(): Argument #1 ($i) must be of type int, string given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_int(): Argument #1 ($i) must be of type int, string given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_int(): Argument #1 ($i) must be of type int, string given, called in MAIN(51) : eval()'d code on line 19
int(1)
int(0)
TypeError: takes_int(): Argument #1 ($i) must be of type int, null given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_int(): Argument #1 ($i) must be of type int, array given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_int(): Argument #1 ($i) must be of type int, Text given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_int(): Argument #1 ($i) must be of type int, Plain given, called in MAIN(51) : eval()'d code on line 19
Testing takes_float
float(1)
float(1)
float(1)
float(1.5)
TypeError: takes_float(): Argument #1 ($f) must be of type float, string given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_float(): Argument #1 ($f) must be of type float, string given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_float(): Argument #1 ($f) must be of type float, string given, called in MAIN(51) : eval()'d code on line 19
float(1)
float(0)
TypeError: takes_float(): Argument #1 ($f) must be of type float, null given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_float(): Argument #1 ($f) must be of type float, array given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_float(): Argument #1 ($f) must be of type float, Text given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_float(): Argument #1 ($f) must be of type float, Plain given, called in MAIN(51) : eval()'d code on line 19
Testing takes_string
string(1) "1"
string(1) "1"
string(1) "1"
string(3) "1.5"
string(2) "1a"
string(1) "a"
string(0) ""
string(1) "1"
string(0) ""
TypeError: takes_string(): Argument #1 ($s) must be of type string, null given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_string(): Argument #1 ($s) must be of type string, array given, called in MAIN(51) : eval()'d code on line 19
string(6) "foobar"
TypeError: takes_string(): Argument #1 ($s) must be of type string, Plain given, called in MAIN(51) : eval()'d code on line 19
Testing takes_bool
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(false)
bool(true)
bool(false)
TypeError: takes_bool(): Argument #1 ($b) must be of type bool, null given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_bool(): Argument #1 ($b) must be of type bool, array given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_bool(): Argument #1 ($b) must be of type bool, Text given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_bool(): Argument #1 ($b) must be of type bool, Plain given, called in MAIN(51) : eval()'d code on line 19
Testing takes_nullable
int(1)
int(1)
int(1)
Implicit conversion from float 1.5 to int loses precision @ MAIN(51) : eval()'d code:12
int(1)
TypeError: takes_nullable(): Argument #1 ($i) must be of type ?int, string given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_nullable(): Argument #1 ($i) must be of type ?int, string given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_nullable(): Argument #1 ($i) must be of type ?int, string given, called in MAIN(51) : eval()'d code on line 19
int(1)
int(0)
NULL
TypeError: takes_nullable(): Argument #1 ($i) must be of type ?int, array given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_nullable(): Argument #1 ($i) must be of type ?int, Text given, called in MAIN(51) : eval()'d code on line 19
TypeError: takes_nullable(): Argument #1 ($i) must be of type ?int, Plain given, called in MAIN(51) : eval()'d code on line 19
ArgumentCountError: Too few arguments to function two(), 1 passed in MAIN(51) : eval()'d code on line 29 and exactly 2 expected
ArgumentCountError: Too few arguments to function two(), 0 passed in MAIN(51) : eval()'d code on line 30 and exactly 2 expected
ArgumentCountError: Too few arguments to function optional(), 0 passed in MAIN(51) : eval()'d code on line 31 and at least 1 expected
TypeError: Methods::method(): Argument #1 ($list) must be of type array, string given, called in MAIN(51) : eval()'d code on line 32
ArgumentCountError: Too few arguments to function Methods::method(), 0 passed in MAIN(51) : eval()'d code on line 33 and exactly 1 expected
TypeError: Methods::fixed(): Argument #1 ($other) must be of type Methods, Plain given, called in MAIN(51) : eval()'d code on line 34
ArgumentCountError: Too few arguments to function Methods::fixed(), 1 passed in MAIN(51) : eval()'d code on line 35 and exactly 2 expected
TypeError: Methods::__construct(): Argument #1 ($id) must be of type int, string given, called in MAIN(51) : eval()'d code on line 36
TypeError: compiled_int(): Argument #1 ($value) must be of type int, string given, called in MAIN(51) : eval()'d code on line 37
ArgumentCountError: Too few arguments to function compiled_int(), 0 passed in MAIN(51) : eval()'d code on line 38 and exactly 1 expected
"##);
}

/// Named arguments and unpacked arrays or iterators fill the parameters PHP gives them to.
#[test]
fn test_eval_named_and_unpacked_arguments_bind_like_php() {
    let out = evaluated(r##"function test($a) { return $a; }
function four($a, $b, $c, $d) {}
function rest(...$a) { return count($a); }
function caught(callable $call): void {
    try {
        var_dump($call());
    } catch (Error $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
class Keys implements Iterator {
    private $done = false;
    public function current(): mixed { return 123; }
    public function key(): mixed { return 1.23; }
    public function next(): void { $this->done = true; }
    public function rewind(): void {}
    public function valid(): bool { return !$this->done; }
}
class Twice implements Iterator {
    private $left = 2;
    public function current(): mixed { return $this->left; }
    public function key(): mixed { return "a"; }
    public function next(): void { $this->left--; }
    public function rewind(): void {}
    public function valid(): bool { return $this->left > 0; }
}
class Pair implements IteratorAggregate {
    public function getIterator(): Iterator { return new ArrayIterator([5, "a" => 6]); }
}
caught(function () { return test(1, a: 2); });
caught(function () { return test(b: 42); });
caught(function () { return test(b: new stdClass); });
caught(function () { return test(b: 2, a: 1); });
caught(function () { return test(...new ArrayIterator(["unknown" => 42])); });
caught(function () { return test(...new ArrayIterator(["a" => 42])); });
caught(function () { return rest(a: 42); });
caught(function () { return rest(1, ...new ArrayIterator([2, 3])); });
caught(function () { return rest(...new Pair); });
caught(function () { return rest(...new Keys); });
caught(function () { return rest(...new Twice); });
class Zero implements IteratorAggregate {
    public function getIterator(): Iterator { return new class implements Iterator {
        private $done = false;
        public function current(): mixed { return "v"; }
        public function key(): mixed { return "0"; }
        public function next(): void { $this->done = true; }
        public function rewind(): void {}
        public function valid(): bool { return !$this->done; }
    }; }
}
caught(function () { return strlen(...new Zero); });
function endless() { return new class implements Iterator {
    private $step = 0;
    public function current(): mixed { return $this->step; }
    public function key(): mixed { return $this->step === 0 ? "a" : 0; }
    public function next(): void { $this->step++; }
    public function rewind(): void {}
    public function valid(): bool { return true; }
}; }
caught(function () { return rest(...endless()); });
caught(function () { return rest(...new stdClass); });
caught(function () { return rest(...null); });
caught(function () { return strlen(...5); });
caught(function () { return four(a: "a", d: "d"); });
caught(function () { return max(...new ArrayIterator([4, 9, 2])); });
caught(function () { return str_repeat(...new ArrayIterator(["times" => 2, "string" => "ab"])); });
caught(function () { return strlen(string: "foo"); });
caught(function () { return strlen(text: "foo"); });
caught(function () { return str_repeat(times: "x", string: []); });
caught(function () { return strlen("foo", string: "bar"); });
caught(function () { return str_repeat(times: 2); });
caught(function () { return array_slice(length: 2, offset: 2, array: [1, 2, 3, 4, 5]); });
caught(function () { return array_slice(["a" => 0, "b" => 1], preserve_keys: true, offset: 1); });
caught(function () { return str_pad("foo", 6, pad_type: STR_PAD_LEFT); });
"##);
    assert_eq!(out, r##"Error: Named parameter $a overwrites previous argument
Error: Unknown named parameter $b
Error: Unknown named parameter $b
Error: Unknown named parameter $b
Error: Unknown named parameter $unknown
int(42)
int(1)
int(3)
int(2)
Error: Keys must be of type int|string during argument unpacking
Error: Named parameter $a overwrites previous argument
Error: Unknown named parameter $0
Error: Cannot use positional argument after named argument during unpacking
TypeError: Only arrays and Traversables can be unpacked
TypeError: Only arrays and Traversables can be unpacked
TypeError: Only arrays and Traversables can be unpacked
ArgumentCountError: four(): Argument #2 ($b) not passed
int(9)
string(4) "abab"
int(3)
Error: Unknown named parameter $text
TypeError: str_repeat(): Argument #1 ($string) must be of type string, array given
Error: Named parameter $string overwrites previous argument
ArgumentCountError: str_repeat(): Argument #1 ($string) not passed
array(2) {
  [0]=>
  int(3)
  [1]=>
  int(4)
}
array(1) {
  ["b"]=>
  int(1)
}
string(6) "   foo"
"##);
}

/// An error handler that throws on PHP 8.5's NAN warning is caught by the fragment itself.
#[test]
fn test_eval_nan_conversion_exceptions_are_catchable() {
    let out = evaluated(r##"set_error_handler(function (int $level, string $message): bool {
    throw new Exception($message);
});
function text(string $value) { return $value; }
function flag(bool $value) { return $value; }
function result(): bool { return NAN; }
function attempt(callable $call): void {
    try {
        $call();
        echo "not reported\n";
    } catch (Exception $e) {
        echo $e->getMessage(), "\n";
    }
}
attempt(function () { return text(NAN); });
attempt(function () { return flag(NAN); });
attempt(function () { return result(); });
attempt(function () { return strlen(NAN); });
attempt(function () { return (string) NAN; });
attempt(function () { return (bool) NAN; });
attempt(function () { return "a" . NAN; });
attempt(function () { return NAN . "a"; });
attempt(function () { return !NAN; });
attempt(function () { return NAN ? 1 : 2; });
attempt(function () { return NAN ?: 2; });
attempt(function () { return NAN && true; });
attempt(function () { return false || NAN; });
attempt(function () { return true xor NAN; });
attempt(function () { if (NAN) { echo "taken"; } });
attempt(function () { while (NAN) { break; } });
set_error_handler(function (int $level, string $message): bool { return true; });
var_dump(text(NAN), flag(NAN), "a" . NAN, !NAN, NAN ? 1 : 2, true xor NAN);
"##);
    let (text, flag) = (
        "unexpected NAN value was coerced to string\n",
        "unexpected NAN value was coerced to bool\n",
    );
    let warned = [text, flag, flag, text, text, flag, text, text].concat() + &flag.repeat(8);
    assert_eq!(
        out,
        warned + "string(3) \"NAN\"\nbool(true)\nstring(4) \"aNAN\"\nbool(false)\nint(1)\nbool(false)\n"
    );
}

/// Builtins name the refused argument, its type or the value they do not accept.
#[test]
fn test_eval_builtins_refuse_arguments_like_php() {
    let out = evaluated(r##"function caught(callable $call): void {
    try {
        var_dump($call());
    } catch (Error $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
caught(function () { return strlen([]); });
caught(function () { return strlen(null); });
caught(function () { return strlen(); });
caught(function () { return strlen("a", "b"); });
caught(function () { return str_repeat("a"); });
caught(function () { return str_repeat("a", "b"); });
caught(function () { return str_repeat("a", "2"); });
caught(function () { return str_repeat("a", -1); });
caught(function () { return count(5); });
caught(function () { return in_array(1, "a"); });
caught(function () { return array_sum("a"); });
caught(function () { return intdiv(-3, 2); });
caught(function () { return intdiv(PHP_INT_MIN, -1); });
caught(function () { return intdiv(1, 0); });
caught(function () { return intdiv(1.5, 1); });
caught(function () { return explode("", ""); });
caught(function () { return explode(null, "a"); });
caught(function () { return explode("a", ""); });
caught(function () { return explode(":", "a lazy dog:jumps:over", -2); });
caught(function () { return array_fill(0, -1, 1); });
caught(function () { return wordwrap("testing wordwrap function", 0, "<br />", false); });
caught(function () { return wordwrap("testing wordwrap function", 0, "<br />", true); });
caught(function () { return str_pad("xyz", 1, ""); });
caught(function () { return str_pad("a", 5, ""); });
caught(function () { return array_chunk([1], 0); });
caught(function () { return array_combine([1, 2], [1]); });
caught(function () { return implode(", ", "a"); });
caught(function () { return call_user_func("nothing"); });
caught(function () { return call_user_func_array("strlen", "a"); });
caught(function () { return array_map("nothing", [1]); });
caught(function () { return usort($missing, "strcmp"); });
caught(function () { return fwrite("a", "b"); });
caught(function () { return file_get_contents(""); });
caught(function () { return strtr("abc", ["a" => "x"], null); });
caught(function () { return strtr("abc", "ab", null); });
function counted() {
    echo call_user_func(
        "func_num_args"
    ), count(call_user_func_array(
        "func_get_args",
        []
    )), "\n";
}
counted(1, 2);
"##);
    assert_eq!(out, r##"TypeError: strlen(): Argument #1 ($string) must be of type string, array given
strlen(): Passing null to parameter #1 ($string) of type string is deprecated @ MAIN(64) : eval()'d code:9
int(0)
ArgumentCountError: strlen() expects exactly 1 argument, 0 given
ArgumentCountError: strlen() expects exactly 1 argument, 2 given
ArgumentCountError: str_repeat() expects exactly 2 arguments, 1 given
TypeError: str_repeat(): Argument #2 ($times) must be of type int, string given
string(2) "aa"
ValueError: str_repeat(): Argument #2 ($times) must be greater than or equal to 0
TypeError: count(): Argument #1 ($value) must be of type Countable|array, int given
TypeError: in_array(): Argument #2 ($haystack) must be of type array, string given
TypeError: array_sum(): Argument #1 ($array) must be of type array, string given
int(-1)
ArithmeticError: Division of PHP_INT_MIN by -1 is not an integer
DivisionByZeroError: Division by zero
Implicit conversion from float 1.5 to int loses precision @ MAIN(64) : eval()'d code:22
int(1)
ValueError: explode(): Argument #1 ($separator) must not be empty
explode(): Passing null to parameter #1 ($separator) of type string is deprecated @ MAIN(64) : eval()'d code:24
ValueError: explode(): Argument #1 ($separator) must not be empty
array(1) {
  [0]=>
  string(0) ""
}
array(1) {
  [0]=>
  string(10) "a lazy dog"
}
ValueError: array_fill(): Argument #2 ($count) must be greater than or equal to 0
string(35) "testing<br />wordwrap<br />function"
ValueError: wordwrap(): Argument #4 ($cut_long_words) cannot be true when argument #2 ($width) is 0
string(3) "xyz"
ValueError: str_pad(): Argument #3 ($pad_string) must be a non-empty string
ValueError: array_chunk(): Argument #2 ($length) must be greater than 0
ValueError: array_combine(): Argument #1 ($keys) and argument #2 ($values) must have the same number of elements
TypeError: implode(): Argument #2 ($array) must be of type ?array, string given
TypeError: call_user_func(): Argument #1 ($callback) must be a valid callback, function "nothing" not found or invalid function name
TypeError: call_user_func_array(): Argument #2 ($args) must be of type array, string given
TypeError: array_map(): Argument #1 ($callback) must be a valid callback or null, function "nothing" not found or invalid function name
TypeError: usort(): Argument #1 ($array) must be of type array, null given
TypeError: fwrite(): Argument #1 ($stream) must be of type resource, string given
ValueError: Path must not be empty
string(3) "xbc"
TypeError: strtr(): Argument #2 ($from) must be of type array, string given
22
"##);
}

/// Functions Elephc provides as PHP source are worded like the internal functions they stand for.
#[test]
fn test_eval_provided_functions_count_arguments_like_builtins() {
    let out = evaluated(r##"function caught(callable $call): void {
    try {
        var_dump($call());
    } catch (Error $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
caught(function () { return setcookie(); });
caught(function () { return setrawcookie(); });
caught(function () { return setcookie("", "a"); });
caught(function () { return setcookie("invalid="); });
caught(function () { return setcookie("name", "value", 100, "invalid;"); });
caught(function () { return setcookie("name", "value", 100, "path", "invalid;"); });
caught(function () { return setcookie("name", "value", 315328464000); });
caught(function () { return setcookie([]); });
caught(function () { return setrawcookie("a", "b", "soon"); });
caught(function () { return setcookie("a", "b", 0, []); });
caught(function () { return ob_gzhandler(); });
caught(function () { return ob_gzhandler("a"); });
caught(function () { return ob_gzhandler([], 1); });
"##);
    assert_eq!(out, r##"ArgumentCountError: setcookie() expects at least 1 argument, 0 given
ArgumentCountError: setrawcookie() expects at least 1 argument, 0 given
ValueError: setcookie(): Argument #1 ($name) must not be empty
ValueError: setcookie(): Argument #1 ($name) cannot contain "=", ",", ";", " ", "\t", "\r", "\n", "\013", or "\014"
ValueError: setcookie(): "path" option cannot contain ",", ";", " ", "\t", "\r", "\n", "\013", or "\014"
ValueError: setcookie(): "domain" option cannot contain ",", ";", " ", "\t", "\r", "\n", "\013", or "\014"
ValueError: setcookie(): "expires" option cannot have a year greater than 9999
TypeError: setcookie(): Argument #1 ($name) must be of type string, array given
TypeError: setrawcookie(): Argument #3 ($expires_or_options) must be of type array|int, string given
TypeError: setcookie(): Argument #4 ($path) must be of type string, array given
ArgumentCountError: ob_gzhandler() expects exactly 2 arguments, 0 given
ArgumentCountError: ob_gzhandler() expects exactly 2 arguments, 1 given
TypeError: ob_gzhandler(): Argument #1 ($data) must be of type string, array given
"##);
}

/// A `strict_types` fragment gets no `null` coercion from the cookie functions.
#[test]
fn test_eval_strict_cookie_functions_refuse_null() {
    let out = evaluated(r##"declare(strict_types=1);
function caught(callable $call): void {
    try {
        $call();
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
caught(function () { setcookie("a", null); });
caught(function () { setrawcookie(null); });
caught(function () { setcookie("a", "b", null); });
caught(function () { setcookie(); });
caught(function () { setrawcookie("a", "b", 0, "", "", false, false, true); });
"##);
    assert_eq!(out, r##"setcookie(): Argument #2 ($value) must be of type string, null given
setrawcookie(): Argument #1 ($name) must be of type string, null given
setcookie(): Argument #3 ($expires_or_options) must be of type array|int, null given
setcookie() expects at least 1 argument, 0 given
setrawcookie() expects at most 7 arguments, 8 given
"##);
}

/// Refused, converted and unpacked arguments leave no owner behind.
#[test]
fn test_eval_argument_errors_release_their_operands() {
    let output = compile_and_run_with_heap_debug(r#"<?php
eval($argc > 0 ? '
function typed(int $a, string ...$rest) { return $a . implode(",", $rest); }
class Text { public function __toString() { return "text" . "!"; } }
class Twice implements Iterator {
    private $left = 2;
    public function current(): mixed { return "v" . $this->left; }
    public function key(): mixed { return "a"; }
    public function next(): void { $this->left--; }
    public function rewind(): void {}
    public function valid(): bool { return $this->left > 0; }
}
for ($i = 0; $i < 5; $i++) {
    foreach ([["x" . $i], [], [1, [$i]], [1, new Text]] as $arguments) {
        try { echo typed(...$arguments), ";"; } catch (Error $e) { echo get_class($e)[0], ";"; }
    }
    echo typed(...new ArrayIterator([$i, "a" . $i])), ";";
    try { strlen([$i]); } catch (TypeError $e) { echo "t;"; }
    try { typed(...new Text); } catch (TypeError $e) { echo "u\\n"; }
    $items = ["b" => $i, "a" => $i];
    try { array_splice($items, "0", "x"); } catch (TypeError $e) {}
    try { ksort($items, ...["x" . $i]); } catch (TypeError $e) {}
    try { array_walk($items, "missing_" . $i); } catch (TypeError $e) {}
    try { typed(...new Twice); } catch (Error $e) {}
}
unset($e, $arguments, $items);
' : '');
"#);
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    let line = |i: u32| format!("T;A;T;1text!;{i}a{i};t;u\n");
    assert_eq!(output.stdout, (0..5).map(line).collect::<String>());
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Array mutators and internal pointer functions in `eval()` leave nothing on the heap.
#[test]
fn test_eval_array_mutators_release_their_operands() {
    let output = compile_and_run_with_heap_debug(r#"<?php
eval($argc > 0 ? '
for ($i = 0; $i < 5; $i++) {
    $items = ["b" => "v" . $i, "a" => [$i], 3 => "w" . $i];
    end($items); current($items); reset($items); next($items); prev($items); key($items);
    array_push($items, "x" . $i, [$i]);
    array_unshift($items, "u" . $i);
    echo array_pop($items)[0], array_shift($items), ";";
    array_splice($items, "1", "1");
    $removed = array_splice($items, 0, 1, ["y" . $i, "z"]);
    array_splice($items, 0, 1, "s" . $i);
    array_walk($items, function (&$value, $key) { $value = [$key, $value]; return "r" . $key; });
    echo count($items), ";";
}
unset($items, $removed);
' : '');
"#);
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    let line = |i: u32| format!("{i}u{i};4;");
    assert_eq!(output.stdout, (0..5).map(line).collect::<String>());
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A read whose warning makes the error handler throw releases the `null` it had read.
#[test]
fn test_eval_reads_release_their_result_when_the_handler_throws() {
    let output = compile_and_run_with_heap_debug(r#"<?php
eval($argc > 0 ? '
set_error_handler(function ($level, $message) { throw new ErrorException($message); });
$items = [1];
for ($i = 0; $i < 5; $i++) {
    try { echo $items["missing" . $i]; } catch (ErrorException $e) { echo "k"; }
    try { $none = null; echo $none[$i]; } catch (ErrorException $e) { echo "n"; }
}
restore_error_handler();
unset($items, $none, $e);
' : '');
"#);
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "kn".repeat(5));
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A throwing error handler leaves no half-built `array_flip()` or `array_splice()` result behind.
#[test]
fn test_eval_array_warnings_release_their_results_when_the_handler_throws() {
    let output = compile_and_run_with_heap_debug(r#"<?php
eval($argc > 0 ? '
set_error_handler(function ($level, $message) { throw new ErrorException($message); });
for ($i = 0; $i < 5; $i++) {
    try { array_flip(["ok" . $i, [$i]]); } catch (ErrorException $e) { echo "f"; }
    try { call_user_func("array_splice", ["v" . $i], 0); } catch (ErrorException $e) { echo "s"; }
}
restore_error_handler();
var_dump(array_flip(["a", [], "b"]) === ["a" => 0, "b" => 2]);
unset($e);
' : '');
"#);
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    assert!(output.stdout.starts_with(&"fs".repeat(5)), "{}", output.stdout);
    assert!(output.stdout.ends_with("bool(true)\n"), "{}", output.stdout);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A function that ends without its required return is reported at its closing line, as PHP does.
#[test]
fn test_eval_missing_return_names_the_closing_line() {
    let out = evaluated(r##"function f(): int {
    $a = 1;
}
class C {
    public function m(): int {
        $b = 2;
    }
    public static function s(): string {
        if (false) { return ""; }
    }
}
$g = function (): int {
    $c = 3;
};
foreach (["f", [new C, "m"], ["C", "s"], $g] as $call) {
    try { $call(); } catch (TypeError $e) { echo $e->getLine(), " "; }
}
"##);
    assert_eq!(out, "3 7 10 14 ");
}

/// PHP 8.0 converts `null` and fractional floats silently; 8.1 started deprecating both.
#[test]
fn test_eval_conversion_deprecations_follow_the_php_version() {
    let source = r##"<?php
eval($argc > 0 ? '
set_error_handler(function ($level, $message) { echo "[", $message, "]"; return true; });
echo strlen(null), "|", str_repeat("a", 2.5), "|", ctype_digit(5), "|";
' : '');
"##;
    assert_eq!(
        compile_and_run_with_php_version(source, elephc::php_version::PhpVersion::Php80),
        "0|aa||"
    );
    let out = compile_and_run_with_php_version(source, elephc::php_version::PhpVersion::Php81);
    assert_eq!(out.matches("deprecated").count(), 1, "{out}");
    assert_eq!(out.matches("loses precision").count(), 1, "{out}");
    assert_eq!(out.matches("interpreted as string").count(), 1, "{out}");
}

/// `log()` refuses a base of zero or less and returns `NAN` for a `NAN` base.
#[test]
fn test_eval_log_accepts_a_nan_base() {
    let out = evaluated(r##"var_dump(log(2, NAN), log(2, INF));
try { log(2, 0); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
"##);
    assert_eq!(out, "float(NAN)\nfloat(0)\nlog(): Argument #2 ($base) must be greater than 0\n");
}

/// A compiled function refusing an argument places the error at its declaration, as PHP does.
#[test]
fn test_eval_compiled_refusal_names_the_declaration() {
    let out = evaluated(r##"try { compiled_int("x"); } catch (TypeError $e) { echo str_replace(MAIN, "MAIN", $e->getMessage()), " @ ", str_replace(MAIN, "MAIN", $e->getFile()), ":", $e->getLine(), "\n"; }
try { compiled_int("y"); } catch (TypeError $e) { echo str_replace(MAIN, "MAIN", $e->getTraceAsString()), "\n"; }
"##);
    assert_eq!(out, r##"compiled_int(): Argument #1 ($value) must be of type int, string given, called in MAIN(15) : eval()'d code on line 1 @ MAIN:8
#0 MAIN(15) : eval()'d code(2): compiled_int()
#1 MAIN(15): eval()
#2 {main}
"##);
}
