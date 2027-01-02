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
/// not a program that loses the write: a typed property, a typed by-reference parameter in
/// either direction, and a `global` name.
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
        (
            r#"<?php function inc(int &$x) { $x++; } function g() { static $n = 0; inc($n); return $n; } echo g(), g();"#,
            "Function 'inc' parameter $x cannot bind typed by-reference storage",
        ),
    ] {
        let error = compile_cli_file_with_flags_expect_failure(source, &[]);
        assert!(error.contains(expected), "expected `{expected}` in: {error}");
    }
}



/// A declared container return checks the runtime tag of a referenced static's cell: a write
/// through an object-property alias that replaces the array with a string throws PHP's return
/// TypeError at the `return` (#3327).
#[test]
fn test_container_return_checks_runtime_tag_of_referenced_static() {
    assert_output(
        r#"class Box { public $v; }
function f(): array {
    static $a = [];
    $b = new Box;
    $b->v = &$a;
    $b->v = "oops";
    return $a;
}
try { f(); echo "reached\n"; } catch (TypeError $e) { echo "T:", $e->getMessage(), "\n"; }
function ok(): array {
    static $a = [1, 2];
    $b = new Box;
    $b->v = &$a;
    return $a;
}
var_dump(ok());"#,
        r#"T:f(): Return value must be of type array, string returned
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
"#,
    );
}

/// The same runtime check covers replacement through an array-element alias, a nullable
/// container return, and an iterable return.
#[test]
fn test_container_return_check_covers_element_alias_nullable_iterable() {
    assert_output(
        r#"function viaElement(): array {
    static $a = [];
    $arr = [&$a];
    $arr[0] = "oops";
    return $a;
}
try { viaElement(); echo "reached\n"; } catch (TypeError $e) { echo "T:", $e->getMessage(), "\n"; }
class Box2 { public $v; }
function nullableOk(): ?array {
    static $a = [];
    $b = new Box2;
    $b->v = &$a;
    $b->v = null;
    return $a;
}
var_dump(nullableOk());
function badNullable(): ?array {
    static $a = [];
    $b = new Box2;
    $b->v = &$a;
    $b->v = 5;
    return $a;
}
try { badNullable(); echo "reached\n"; } catch (TypeError $e) { echo "T:", $e->getMessage(), "\n"; }
function iter(): iterable {
    static $a = [];
    $b = new Box2;
    $b->v = &$a;
    $b->v = 42;
    return $a;
}
try { iter(); echo "reached\n"; } catch (TypeError $e) { echo "T:", $e->getMessage(), "\n"; }"#,
        r#"T:viaElement(): Return value must be of type array, string returned
NULL
T:badNullable(): Return value must be of type ?array, int returned
T:iter(): Return value must be of type Traversable|array, int returned
"#,
    );
}
