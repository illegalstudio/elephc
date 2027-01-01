//! Purpose:
//! Regression tests for keys an associative-array spread contributes: a dynamic read, a read the
//! folder must not answer from the literal, and a spread nested inside a callable's argument array.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `LC_ALL=C php` output from PHP 8.4.20.
//! - A literal that mixes explicit keys with a spread is `ExprKind::ArrayLiteralMixed`, an
//!   ordered entry list; neither single-shape node can hold it. A pass that only special-cases
//!   `ArrayLiteralAssoc` must therefore leave the mixed node dynamic, which is what stops the
//!   effect analysis from calling a spread-supplied key a statically missing offset and the
//!   folder from answering an access from the literal entry the spread overwrites.

use crate::support::*;

/// Spreading arrays of arrays beside an explicit key preserves each nested array's payload.
#[test]
fn test_assoc_spread_preserves_nested_array_values() {
    let out = compile_and_run(r#"<?php
$rows = [...[[1], [2]], 'last' => [3]];
foreach ($rows as $row) { echo $row[0], "\n"; }
$source = ['first' => [4], 'second' => [5]];
$rows = [...$source, 'last' => [6]];
foreach ($rows as $row) { echo $row[0], "\n"; }
"#);
    assert_eq!(out, "1\n2\n3\n4\n5\n6\n");
}

/// Verifies a key contributed only by a spread is readable through a runtime key expression, and
/// that a key the literal writes itself still reads back unchanged.
#[test]
fn test_assoc_spread_supplies_a_dynamic_key_read() {
    let out = compile_and_run(
        r#"<?php
$extra = ["b" => "spread"];
$key = "b";
var_dump(["a" => 1, ...$extra][$key]);
var_dump(["a" => 1, ...$extra]["a"]);
"#,
    );
    assert_eq!(out, "string(6) \"spread\"\nint(1)\n");
}

/// Verifies a literal-key access is not folded to the pair the spread overwrites.
///
/// PHP merges the spread source in source order, so `["a" => 1, ...["a" => ...]]["a"]` is the
/// spread's value, not the `1` the earlier pair carries.
#[test]
fn test_assoc_spread_overwrites_an_earlier_literal_key() {
    let out = compile_and_run(
        r#"<?php
$extra = ["a" => "overwritten"];
var_dump(["a" => 1, ...$extra]["a"]);
"#,
    );
    assert_eq!(out, "string(11) \"overwritten\"\n");
}

/// Verifies a spread nested inside a callable's argument array still binds every named parameter.
///
/// The nested spread must stay dynamic: flattening the literal would push the null placeholder as
/// an argument and drop the source, losing `count` entirely.
#[test]
fn test_assoc_spread_inside_callable_argument_array() {
    let out = compile_and_run(
        r#"<?php
function label(string $name, int $count): string { return $name . ":" . $count; }
$rest = ["count" => 7];
var_dump(call_user_func_array("label", ["name" => "items", ...$rest]));
"#,
    );
    assert_eq!(out, "string(7) \"items:7\"\n");
}

/// `array_merge()` refuses string keys in an unpacked source and non-array operands, and unpacks
/// any Traversable, whether called directly or through a string callable.
#[test]
fn test_array_merge_unpacked_sources_and_callables() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function gen() { yield [1]; yield [2]; }
function g(iterable $i) { return array_merge(...$i); }
function c0() { $a = ["s" => [1]]; $f = "array_merge"; return array_merge(...$a); }
function c1() { $a = ["s" => [1]]; $f = "array_merge"; return $f(...["k" => [1]]); }
function c2() { $a = ["s" => [1]]; $f = "array_merge"; return $f([1], 2); }
function c3() { $a = ["s" => [1]]; $f = "array_merge"; return $f(2); }
function c4() { $a = ["s" => [1]]; $f = "array_merge"; return $f([1], 2, [3]); }
function c5() { $a = ["s" => [1]]; $f = "array_merge"; return $f([1], [2]); }
function c6() { $a = ["s" => [1]]; $f = "array_merge"; return $f(); }
function c7() { $a = ["s" => [1]]; $f = "array_merge"; return array_merge(...gen()); }
function c8() { $a = ["s" => [1]]; $f = "array_merge"; return array_merge([9], ...new ArrayIterator([[1], [2]])); }
function c9() { $a = ["s" => [1]]; $f = "array_merge"; return g(gen()); }
try { echo json_encode(c0()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo json_encode(c1()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo json_encode(c2()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo json_encode(c3()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo json_encode(c4()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo json_encode(c5()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo json_encode(c6()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo json_encode(c7()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo json_encode(c8()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo json_encode(c9()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert!(out.success, "{}\n{}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "ArgumentCountError: array_merge() does not accept unknown named parameters\n\
         ArgumentCountError: array_merge() does not accept unknown named parameters\n\
         TypeError: array_merge(): Argument #2 must be of type array, int given\n\
         TypeError: array_merge(): Argument #1 must be of type array, int given\n\
         TypeError: array_merge(): Argument #2 must be of type array, int given\n\
         [1,2]\n[]\n[1,2]\n[9,1,2]\n[1,2]\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A literal that unpacks the list an array builtin hands back compiles inside a function.
#[test]
fn test_literal_unpacking_a_builtin_result_list_inside_a_function() {
    let out = compile_and_run(
        r#"<?php
function a() { return [...array_values([1, 2])]; }
function b() { $r = array_reverse([1, 2]); return [...$r]; }
function c() { return [0, ...array_slice([1, 2, 3], 1)]; }
echo json_encode(a()), json_encode(b()), json_encode(c());
"#,
    );
    assert_eq!(out, "[1,2][2,1][0,2,3]");
}

/// Runtime-source eval refuses named arguments and non-array operands of `array_merge()` with
/// PHP's catchable errors.
#[test]
fn test_eval_array_merge_refuses_names_and_non_arrays() {
    let out = compile_and_run(
        r#"<?php
$code = $argc > 9 ? '' : '
foreach ([function () { return array_merge(5); }, function () { return array_merge(...["a" => [1]]); }, function () { return array_merge(k: [1]); }, function () { return array_merge([1], [2]); }] as $c) {
    try { echo json_encode($c()), "|"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "|"; }
}';
eval($code);
"#,
    );
    assert_eq!(
        out,
        "TypeError: array_merge(): Argument #1 must be of type array, int given|\
         ArgumentCountError: array_merge() does not accept unknown named parameters|\
         ArgumentCountError: array_merge() does not accept unknown named parameters|[1,2]|"
    );
}

/// A string callable naming `array_merge` refuses a boolean or an object as PHP does.
#[test]
fn test_array_merge_callable_refuses_booleans_and_objects() {
    for (argument, given) in [("true", "true"), ("new stdClass", "stdClass")] {
        let out = compile_and_run(&format!(
            r#"<?php
function h() {{ $f = "array_merge"; try {{ $f([1], {argument}); }} catch (TypeError $e) {{ echo $e->getMessage(); }} }}
h();
"#
        ));
        assert_eq!(out, format!("array_merge(): Argument #2 must be of type array, {given} given"));
    }
}

/// eval() by-reference array builtins leave nothing allocated, whether the array is a variable, an
/// element or a property.
#[test]
fn test_eval_array_mutators_release_what_they_read() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$code = $argc > 9 ? '' : 'class P { public $n = [3,1,2]; }
$a = [3,1,2]; sort($a);
$b = [[3,1,2]]; sort($b[0]); array_push($b[0], 4); array_pop($b[0]); array_splice($b[0], 1, 1);
array_walk($b[0], function(&$v) { $v++; });
$o = new P; sort($o->n); array_push($o->n, 4); array_walk($o->n, function(&$v) { $v++; });
echo json_encode([$a, $b, $o->n]);';
eval($code);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "[[1,2,3],[[2,4]],[2,3,4,5]]");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Writes that create two or more array dimensions compile and keep their values, from a local, a
/// property or a static property, including `[]` appends below the second one.
#[test]
fn test_nested_writes_create_their_dimensions() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P { public $n = []; public array $m = []; public static $s = []; }
$a = []; $a[0][0][] = 3; $a[0][0][] = 4; $a[1]["x"][] = 5; echo json_encode($a), "\n";
$o = new P; $o->n[0][0][] = 3; $o->m[0][0][] = 4; P::$s[0][0][] = 2; echo json_encode([$o->n, $o->m, P::$s]), "\n";
$q = new P; $q->n[0][0] = 3; $q->n[0][1][2] = 3; echo json_encode($q->n), "\n";
$c = []; for ($i = 0; $i < 4; $i++) { $c["k" . ($i % 2)]["v"][] = $i; } echo json_encode($c), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "[[[3,4]],{\"x\":[5]}]\n[[[[3]]],[[[4]]],[[[2]]]]\n[[3,{\"2\":3}]]\n{\"k0\":{\"v\":[0,2]},\"k1\":{\"v\":[1,3]}}\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A by-reference variadic reached through a callee chosen at run time takes variables and
/// properties by reference, and a `foreach` by reference over it neither crashes nor leaks.
#[test]
fn test_by_ref_variadic_chosen_at_run_time_writes_back() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function inc(&...$r) { foreach ($r as &$v) { $v++; } }
function add(int &...$r) { $r[0]++; $r[1] += 10; }
$s = $argc > 5 ? 'x' : '';
$f = 'inc' . $s;
$g = 'add' . $s;
$a = 1; $b = 2; $f($a, $b); echo "$a $b\n";
$o = new stdClass; $o->p = 1; $g($o->p, $a); echo "{$o->p} $a\n";
$g($a, $o->p); echo "$a {$o->p}\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "2 3\n2 12\n13 12\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A nested write past the end of a dimension keys it in a hash, with no null gaps.
#[test]
fn test_nested_writes_with_sparse_keys_leave_no_gaps() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P { public $q = []; public static $s = []; }
$a = []; $a[1][2][] = 3; echo json_encode($a), count($a), "\n";
$o = new P; $o->q[2][3] = 1; P::$s[5][1][] = 2; echo json_encode([$o->q, P::$s]), "\n";
$b = []; $b[0][0][] = 1; $b[0][2][] = 2; $b[0][1][] = 3; $b[-1][0][] = 4; echo json_encode($b), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "{\"1\":{\"2\":[3]}}1\n[{\"2\":{\"3\":1}},{\"5\":{\"1\":[2]}}]\n{\"0\":{\"0\":[1],\"2\":[2],\"1\":[3]},\"-1\":[[4]]}\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `settype()` on an element or property inside `eval()` stores the converted value once.
#[test]
fn test_eval_settype_on_element_and_property_keeps_the_value() {
    let out = compile_and_run(
        r#"<?php
$code = $argc > 5 ? '' : 'class O { public $i = "5"; } $a = ["q" => "7"]; settype($a["q"], "int"); $x = ["zz"]; $y = ["yy"];
$o = new O; settype($o->i, "int"); $z = ["new"]; echo json_encode($a), json_encode($o);';
eval($code);
"#,
    );
    assert_eq!(out, "{\"q\":7}{\"i\":5}");
}
