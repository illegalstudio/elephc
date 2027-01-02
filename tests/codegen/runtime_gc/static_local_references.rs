//! Purpose:
//! Heap-debug regressions for function `static` locals that are used as PHP references.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - Every expected output is PHP's. A write through any other name of the static (an alias, a
//!   by-reference argument, capture or container entry) must be what the next call reads, and
//!   `unset` or rebinding must detach the name only.
//! - Each fixture runs with and without the EIR optimizer and must leave the heap clean: the
//!   static's symbol owns one share of the cell, and every binding of the name another.
//! - A static passed to a typed scalar parameter has a raw cell. PHP lets such a variable change
//!   type; a program that would do so must be refused, never converted.

use crate::support::{
    compile_and_run_with_heap_debug, compile_cli_file_with_flags_expect_failure, without_ir_opt,
};

/// Runs `body` as a program with the EIR optimizer on and off, and checks its output and heap.
fn assert_output(body: &str, expected: &str) {
    let source = format!("<?php\n{body}");
    let optimized = compile_and_run_with_heap_debug(&source);
    let unoptimized = without_ir_opt(|| compile_and_run_with_heap_debug(&source));
    for out in [optimized, unoptimized] {
        assert!(out.success, "program failed: {}{}", out.stdout, out.stderr);
        assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "referenced static leaked: {}",
            out.stderr
        );
    }
}

/// A write through `$r = &$n` is what the next call reads, whatever type it stores.
#[test]
fn test_reference_alias_writes_reach_the_static() {
    assert_output(
        r#"function up() { static $n = 0; $r = &$n; $r++; return $n; }
echo up(), up(), up(), "\n";
function text() { static $n = null; var_dump($n); $r = &$n; $r = "ref"; }
text(); text(); text();
function late(?string $v) { static $n; if ($v !== null) { $r = &$n; $r = $v; } return $n; }
var_dump(late(null), late("a"), late(null), late("bb"), late(null));
function before($v) { static $n = false; $old = $n; $r = &$n; $r = $v; return $old; }
var_dump(before(true), before(1), before("k"), before(null));
function overflow() { static $n = PHP_INT_MAX; $r = &$n; $r++; return $n; }
var_dump(overflow());
"#,
        r#"123
NULL
string(3) "ref"
string(3) "ref"
NULL
string(1) "a"
string(1) "a"
string(2) "bb"
string(2) "bb"
bool(false)
bool(true)
int(1)
string(1) "k"
float(9.223372036854776E+18)
"#,
    );
}

/// By-reference parameters of functions and methods, declared or not, write the static.
#[test]
fn test_by_reference_arguments_write_the_static() {
    assert_output(
        r#"function set(&$x) { $x = $x . "z"; }
function f() { static $n = null; var_dump($n); set($n); }
f(); f(); f();
class C {
    public function up(&$v) { $v .= "x"; }
    public static function sup(&$v) { $v .= "y"; }
    public function run() { static $s = "s"; $this->up($s); self::sup($s); echo $s, "\n"; }
}
$c = new C;
$c->run(); $c->run(); (new C)->run();
function add(array &$a, int $v): void { $a[] = $v; }
function g(int $i) { static $a = [7]; add($a, $i); return $a; }
echo implode(",", g(1)), "|", implode(",", g(2)), "\n";
"#,
        r#"NULL
string(1) "z"
string(2) "zz"
sxy
sxyxy
sxyxyxy
7,1|7,1,2
"#,
    );
}

/// `int &`, `float &`, `string &` and `bool &` parameters address the static's own storage, next
/// to ordinary reads and same-type stores of the name.
#[test]
fn test_typed_scalar_reference_arguments_write_the_static() {
    assert_output(
        r#"function inc(int &$r) { $r += 2; }
function app(string &$r) { $r .= "x"; }
function half(float &$r) { $r /= 2; }
function flip(bool &$r) { $r = !$r; }
function i() { static $n = 0; inc($n); echo $n, ","; $n++; inc($n); --$n; $n = $n * 2; $n += 1; return $n; }
echo i(), " ", i(), " ", i(), "\n";
function s() { static $s = "s"; app($s); $s .= "y"; app($s); $t = $s; $s = "<" . $s; return $t; }
echo s(), " ", s(), " ", s(), "\n";
function f() { static $d = 10.0; half($d); echo $d, " "; $d++; $d = $d + 1.5; var_dump($d); }
f(); f();
function b() { static $b = false; flip($b); $c = $b; $b = !$b; flip($b); $b = !$b; return $c; }
var_dump(b(), b(), b());
function neg() { static $n = -5, $s = ""; inc($n); app($s); return $n . $s; }
echo neg(), neg(), neg(), "\n";
function loop() { static $n = 0; for ($i = 0; $i < 3; $i++) { inc($n); $n++; } while ($n % 5 != 0) { $n++; inc($n); } return $n; }
echo loop(), " ", loop(), " ", loop(), "\n";
static $top = 1;
inc($top);
echo $top, "\n";
"#,
        r#"2,9 11,27 29,63
sxyx <sxyxxyx <<sxyxxyxxyx
5 float(7.5)
3.75 float(6.25)
bool(true)
bool(true)
bool(true)
-3x-1xx1xxx
15 30 45
3
"#,
    );
}

/// Methods, static methods and constructors bind the static like functions do. A builtin method
/// of the same name (`DateTime::add`) that takes the argument by value does not matter.
#[test]
fn test_typed_scalar_method_and_constructor_arguments_write_the_static() {
    assert_output(
        r#"class C {
    private int $k = 3;
    public function add(int &$v, int $by) { $v += $by; }
    public static function mark(string &$v) { $v .= "y"; }
    public function run() { static $n = 1, $s = "s"; $this->add($n, $this->k); self::mark($s); return $n . $s; }
    public static function twice() { static $s = "q"; self::mark($s); static::mark($s); return $s; }
}
class K { public function __construct(int &$z) { $z = $z * 3; } }
echo (new C)->run(), " ", (new C)->run(), " ", C::twice(), " ", C::twice(), "\n";
function made() { static $n = 1; new K($n); $k = new K($n); return $n; }
echo made(), " ", made(), "\n";
$closure = function () { static $n = 0; $c = new C; $c->add($n, 5); return $n; };
echo $closure(), " ", $closure(), "\n";
function to(int $by, int &$to) { $to += $by; }
function named() { static $n = 0; to(to: $n, by: 4); return $n; }
echo named(), " ", named(), "\n";
function two(int &$a, int &$b) { $a++; $b += 10; }
function same() { static $n = 0; two($n, $n); return $n; }
echo same(), " ", same(), "\n";
function gen() { static $n = 0; to(2, $n); yield $n; to(3, $n); yield $n; }
foreach (gen() as $v) { echo $v, " "; }
foreach (gen() as $v) { echo $v, " "; }
"#,
        r#"4sy 7syy qyy qyyyy
9 81
5 10
4 8
11 22
2 5 7 10 "#,
    );
}

/// A method name that one class declares with `int &` and another takes by value does not hold the
/// static to `int`: the call may reach either one, and these programs only reach the second. The
/// same goes for a class that handles the call with `__call`.
#[test]
fn test_by_value_method_does_not_constrain_the_static() {
    assert_output(
        r#"class ByRef { public function put(int &$v) { $v++; } }
class ByValue { public function put($v) { echo $v, ","; } }
function text($o) { static $n = 0; $o->put($n); $n = "x"; }
text(new ByValue); text(new ByValue);
function steps($o) { static $n = PHP_INT_MAX; $o->put($n); $n++; }
steps(new ByValue); steps(new ByValue);
$used = new ByRef; $z = 1; $used->put($z); echo $z;
"#,
        "0,x,9223372036854775807,9.2233720368548E+18,2",
    );
    assert_output(
        r#"class Magic { public function __call($name, $args) { echo $args[0], ","; } }
class Named { public function set(int &$v) { $v++; } }
function magic() { static $n = 0; $o = new Magic; $o->set($n); $n = "y"; }
magic(); magic();
$used = new Named; $z = 1; $used->set($z); echo $z;
"#,
        "0,y,2",
    );
}

/// The parameter is the static, not a copy of it: a call the callee makes back sees its writes, a
/// throw keeps them, and a closure that captured the parameter still writes the static later.
#[test]
fn test_typed_scalar_reference_shares_the_static_during_and_after_the_call() {
    assert_output(
        r#"function bump(int &$r, int $d) { $r++; if ($d > 0) { f($d - 1); } $r += 10; }
function f($d) { static $n = 0; bump($n, $d); echo $n, ","; }
f(2); f(1); echo "\n";
function fail(string &$s) { $s .= "!"; throw new Exception("e" . $s); }
function caught() { static $s = "a"; try { fail($s); } catch (Exception $e) { echo $e->getMessage(), " "; } echo $s, "\n"; }
caught(); caught();
function escapes() { static $s = "z"; echo $s, ","; fail($s); }
try { escapes(); } catch (Exception $e) {}
try { escapes(); } catch (Exception $e) {}
try { escapes(); } catch (Exception $e) {}
echo "\n";
function keep(int &$r) { return function () use (&$r) { $r += 100; return $r; }; }
function h() { static $n = 1; $c = keep($n); echo $n, ","; $c(); echo $n, " "; return $c; }
$c = h(); $c(); h();
"#,
        r#"13,23,33,45,55,
ea! a!
ea!! a!!
z,z!,z!!,
1,101 201,301 "#,
    );
}

/// Integer arithmetic that overflows cannot be stored in the raw `int` cell PHP would turn into a
/// `float`, so the store throws instead of keeping a wrapped value.
#[test]
fn test_overflow_of_a_typed_reference_static_throws() {
    assert_output(
        r#"function inc(int &$r) { $r += 2; }
function f() { static $n = 9223372036854775804; inc($n); echo $n, "\n"; $n++; $n++; }
function g() { static $n = 9223372036854775804; inc($n); $n = $n + 5; }
try { f(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { g(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        "9223372036854775806\nTyped local $n expects int\nTyped local $n expects int\n",
    );
}

/// The raw cell holds one scalar type for the whole program run. A store that PHP would let
/// change it, or another kind of reference to the static, is refused and never converted.
#[test]
fn test_statics_that_do_not_keep_the_parameter_type_are_refused() {
    let boxed = "cannot bind typed by-reference storage";
    for (body, expected) in [
        ("inc($n); $n = '5';", "cannot reassign $n from int to string; the static $n is passed"),
        ("inc($n); $n = null;", "cannot reassign $n from int to null"),
        ("inc($n); $n = 1.5;", "cannot reassign $n from int to float"),
        ("inc($n); $n = true;", "cannot reassign $n from int to bool"),
        ("inc($n); $n /= 2;", "cannot reassign $n from int to float"),
        ("inc($n); $n = $c;", "cannot reassign $n from int to mixed"),
        ("inc($n); $y = ($n = 'q');", "cannot reassign $n from int to string"),
        ("app($s); $s = 5;", "cannot reassign $s from string to int"),
        ("app($s); $s++;", boxed),
        ("inc($n); $r = &$n; $r = 1.5;", boxed),
        ("inc($n); foreach ([1.5] as $n) {}", boxed),
        ("inc($n); [$n] = ['a'];", boxed),
        ("inc($n); any($n);", boxed),
        ("inc($n); unset($n);", boxed),
        ("inc($n); $f = function () use (&$n) { $n = 'x'; };", boxed),
        ("inc($z);", boxed),
    ] {
        let source = format!(
            "<?php function inc(int &$x) {{ $x++; }} function app(string &$x) {{ $x .= 'x'; }} \
             function any(&$x) {{ $x = 'any'; }} \
             function g(mixed $c) {{ static $n = 0; static $s = '9'; static $z = null; {body} }} g(1);"
        );
        let error = compile_cli_file_with_flags_expect_failure(&source, &[]);
        assert!(error.contains(expected), "{body}: expected `{expected}` in: {error}");
    }
}

/// `unset` drops the name, not the value: the next call binds the name to it again.
#[test]
fn test_unset_detaches_only_the_static_name() {
    assert_output(
        r#"function f() { static $c = null; var_dump($c); $c = [1]; unset($c); }
f(); f();
function gone() { static $n = 1; $n++; echo $n; unset($n); return isset($n); }
var_dump(gone(), gone());
function maybe() { static $n = "a"; if ($n === "azz") { unset($n); $n = "local"; } $n .= "z"; echo $n, " "; }
maybe(); maybe(); maybe(); maybe();
"#,
        r#"NULL
array(1) {
  [0]=>
  int(1)
}
23bool(false)
bool(false)
az azz localz localz "#,
    );
}

/// `$n = &$other` moves the name to another cell; the static keeps its value.
#[test]
fn test_rebinding_the_static_name_leaves_the_static_alone() {
    assert_output(
        r#"function f(int $i) { static $n = 0; $n++; $other = 10 * $i; $n = &$other; $n++; return $other; }
echo f(1), " ", f(2), "\n";
function g() { static $n = 0; $keep = &$n; $other = "o"; $n = &$other; $n .= "!"; $keep++; return "$keep$other"; }
echo g(), " ", g(), "\n";
function each() { static $n = 0; echo $n, " "; foreach (["a", "b"] as $k => $v) { $n++; } $a = [1, 2]; foreach ($a as &$n) { $n *= 2; } return implode(",", $a); }
echo each(), " ", each(), "\n";
"#,
        r#"11 21
1o! 2o!
0 2,4 2 2,4
"#,
    );
}

/// By-reference captures, array entries and properties keep the static's cell alive and shared.
#[test]
fn test_closures_and_containers_share_the_static() {
    assert_output(
        r#"function f() { static $n = 1; $g = function () use (&$n) { $n++; return $n; }; $g(); return $g; }
$first = f(); $second = f();
echo $first(), $second(), "\n";
function g() { static $n = 0; $old = $n; $a = [&$n]; $a[0] = "s"; return $old; }
var_dump(g(), g());
class Box { public $p = 0; }
function h(Box $b) { static $n = 0; $old = $n; $b->p = &$n; return $old; }
$b = new Box;
var_dump(h($b)); $b->p = "zz"; var_dump(h($b));
$k = function () { static $n = null; $old = $n; $r = &$n; $r = "w" . $r; return $old; };
var_dump($k(), $k(), $k());
"#,
        r#"45
int(0)
string(1) "s"
int(0)
string(2) "zz"
NULL
string(1) "w"
string(2) "ww"
"#,
    );
}

/// A function returning by reference hands out the static itself.
#[test]
fn test_reference_return_hands_out_the_static() {
    assert_output(
        r#"function &f() { static $n = 0; return $n; }
$x = &f(); $x = 5; $y = &f(); $y++;
echo f(), "\n";
"#,
        r#"6
"#,
    );
}

/// Builtins that take a reference update the static's own array or value.
#[test]
fn test_builtin_reference_parameters_write_the_static() {
    assert_output(
        r#"function sorted(int $i) { static $a = [3, 1]; $a[] = $i; sort($a); return $a; }
echo implode(",", sorted(2)), "|", implode(",", sorted(0)), "|", implode(",", sorted(9)), "\n";
function queue(int $i): array { static $a = [5]; array_push($a, $i); array_shift($a); return $a; }
echo implode(",", queue(1)), "|", implode(",", queue(2)), "\n";
function cast() { static $n = 0; $old = $n; settype($n, "string"); return $old; }
var_dump(cast(), cast());
"#,
        r#"1,2,3|0,1,2,3|0,1,2,3,9
1|2
int(0)
string(1) "0"
"#,
    );
}

/// Array writes through an alias survive growth, element types and list-to-hash conversion.
#[test]
fn test_referenced_static_arrays_grow_and_change_shape() {
    assert_output(
        r#"function f() { static $a = []; $r = &$a; $r[] = 1.5; $r["k"] = "v"; return $a; }
f(); echo json_encode(f()), "\n";
function g() { static $a = [1]; $r = &$a; $r[] = "s"; return $a; }
g(); echo json_encode(g()), "\n";
function h(string $k): array { static $a = ["q" => 1]; $r = &$a; $r[$k] = 2; return $a; }
h("a"); echo json_encode(h("b")), "\n";
function many(int $i): int { static $a = [0]; $r = &$a; $r[] = "v" . $i; return count($a); }
for ($i = 0; $i < 60; $i++) { $n = many($i); }
echo $n, "\n";
function by(int $i) { static $a = [5, 6]; foreach ($a as &$v) { $v += $i; } unset($v); return $a; }
by(1); echo json_encode(by(2)), "\n";
"#,
        r#"{"0":1.5,"k":"v","1":1.5}
[1,"s","s"]
{"q":1,"a":2,"b":2}
61
[8,9]
"#,
    );
}

/// Every activation shares one cell, and an exception leaves the static as last written.
#[test]
fn test_referenced_statics_survive_recursion_and_exceptions() {
    assert_output(
        r#"function f($n) { static $depth = 0; $d = &$depth; $d++; if ($n > 0) { f($n - 1); } echo $depth; $d--; return $depth; }
echo ":", f(3), "\n", f(1), "\n";
function g() {
    try { static $n = 0; $r = &$n; $r++; if ($n == 12) { throw new Exception("e$n"); } return "n$n"; }
    catch (Exception $e) { return $e->getMessage(); }
    finally { $r += 10; }
}
echo g(), " ", g(), " ", g(), "\n";
class A { static function make() { static $n = 0; $r = &$n; return ++$r; } }
class B extends A {}
echo A::make(), B::make(), A::make(), B::make(), "\n";
"#,
        r#":43210
210
n1 e12 n23
1234
"#,
    );
}

/// Replacing the object through the alias destroys it at once; the last one dies at exit.
#[test]
fn test_referenced_static_object_is_destroyed_when_replaced_or_at_exit() {
    assert_output(
        r#"class P { public $v; function __construct($v) { $this->v = $v; } function __destruct() { echo "~", $this->v, " "; } }
function f($k) { static $o = null; $r = &$o; $r = new P($k); echo $o->v, " "; }
f(1); f(2); f(3);
echo "end ";
"#,
        r#"1 ~1 2 ~2 3 end ~3 "#,
    );
}

/// Without any reference: `static $n = null` is only null on the first call, so what a later
/// call reads or returns is not typed as null.
#[test]
fn test_null_initialized_static_is_typed_for_later_calls() {
    assert_output(
        r#"function f(?string $v) { static $n = null; if ($v !== null) { $n = $v; } return $n; }
var_dump(f(null), f("a"), f(null));
class P { public int $v = 0; function inc() { $this->v++; return $this; } }
function inst() { static $o = null; if ($o === null) { $o = new P; } return $o; }
inst()->inc(); inst()->inc();
echo inst()->v, "\n";
function lazy() { static $a = null; if ($a === null) { $a = [1, 2]; } $a[] = 5; return count($a); }
echo lazy(), lazy(), lazy(), "\n";
"#,
        r#"NULL
string(1) "a"
string(1) "a"
2
345
"#,
    );
}

/// Declaring a name `static` after it held a value rebinds it to the static's storage, and
/// drops what was known about the earlier value: the return type check still runs.
#[test]
fn test_static_declaration_rebinds_a_bound_name() {
    assert_output(
        r#"function param(int $v) { static $v = 3; $v++; return $v; }
echo param(1), param(1), "\n";
function local() { $v = "s"; static $v = 3; $v++; return $v; }
echo local(), local(), "\n";
final class Service {}
function run(?Service $value): Service { $value ??= new Service(); static $value = null; return $value; }
try { run(null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        r#"45
45
run(): Return value must be of type Service, null returned
"#,
    );
}

/// A binding between a static's boxed cell and storage of another shape is a compile error,
/// not a program that loses the write: a typed property, a typed by-reference parameter as the
/// source, and a `global` name.
#[test]
fn test_unsupported_static_bindings_are_refused() {
    for (source, expected) in [
        (
            r#"<?php class O { public string $p = "p"; }
function g() { static $n = 0; $o = new O; $n = &$o->p; $n .= "!"; return $o->p; } echo g();"#,
            "$n cannot be bound by reference to this `string` storage",
        ),
        (
            r#"<?php function g(string &$x) { static $n = 0; $n = &$x; $n .= "!"; } $s = "s"; g($s); echo $s;"#,
            "$n cannot be bound by reference to this `string` storage",
        ),
        (
            r#"<?php function g() { static $n = 0; global $w; $w = &$n; $w = 5; return $n; } $w = 1; echo g(), g();"#,
            "The global variable $w cannot be bound by reference to the static variable $n",
        ),
    ] {
        let error = compile_cli_file_with_flags_expect_failure(source, &[]);
        assert!(error.contains(expected), "expected `{expected}` in: {error}");
    }
}
