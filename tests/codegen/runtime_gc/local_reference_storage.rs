//! Purpose:
//! Heap-debug regressions for writes through a reference that change the storage type of an
//! ordinary local variable.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - Every expected output is PHP's. Each name of a reference must read the value the last write
//!   stored, whichever name wrote it and whatever type it has.
//! - Each fixture runs with and without the EIR optimizer and must leave the heap clean.
//! - Bindings that would give one cell two payload shapes must be refused at compile time.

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
            "referenced local leaked: {}",
            out.stderr
        );
    }
}

/// The reported program: an append of another element type is read back through the variable.
#[test]
fn test_append_through_an_alias_keeps_both_elements() {
    assert_output(
        r#"function f() { $a = [1]; $r = &$a; $r[] = "s"; return $a; }
var_dump(f());
function back() { $a = [1]; $r = &$a; $a[] = "s"; $r["k"] = 2.5; return $r; }
echo json_encode(back()), "\n";
function element() { $a = [1, 2]; $r = &$a; $r[0] = "x"; $r[] = [3]; return $a; }
echo json_encode(element()), "\n";
function shared() { $a = [1]; $copy = $a; $r = &$a; $r[] = "s"; return [$a, $copy]; }
echo json_encode(shared()), "\n";
"#,
        r#"array(2) {
  [0]=>
  int(1)
  [1]=>
  string(1) "s"
}
{"0":1,"1":"s","k":2.5}
["x",2,[3]]
[[1,"s"],[1]]
"#,
    );
}

/// The reported program: a conditional store through the alias replaces a null.
#[test]
fn test_conditional_rebind_of_a_null_variable_is_read_back() {
    assert_output(
        r#"function g($v) { $n = null; $r = &$n; if ($v !== null) { $r = $v; } return $n; }
var_dump(g("a"), g(null), g(3), g([1, "b"]));
function chain($v) { $a = 1; $b = &$a; $c = &$b; $c = $v; return [$a, $b]; }
echo json_encode([chain("s"), chain(1.5), chain(null)]), "\n";
function text($v) { $s = "abc"; $r = &$s; $r[1] = "X"; $r .= $v; echo $s, "\n"; $r = null; return $s ?? "none"; }
var_dump(text(9));
"#,
        r#"string(1) "a"
NULL
int(3)
array(2) {
  [0]=>
  int(1)
  [1]=>
  string(1) "b"
}
[["s","s"],[1.5,1.5],[null,null]]
aXc9
string(4) "none"
"#,
    );
}

/// Writes on loop back edges, in handlers and in `finally` reach every name.
#[test]
fn test_loops_and_handlers_replace_the_shared_value() {
    assert_output(
        r#"function turns($n) {
    $v = null; $r = &$v;
    for ($i = 0; $i < $n; $i++) {
        echo json_encode($v), " ";
        if ($i === 0) { $r = "one"; } elseif ($i === 1) { $r = [2]; } else { $r = $i / 2; }
    }
    return $v;
}
var_dump(turns(4));
function rows($n) {
    $out = [];
    for ($i = 0; $i < $n; $i++) { $row = []; $p = &$row; $p[] = $i; $p[] = "r$i"; $out[] = $row; unset($p); }
    return $out;
}
echo json_encode(rows(3)), "\n";
function handled($throw) {
    $a = [1]; $r = &$a;
    try { $r[] = "s"; if ($throw) { throw new Exception("e"); } $r[] = 2.5; }
    catch (Exception $e) { $r[] = $e->getMessage(); }
    finally { $a[] = null; }
    return $a;
}
echo json_encode([handled(true), handled(false)]), "\n";
"#,
        r#"null "one" [2] 1 float(1.5)
[[0,"r0"],[1,"r1"],[2,"r2"]]
[[1,"s","e",null],[1,"s",2.5,null]]
"#,
    );
}

/// By-value parameters are boxed on entry; methods and generators follow the same rule.
#[test]
fn test_parameters_methods_and_generators_share_boxed_storage() {
    assert_output(
        r#"function param(array $p) { $r = &$p; $r[0] = "chg"; return $p; }
$orig = [1, 2]; echo json_encode([param($orig), $orig]), "\n";
class Box {
    private $seen = [];
    function put($v) { $n = null; $r = &$n; $r = $v; $this->seen[] = $n; return $this; }
    static function key(int $k) { $r = &$k; $r = "k$k"; return $k; }
    function each() { $a = [1]; $r = &$a; foreach ([1, "x"] as $e) { $r[] = $e; yield $a; } }
    function seen() { return $this->seen; }
}
echo json_encode((new Box)->put("x")->put([1])->put(null)->seen()), Box::key(3), "\n";
foreach ((new Box)->each() as $a) { echo json_encode($a), "\n"; }
"#,
        r#"[["chg",2],[1,2]]
["x",[1],null]k3
[1,1]
[1,1,"x"]
"#,
    );
}

/// A by-reference capture or a reference element is another name of the variable.
#[test]
fn test_captures_and_reference_elements_write_the_variable() {
    assert_output(
        r#"function counter() {
    $list = []; $n = null;
    $add = function ($v) use (&$list, &$n) { $list[] = $v; $list[] = 1; $n = "last $v"; };
    $add("a"); $add("b");
    return [$list, $n];
}
echo json_encode(counter()), "\n";
function nested() {
    $x = null;
    $outer = function () use (&$x) { $inner = function () use (&$x) { $x = "deep"; }; $inner(); };
    $outer();
    return $x;
}
echo nested(), "\n";
function element() { $n = null; $list = [&$n]; $list[0] = "through"; return $n; }
echo element(), "\n";
function copied() { $x = 1; $list = [&$x]; $copy = $list; $copy[0] = "s"; return $x; }
function passed($b) { $b[0] = null; }
function outside() { $x = 1; $list = [&$x]; passed($list); return $x; }
function iterated() { $x = 1.5; $list = ["k" => &$x]; foreach ($list as &$v) { $v = "q"; } return $x; }
function grown() { $x = [1]; $list = [&$x]; $list[0][] = "s"; return $x; }
echo json_encode([copied(), outside(), iterated(), grown()]), "\n";
"#,
        r#"[["a",1,"b",1],"last b"]
deep
through
["s",null,"q",[1,"s"]]
"#,
    );
}

/// Which variable an alias holds can depend on the path, so its type can too.
#[test]
fn test_a_name_bound_on_some_paths_reads_either_value() {
    assert_output(
        r#"function either($c) { $a = [1]; $x = 9; $b = &$a; if ($c) { $b = &$x; } $read = $b; $b = 10; return [$read, $a, $x]; }
echo json_encode([either(true), either(false)]), "\n";
function looped($n) { $a = "q"; $x = 9; $b = &$a; for ($i = 0; $i < $n; $i++) { echo $b, "|"; $b = &$x; } return $b; }
var_dump(looped(3), looped(0));
function arms($c) { $a = "q"; $x = 9; if ($c) { $b = &$x; } else { $b = &$a; } return $b; }
var_dump(arms(true), arms(false));
"#,
        r#"[[9,[1],10],[[1],10,9]]
q|9|9|int(9)
string(1) "q"
int(9)
string(1) "q"
"#,
    );
}

/// A boxed variable that always holds an array is accepted wherever PHP takes an array.
#[test]
fn test_known_arrays_still_work_as_arrays() {
    assert_output(
        r#"function count_all(array $a): int { return count($a); }
function f($x): array {
    $a = [3, 1, 2]; $r = &$a; $r[] = $x; sort($r);
    echo implode(",", $a), ":", count_all($a), "\n";
    $a[] = "z"; echo array_pop($r), array_shift($r), "\n";
    array_push($r, "p"); array_unshift($a, true); array_splice($a, 1, 1);
    foreach ($r as $k => &$v) { $v = "$k:"; }
    unset($v);
    return $a;
}
echo json_encode(f(9)), "\n";
function scalars($x): string {
    $a = 1; $r = &$a; $r = $x; echo strlen($a); $r = 4; echo $a + 1; $r = "end";
    return $a;
}
echo scalars("q"), "\n";
"#,
        r#"1,2,3,9:4
z1
["0:","1:","2:","3:"]
15end
"#,
    );
}

/// Taking an element reference turns a null variable into an array, as path walks rely on.
#[test]
fn test_element_references_create_arrays_in_null_variables() {
    assert_output(
        r#"function put(array $paths) {
    $root = [];
    foreach ($paths as $path => $v) {
        $ref = &$root;
        foreach (explode(".", $path) as $p) { $ref = &$ref[$p]; }
        $ref = $v; unset($ref);
    }
    return $root;
}
echo json_encode(put(["a.b.c" => 1, "a.b.d" => "x", "e" => null])), "\n";
function copy_stays_null(mixed $x) { $copy = $x; $y = &$x["b"]; $y = "v"; return [$x, $copy]; }
echo json_encode(copy_stays_null(null)), "\n";
function alias_sees_it() { $x = null; $z = &$x; $c = $x; $y = &$x["b"]["c"]; $y = 1; return [$z, $c]; }
echo json_encode(alias_sees_it()), "\n";
class Holder { public mixed $m = null;
    function fill() { $old = $this->m; $r = &$this->m["k"]; $r = 1; return $old; } }
$h = new Holder; var_dump($h->fill()); echo json_encode($h), "\n";
"#,
        r#"{"a":{"b":{"c":1,"d":"x"}},"e":null}
[{"b":"v"},null]
[{"b":{"c":1}},null]
NULL
{"m":{"k":1}}
"#,
    );
}

/// Main-program variables without a `global` user share a boxed cell too.
#[test]
fn test_top_level_variables_follow_their_alias() {
    assert_output(
        r#"$a = [1]; $r = &$a; $r[] = "s";
$n = null; $m = &$n; $m = "set";
echo json_encode([$a, $r, $n]), "\n";
unset($r, $m); $a[] = 2.5; $n = 1;
echo json_encode([$a, $n]), "\n";
"#,
        r#"[[1,"s"],[1,"s"],"set"]
[[1,"s",2.5],1]
"#,
    );
}

/// An alias moved to a variable of another type used to read it in the old representation.
#[test]
fn test_rebinding_an_alias_to_another_type_reads_the_new_cell() {
    assert_output(
        r#"function floats() { $a = [1]; $b = &$a; $x = 2.5; $b = &$x; $b = 3.5; $a[] = 4; return [$a, $b, $x]; }
function strings() { $a = 1.5; $b = &$a; $b = 2.5; $x = "s"; $b = &$x; $b = "t"; return [$a, $b, $x]; }
function plain() { $b = [5]; $x = "s"; $b = &$x; $b = "t"; return [$b, $x]; }
function detached() { $b = 1; $r = &$b; $r = 2; unset($b); $b = "s"; $q = &$b; $q = [1]; return [$r, $b]; }
echo json_encode([floats(), strings(), plain(), detached()]), "\n";
"#,
        r#"[[[1,4],3.5,3.5],[2.5,"t","t"],["t","t"],[2,[1]]]
"#,
    );
}

/// A boxed value that no longer fits a declared type is a `TypeError`, as in PHP.
#[test]
fn test_a_retyped_shared_value_is_checked_at_its_typed_boundaries() {
    assert_output(
        r#"declare(strict_types=1);
final class Service {}
function poke(array $b): bool { $b[0] = null; return true; }
function element(?string $x): string { $bucket = [&$x]; if ($x === null || !poke($bucket)) { return ""; } return $x; }
function captured(?string $x): string { $f = function () use (&$x): bool { $x = null; return true; }; if ($x === null || !$f()) { return ""; } return $x; }
function aliased(?Service $s, bool $drop): Service { $s ??= new Service; $r = &$s; if ($drop) { $r = null; } return $s; }
function need(int $v): void { echo $v, "|"; }
function looped(?int $v): void { $v ??= 1; foreach ([1, 2] as $x) { need($v); $r = &$v; $r = null; } }
foreach ([fn() => element("q"), fn() => captured("q"), fn() => aliased(null, false), fn() => aliased(null, true), fn() => looped(5)] as $call) {
    try { var_dump($call() !== null); } catch (TypeError $e) { echo "TypeError\n"; }
}
"#,
        r#"TypeError
TypeError
bool(true)
TypeError
5|TypeError
"#,
    );
}

/// A by-reference callee, `array_push()` and `array_splice()` store another type in the shared cell.
#[test]
fn test_callees_and_builtins_retype_a_shared_variable() {
    assert_output(
        r#"function set(mixed &$slot): void { $slot = "changed"; }
function put(&$slot): void { $slot = [1.5]; }
function calls() { $a = 1; $r = &$a; set($a); $first = $r; put($r); return [$first, $a]; }
function moved() { $items = ["k" => new stdClass]; $r = &$items["k"]; $n = 1; $r = &$n; set($r); return [$n, gettype($items["k"])]; }
function pushed() { $a = [1]; $show = function () use (&$a) { return json_encode($a); }; array_push($a, "s"); return $show(); }
function spread(int $n) { $a = [1]; $r = &$a; $tail = [$n, "t"]; array_push($a, ...$tail); return $r; }
function spliced() { $a = [1, 2]; $r = &$a; array_splice($a, 1, 1, ["x", 2.5]); return $r; }
echo json_encode([calls(), moved(), pushed(), spread(4), spliced()]), "\n";
"#,
        r#"[["changed",[1.5]],["changed","object"],"[1,\"s\"]",[1,4,"t"],[1,"x",2.5]]
"#,
    );
}

/// A name cannot share one cell between a boxed variable and raw typed storage.
#[test]
fn test_mismatched_reference_storage_is_refused() {
    for (source, message) in [
        (
            r#"<?php class P { public int $i = 1; }
function f() { $o = new P; $a = 5; $r = &$a; $r = "x"; $r = &$o->i; $r = 9; return $a; }
echo f();"#,
            "$r cannot be bound by reference to this `int` storage",
        ),
        (
            r#"<?php function f(int &$p) { $a = null; $p = &$a; $p = "x"; return $a; }
$m = 1; echo f($m);"#,
            "$p has `int` storage and cannot be bound by reference to $a",
        ),
    ] {
        let error = compile_cli_file_with_flags_expect_failure(source, &[]);
        assert!(error.contains(message), "{error}");
    }
}
