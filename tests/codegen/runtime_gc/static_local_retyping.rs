//! Purpose:
//! Heap-debug regressions for function static locals whose stored values change type.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the codegen integration test suite.
//!
//! Key details:
//! - A static outlives the call, so a read ABOVE a store sees that store's value on the next
//!   call. Every case therefore reads the static before retyping it and calls at least twice.
//! - The boxed storage owns each value it holds, so every program must also end leak-free.
//! - Expected output is PHP 8.3's. The harness routes diagnostics to stderr.

use crate::support::{
    compile_and_run_with_heap_debug, compile_cli_file_with_flags_expect_failure, without_ir_opt,
};

/// Runs `source` with and without the EIR passes and checks its stdout and its heap balance.
fn assert_clean(source: &str, expected: &str) {
    for out in [
        compile_and_run_with_heap_debug(source),
        without_ir_opt(|| compile_and_run_with_heap_debug(source)),
    ] {
        assert_eq!(out.stdout, expected, "stderr: {}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "retyped static locals leaked: {}",
            out.stderr
        );
    }
}

/// An array stored into an int static is read back as an array, not as its raw storage word.
#[test]
fn test_static_int_local_assigned_an_array_is_read_back_as_an_array() {
    assert_clean(
        r#"<?php
function f() { static $n = 0; $n = $n ? "s" . $n : 1; echo $n, "\n"; $n = [3, 4]; }
f(); f();
function g() { static $n = 0; echo json_encode($n), "\n"; $n = [3, 4]; }
g(); g(); g();
"#,
        "1\nsArray\n0\n[3,4]\n[3,4]\n",
    );
}

/// Every other pair of storage types survives to the next call too.
#[test]
fn test_static_local_retypings_survive_to_the_next_call() {
    assert_clean(
        r#"<?php
class C { public $v = 5; }
class D { public $w = 6; }
function int_string() { static $n = 0; var_dump($n); $n = "str"; }
function string_int() { static $n = "a"; var_dump($n); $n = 3; }
function array_int() { static $n = [1, 2]; echo json_encode($n), "\n"; $n = 7; }
function null_object() { static $n = null; echo $n === null ? "null" : $n->v, "\n"; $n = new C; }
function object_null() { static $n = new C; echo $n === null ? "null" : $n->v, "\n"; $n = null; }
function object_object() { static $n = new C; echo $n instanceof C ? "C" : $n->w, "\n"; $n = new D; }
function int_float() { static $n = 0; var_dump($n); $n = 1.5; }
function int_null() { static $n = 5; var_dump($n); $n = null; }
function false_string() { static $n = false; var_dump($n); $n = "x"; }
function null_string() { static $n = null; var_dump($n); $n = "s" . strlen("abc"); }
function null_nullable_int(?int $v) { static $n = null; var_dump($n); $n = $v; }
function list_hash() { static $n = [1, 2]; echo json_encode($n), "\n"; $n = ["a" => 1]; }
function int_list_append() { static $n = [1]; echo json_encode($n), "\n"; $n[] = "s"; }
function hash_append() { static $n = ["a" => "x"]; echo json_encode($n), "\n"; $n[] = 5; }
function overflow() { static $n = PHP_INT_MAX; var_dump($n); $n++; }
int_string(); int_string();
string_int(); string_int();
array_int(); array_int();
null_object(); null_object();
object_null(); object_null();
object_object(); object_object();
int_float(); int_float();
int_null(); int_null();
false_string(); false_string();
null_string(); null_string();
null_nullable_int(3); null_nullable_int(null); null_nullable_int(4);
list_hash(); list_hash();
int_list_append(); int_list_append();
hash_append(); hash_append();
overflow(); overflow();
"#,
        concat!(
            "int(0)\nstring(3) \"str\"\n",
            "string(1) \"a\"\nint(3)\n",
            "[1,2]\n7\n",
            "null\n5\n",
            "5\nnull\n",
            "C\n6\n",
            "int(0)\nfloat(1.5)\n",
            "int(5)\nNULL\n",
            "bool(false)\nstring(1) \"x\"\n",
            "NULL\nstring(2) \"s3\"\n",
            "NULL\nint(3)\nNULL\n",
            "[1,2]\n{\"a\":1}\n",
            "[1]\n[1,\"s\"]\n",
            "{\"a\":\"x\"}\n{\"a\":\"x\",\"0\":5}\n",
            "int(9223372036854775807)\nfloat(9.223372036854776E+18)\n",
        ),
    );
}

/// The retyping store may be an unpack, a `foreach` target, `??=`, or sit in another branch, and
/// the body may be a method, a closure, a generator or the top level.
#[test]
fn test_static_local_retyping_store_forms_and_bodies() {
    assert_clean(
        r#"<?php
class K {
    function m() { static $n = 0; $o = $n; $n = [1, "z"]; return json_encode($o); }
    static function s() { static $n = "q"; $o = $n; $n = 1.25; return $o; }
}
function unpacked() { static $n = 0; var_dump($n); [$n, $b] = ["q", 2]; }
function each_value() { static $n = 0; var_dump($n); foreach (["a", "b"] as $n) {} }
function coalesce() { static $n = 0; var_dump($n); $n ??= "s"; $n = true; }
function branches() { static $n = 0; var_dump($n); if ($n === 0) { $n = "s"; } else { $n = 0; } }
function returned() { static $n = 0; $o = $n; $n = 1.5; return $o; }
function singleton(): K { static $k = null; if ($k === null) { $k = new K; } return $k; }
function gen() { static $n = 0; yield $n; $n = "g"; yield $n; }
$closure = function () { static $n = 0; var_dump($n); $n = "clo"; };
unpacked(); unpacked();
each_value(); each_value();
coalesce(); coalesce();
branches(); branches(); branches();
var_dump(returned(), returned());
echo (new K)->m(), (new K)->m(), K::s(), K::s(), "\n";
var_dump(singleton() === singleton());
foreach ([1, 2] as $_) { foreach (gen() as $v) { echo $v, ","; } }
echo "\n";
$closure(); $closure();
static $top = 0;
for ($i = 0; $i < 2; $i++) { var_dump($top); $top = "top"; }
"#,
        concat!(
            "int(0)\nstring(1) \"q\"\n",
            "int(0)\nstring(1) \"b\"\n",
            "int(0)\nbool(true)\n",
            "int(0)\nstring(1) \"s\"\nint(0)\n",
            "int(0)\nfloat(1.5)\n",
            "0[1,\"z\"]q1.25\n",
            "bool(true)\n",
            "0,g,g,g,\n",
            "int(0)\nstring(3) \"clo\"\n",
            "int(0)\nstring(3) \"top\"\n",
        ),
    );
}

/// The string conversion of the stored array warns as in PHP.
#[test]
fn test_static_array_read_back_as_a_string_warns() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { static $n = 0; $n = $n ? "s" . $n : 1; $n = [3, 4]; }
f(); f();
"#,
    );
    assert_eq!(
        out.stderr.matches("Warning: Array to string conversion").count(),
        1,
        "stderr: {}",
        out.stderr
    );
}

/// A null-initialized cache still satisfies declared return types, whichever way it is filled.
#[test]
fn test_static_null_caches_satisfy_declared_returns() {
    assert_clean(
        r#"<?php
class C { public $v = 5; }
function coalesced(string $k): array { static $m = null; $m ??= ["x" => 1]; $m[$k] = 2; return $m; }
function assigned(): array { static $m = null; $m = [count($m ?? [])]; return $m; }
function guarded(): C { static $c = null; if ($c === null) { $c = new C; } $c->v++; return $c; }
function previous(): ?array { static $p = null; $r = $p; $p = ["a" => [1, 2]]; return $r; }
function selected(?array $set = null): ?array { static $cur = null; if ($set !== null) { $cur = $set; } return $cur; }
coalesced("a");
echo json_encode(coalesced("b")), json_encode(assigned()), json_encode(assigned()), "\n";
guarded();
echo guarded()->v, "\n";
var_dump(previous() === null);
echo previous()["a"][1], "\n";
var_dump(selected());
selected([1, 2]);
echo json_encode(selected()), "\n";
"#,
        "{\"x\":1,\"a\":2,\"b\":2}[0][1]\n7\nbool(true)\n2\nNULL\n[1,2]\n",
    );
}

/// `unset()` only detaches the name in PHP, so the next call still reads the static's old value.
/// Storing null into the boxed cell would lose it, so the shape is refused instead.
#[test]
fn test_unset_of_a_retyped_static_local_is_refused() {
    let error = compile_cli_file_with_flags_expect_failure(
        r#"<?php
function f() { static $n = 0; var_dump($n); $n = "kept"; unset($n); }
f(); f();
"#,
        &[],
    );
    assert!(
        error.contains("unset() of the static local $n is not supported"),
        "unexpected refusal: {error}"
    );
}
