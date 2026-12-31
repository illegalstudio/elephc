//! Purpose:
//! Codegen tests for how `highlight_string()`, `highlight_file()`, `show_source()` and
//! `php_strip_whitespace()` bind their arguments: `$string` / `$filename` as a `string` and
//! `$return` as a `bool`, by PHP's parameter rules, left to right.
//!
//! Called from:
//! - `tests/codegen_tests_ext.rs`.
//!
//! Key details:
//! - Every expected output was produced by the PHP 8.5.10 CLI (`php -n`) running the same
//!   `test.php`; `run()` drops the directory line the fixture prints first and names the
//!   directory `D`. Diagnostics are merged onto the output in write order.
//! - The same binding serves direct calls, values known only at run time, string callables,
//!   `strict_types=1` files and `eval()` code, which reaches the compiled routine through the
//!   runtime bridge.

use crate::support::*;

/// Compiles `<?php`, a line printing `__DIR__`, then `body`, runs it with its diagnostics merged
/// onto stdout, and answers the output after that line with the directory named `D`.
fn run(body: &str) -> String {
    let source = format!("<?php\necho __DIR__, \"\\n\";\n{body}");
    let output = compile_and_run_capture_merged(&source);
    assert!(output.success, "the fixture failed: {}{}", output.stdout, output.stderr);
    let (dir, rest) = output.stdout.split_once('\n').expect("the fixture prints its directory first");
    rest.replace(dir, "D")
}

/// `$return` binds as a coercive `bool`: a string, a float or a value known only at run time
/// converts by its truthiness, `null` binds as `false` after PHP's deprecation, and an object
/// throws `TypeError`. These calls used to fail to compile (a string, float or `mixed` flag
/// reached the backend unconverted).
#[test]
fn test_highlight_return_flag_binds_as_a_bool_parameter() {
    let out = run(r##"file_put_contents(__DIR__ . "/g.php", "<?php 7;");
var_dump(highlight_string("<?php 1;", "1"));
var_dump(highlight_string("<?php 2;", ""));
var_dump(highlight_string("<?php 3;", 1.5));
var_dump(highlight_string("<?php 4;", $argc > 5 ? "x" : "0"));
var_dump(highlight_string("<?php 5;", null));
var_dump(highlight_file(__DIR__ . "/g.php", "yes"));
var_dump(show_source(__DIR__ . "/g.php", 0.0));
try { highlight_string("<?php 6;", new stdClass); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"##);
    assert_eq!(
        out,
        r##"string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 1</span><span style="color: #007700">;</span></code></pre>"
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 2</span><span style="color: #007700">;</span></code></pre>bool(true)
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 3</span><span style="color: #007700">;</span></code></pre>"
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 4</span><span style="color: #007700">;</span></code></pre>bool(true)

Deprecated: highlight_string(): Passing null to parameter #2 ($return) of type bool is deprecated in D/test.php on line 8
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 5</span><span style="color: #007700">;</span></code></pre>bool(true)
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 7</span><span style="color: #007700">;</span></code></pre>"
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 7</span><span style="color: #007700">;</span></code></pre>bool(true)
highlight_string(): Argument #2 ($return) must be of type bool, stdClass given
"##
    );
}

/// `$string` and `$filename` bind as a coercive `string`: a `Stringable` object converts
/// through `__toString()` (known statically, only at run time, or through a string callable),
/// another object or an array throws `TypeError`, an int converts, and the arguments bind left
/// to right, so a name with a NUL byte is refused before a bad `$return` is.
#[test]
fn test_highlight_subject_binds_as_a_string_parameter() {
    let out = run(r##"class S { function __toString(): string { return "<?php 9;"; } }
file_put_contents(__DIR__ . "/s.php", "<?php /* c */ 5;");
class N { function __toString(): string { return __DIR__ . "/s.php"; } }
function attempt(callable $call): void {
    try { var_dump($call()); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
$mixed = $argc > 5 ? "s" : new stdClass;
$stringable = $argc > 5 ? "s" : new S;
attempt(fn() => highlight_string(new S, true));
attempt(fn() => highlight_string($stringable, true));
attempt(fn() => highlight_string($mixed, true));
attempt(fn() => highlight_string(new stdClass, $mixed));
attempt(fn() => highlight_string(12345, $argc > 5 ? 0 : null));
attempt(fn() => highlight_file(new N, true));
attempt(fn() => show_source(new N, $argc > 5 ? 0 : "1"));
attempt(fn() => php_strip_whitespace(new N));
attempt(fn() => php_strip_whitespace($mixed));
$name = $argc > 5 ? 1 : "a\0b";
attempt(fn() => highlight_file($name, $mixed));
$f = $argc > 5 ? "strlen" : "highlight_string";
attempt(fn() => $f(new S, "1"));
attempt(fn() => $f("<?php 1;", [1]));
$g = $argc > 5 ? "strlen" : "php_strip_whitespace";
attempt(fn() => $g(new N));
attempt(fn() => $g([1]));
"##);
    assert_eq!(
        out,
        r##"string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 9</span><span style="color: #007700">;</span></code></pre>"
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 9</span><span style="color: #007700">;</span></code></pre>"
TypeError: highlight_string(): Argument #1 ($string) must be of type string, stdClass given
TypeError: highlight_string(): Argument #1 ($string) must be of type string, stdClass given

Deprecated: highlight_string(): Passing null to parameter #2 ($return) of type bool is deprecated in D/test.php on line 15
<pre><code style="color: #000000">12345</code></pre>bool(true)
string(210) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: #FF8000">/* c */ </span><span style="color: #0000BB">5</span><span style="color: #007700">;</span></code></pre>"
string(210) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php </span><span style="color: #FF8000">/* c */ </span><span style="color: #0000BB">5</span><span style="color: #007700">;</span></code></pre>"
string(9) "<?php  5;"
TypeError: php_strip_whitespace(): Argument #1 ($filename) must be of type string, stdClass given
ValueError: highlight_file(): Argument #1 ($filename) must not contain any null bytes
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 9</span><span style="color: #007700">;</span></code></pre>"
TypeError: highlight_string(): Argument #2 ($return) must be of type bool, array given
string(9) "<?php  5;"
TypeError: php_strip_whitespace(): Argument #1 ($filename) must be of type string, array given
"##
    );
}

/// Under `strict_types=1` only a `bool` binds to `$return` and only a string to `$string` /
/// `$filename`, for a direct call and for a string callable selected at run time, which reads
/// its caller's mode.
#[test]
fn test_highlight_arguments_are_strict_under_strict_types() {
    let output = compile_and_run_capture_merged(
        r##"<?php
declare(strict_types=1);
function attempt(callable $call): void {
    try { var_dump($call()); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
attempt(fn() => highlight_string("<?php 1;", $argc > 5 ? true : 1));
attempt(fn() => highlight_string("<?php 2;", $argc > 5 ? true : "1"));
attempt(fn() => highlight_string("<?php 3;", $argc > 5 ? true : null));
attempt(fn() => highlight_string($argc > 5 ? "s" : 5));
attempt(fn() => php_strip_whitespace($argc > 5 ? "s" : 5));
$f = $argc > 5 ? "strlen" : "highlight_string";
attempt(fn() => $f("<?php 4;", 1));
attempt(fn() => $f(5));
var_dump(highlight_string("<?php 5;", $argc > 5));
"##,
    );
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        r##"highlight_string(): Argument #2 ($return) must be of type bool, int given
highlight_string(): Argument #2 ($return) must be of type bool, string given
highlight_string(): Argument #2 ($return) must be of type bool, null given
highlight_string(): Argument #1 ($string) must be of type string, int given
php_strip_whitespace(): Argument #1 ($filename) must be of type string, int given
highlight_string(): Argument #2 ($return) must be of type bool, int given
highlight_string(): Argument #1 ($string) must be of type string, int given
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 5</span><span style="color: #007700">;</span></code></pre>bool(true)
"##
    );
}

/// `eval()` code binds the arguments the same way through the runtime bridge: a refused
/// `$return` throws instead of failing the eval, and a `Stringable` object declared inside
/// `eval()` converts through its own `__toString()` instead of binding as `""`.
#[test]
fn test_highlight_arguments_bind_inside_eval() {
    let output = compile_and_run_capture_merged(
        r##"<?php
try { eval('var_dump(highlight_string("<?php 1;", "1"));'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { eval('var_dump(highlight_string("<?php 2;", 0.0));'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { eval('var_dump(highlight_string("<?php 3;", [1]));'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { eval('var_dump(highlight_string("<?php 4;", new stdClass));'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { eval('var_dump(highlight_string(new stdClass, true));'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { eval('var_dump(php_strip_whitespace(new stdClass));'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { eval('var_dump(highlight_file("/nonexistent/x", [1]));'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
eval('class T { function __toString(): string { return "<?php 5;"; } } var_dump(highlight_string(new T, true));');
eval('class U { public $s = "<?php 6;"; function __toString(): string { return $this->s; } } $u = new U; var_dump(highlight_string($u, true), $u->s);');
$o = eval('class V { function __toString(): string { return "<?php 7;"; } } return new V;');
var_dump(highlight_string($o, true));
$f = $argc > 5 ? "strlen" : "highlight_string";
var_dump($f($o, "1"));
"##,
    );
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        r##"string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 1</span><span style="color: #007700">;</span></code></pre>"
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 2</span><span style="color: #007700">;</span></code></pre>bool(true)
TypeError: highlight_string(): Argument #2 ($return) must be of type bool, array given
TypeError: highlight_string(): Argument #2 ($return) must be of type bool, stdClass given
TypeError: highlight_string(): Argument #1 ($string) must be of type string, stdClass given
TypeError: php_strip_whitespace(): Argument #1 ($filename) must be of type string, stdClass given
TypeError: highlight_file(): Argument #2 ($return) must be of type bool, array given
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 5</span><span style="color: #007700">;</span></code></pre>"
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 6</span><span style="color: #007700">;</span></code></pre>"
string(8) "<?php 6;"
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 7</span><span style="color: #007700">;</span></code></pre>"
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 7</span><span style="color: #007700">;</span></code></pre>"
"##
    );
}

/// The text a `Stringable` argument converts to is released on every path: after the call, when
/// `$return` is refused after the conversion, when the converted name holds a NUL byte, and when
/// an error handler throws from inside the open; the object itself keeps its reference, so it is
/// still usable afterwards. The output lengths are PHP 8.5's.
#[test]
fn test_highlight_stringable_arguments_release_every_block() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
class S { public $n = 0; function __toString(): string { return "<?php " . ++$this->n . ";"; } }
class M { function __toString(): string { return __DIR__ . "/missing-" . PHP_INT_SIZE . ".php"; } }
class Z { function __toString(): string { return "a" . chr(0) . "b"; } }
$s = new S;
$m = new M;
$z = new Z;
$flag = $argc > 0;
$bad = $argc > 5 ? true : new stdClass;
$f = $argc > 5 ? "strlen" : "highlight_string";
$out = [];
for ($i = 0; $i < 3; $i++) {
    $out[] = strlen(highlight_string($s, true));
    $out[] = strlen(highlight_string($s, $flag));
    $out[] = strlen($f($s, true));
    try { highlight_string($s, $bad); } catch (TypeError $e) { $out[] = "T"; }
    try { highlight_file($z, true); } catch (ValueError $e) { $out[] = "V"; }
    set_error_handler(function () { throw new RuntimeException("w"); });
    try { highlight_file($m, true); } catch (RuntimeException $e) { $out[] = "W"; }
    try { php_strip_whitespace($m); } catch (RuntimeException $e) { $out[] = "P"; }
    restore_error_handler();
}
echo implode(" ", $out), "\n";
"##,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "130 130 130 T V W P 130 130 130 T V W P 130 131 131 T V W P\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// `eval()` code whose source is known only at run time binds by the fragment's
/// `declare(strict_types=...)` mode: Magician passes it to the compiled routine's wrapper, which
/// used to receive the weak mode from every fragment. A direct call, a name held in a variable,
/// a compiled first-class callable and `call_user_func()` bind strictly in a strict fragment,
/// while a callback `array_map()` invokes binds coercively, as PHP's internal frame does.
#[test]
fn test_highlight_arguments_follow_a_runtime_eval_fragments_strict_types() {
    let output = compile_and_run_capture_merged(
        r##"<?php
set_error_handler(function ($n, $m) { echo "E$n $m\n"; return true; });
$f = highlight_string(...);
foreach ([
    'var_dump(highlight_string("<?php 1;", 1));',
    'var_dump(highlight_string(5));',
    'var_dump(highlight_file(5, true));',
    'var_dump(show_source("/nonexistent", "1"));',
    'var_dump(php_strip_whitespace(5));',
    'var_dump(parse_ini_string("a=1", 1));',
    '$g = "highlight_string"; var_dump($g(5, true));',
    'var_dump($f(5, true));',
    'var_dump(call_user_func("highlight_string", 5, true));',
    'var_dump(array_map("highlight_string", [5], [1]));',
] as $code) {
    foreach (["", "declare(strict_types=1); "] as $mode) {
        try { eval($argc > 0 ? $mode . $code : ''); } catch (TypeError $e) { echo "TypeError: ", $e->getMessage(), "\n"; }
    }
}
"##,
    );
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        r##"string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 1</span><span style="color: #007700">;</span></code></pre>"
TypeError: highlight_string(): Argument #2 ($return) must be of type bool, int given
<pre><code style="color: #000000">5</code></pre>bool(true)
TypeError: highlight_string(): Argument #1 ($string) must be of type string, int given
E2 highlight_file(5): Failed to open stream: No such file or directory
E2 highlight_file(): Failed opening '5' for highlighting
bool(false)
TypeError: highlight_file(): Argument #1 ($filename) must be of type string, int given
E2 show_source(/nonexistent): Failed to open stream: No such file or directory
E2 show_source(): Failed opening '/nonexistent' for highlighting
bool(false)
TypeError: show_source(): Argument #2 ($return) must be of type bool, string given
E2 php_strip_whitespace(5): Failed to open stream: No such file or directory
string(0) ""
TypeError: php_strip_whitespace(): Argument #1 ($filename) must be of type string, int given
array(1) {
  ["a"]=>
  string(1) "1"
}
TypeError: parse_ini_string(): Argument #2 ($process_sections) must be of type bool, int given
string(48) "<pre><code style="color: #000000">5</code></pre>"
TypeError: highlight_string(): Argument #1 ($string) must be of type string, int given
string(48) "<pre><code style="color: #000000">5</code></pre>"
TypeError: highlight_string(): Argument #1 ($string) must be of type string, int given
string(48) "<pre><code style="color: #000000">5</code></pre>"
TypeError: highlight_string(): Argument #1 ($string) must be of type string, int given
array(1) {
  [0]=>
  string(48) "<pre><code style="color: #000000">5</code></pre>"
}
array(1) {
  [0]=>
  string(48) "<pre><code style="color: #000000">5</code></pre>"
}
"##
    );
}

/// A call that throws releases its arguments in parameter order, as php-src frees a call's
/// arguments: an object argument is boxed for the run-time binding, and its box's cleanup record
/// used to head the chain, so a later object was destroyed before an earlier one. A `Stringable`
/// argument is converted before a later one is refused, so PHP destroys it first either way.
/// `zend.exception_ignore_args=1` keeps PHP's exception trace from holding the arguments, which
/// elephc's traces never do. The heap must still balance.
#[test]
fn test_highlight_throwing_calls_release_object_arguments_in_parameter_order() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
ini_set("zend.exception_ignore_args", "1");
class S { function __construct(public string $n) {} function __toString(): string { return "<?php 1;"; } function __destruct() { echo "~", $this->n, " "; } }
class B { function __construct(public string $n) {} function __destruct() { echo "~", $this->n, " "; } }
function attempt(string $label, callable $call): void {
    echo $label, ": ";
    try { $call(); echo "no throw"; } catch (Throwable $e) { echo get_class($e); }
    echo "\n";
}
$m = $argc > 5 ? "x" : new B("m1");
attempt("hs obj obj", fn() => highlight_string(new S("s1"), new B("b1")));
attempt("pis obj obj obj", fn() => parse_ini_string(new S("s2"), new B("b2"), new B("b3")));
attempt("pis obj mixed obj", fn() => parse_ini_string(new S("s3"), $argc > 5 ? 1 : new B("b4"), new B("b5")));
attempt("pis mixed obj", fn() => parse_ini_string($argc > 5 ? "x" : new S("s4"), new B("b6")));
attempt("hf obj obj", fn() => highlight_file(new S("s5"), new B("b7")));
attempt("strip obj", fn() => php_strip_whitespace(new B("b8")));
$f = $argc > 5 ? "strlen" : "highlight_string";
attempt("callable obj obj", fn() => $f(new S("s6"), new B("b9")));
"##,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        r##"hs obj obj: ~s1 ~b1 TypeError
pis obj obj obj: ~s2 ~b2 ~b3 TypeError
pis obj mixed obj: ~s3 ~b4 ~b5 TypeError
pis mixed obj: ~s4 ~b6 TypeError
hf obj obj: ~s5 ~b7 TypeError
strip obj: ~b8 TypeError
callable obj obj: ~s6 ~b9 TypeError
~m1 "##
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A spread the compiler cannot expand may carry `$return` in any position, so the call binds it
/// at run time: an array value spread, a value known only at run time and a string-keyed array
/// that names `$return`. These calls used to be typed as echoing, so they printed the markup and
/// answered `true`, and an object `$return` was never refused. Spreads of literal arrays, which
/// the compiler expands, keep their static mode.
#[test]
fn test_highlight_runtime_spreads_bind_the_return_flag() {
    let out = run(r##"file_put_contents(__DIR__ . "/g.php", "<?php 7;");
function attempt(callable $call): void {
    try { var_dump($call()); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
$a = ["<?php 1;", true];
attempt(fn() => highlight_string(...$a));
$b = $argc > 5 ? [] : ["<?php 2;", new stdClass];
attempt(fn() => highlight_string(...$b));
attempt(fn() => highlight_file(...[__DIR__ . "/g.php", true]));
attempt(fn() => show_source(...[__DIR__ . "/g.php", "1"]));
attempt(fn() => highlight_string(...["return" => true, "string" => "<?php 3;"]));
$c = $argc > 5 ? [] : ["return" => 1, "string" => "<?php 4;"];
attempt(fn() => highlight_string(...$c));
attempt(fn() => highlight_string(return: true, string: "<?php 5;"));
attempt(fn() => highlight_string("<?php 6;", ...[false]));
$d = $argc > 5 ? [] : ["<?php 8;"];
attempt(fn() => highlight_string(...$d));
attempt(fn() => php_strip_whitespace(...[__DIR__ . "/g.php"]));
"##);
    assert_eq!(
        out,
        r##"string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 1</span><span style="color: #007700">;</span></code></pre>"
TypeError: highlight_string(): Argument #2 ($return) must be of type bool, stdClass given
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 7</span><span style="color: #007700">;</span></code></pre>"
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 7</span><span style="color: #007700">;</span></code></pre>"
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 3</span><span style="color: #007700">;</span></code></pre>"
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 4</span><span style="color: #007700">;</span></code></pre>"
string(130) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 5</span><span style="color: #007700">;</span></code></pre>"
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 6</span><span style="color: #007700">;</span></code></pre>bool(true)
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 8</span><span style="color: #007700">;</span></code></pre>bool(true)
string(8) "<?php 7;"
"##
    );
}
