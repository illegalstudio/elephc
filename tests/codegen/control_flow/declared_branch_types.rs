//! Purpose:
//! Regression tests for branch merges and array literals whose arms or elements are static
//! properties or dynamic member reads, typed from their declarations rather than their syntax
//! (issue #1501). Call, clone, assignment, pipe, constant, enum-case and nullsafe arms are
//! already typed from their declarations on main and are not repeated here.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (`codegen_tests_core`).
//!
//! Key details:
//! - Every fixture reads `$argc` so the ternary, `?:` and `match` survive AST constant folding.
//! - The syntactic fallback answered `Int` for these shapes, which sized the merge temp as an
//!   integer: an array arm became its element count, a string or object arm became `0`, a
//!   float arm was truncated, a dynamic `new` object crashed the read back, and a literal
//!   element was stamped as an integer. Expected output is from php.

use super::*;

/// Verifies a ternary over two static array properties yields the chosen array, at top level
/// and inside a function, rather than the array's element count (the shape of issue #1501).
#[test]
fn test_ternary_over_static_array_properties_keeps_the_array() {
    let out = compile_and_run(
        r#"<?php
class C { public static array $strs = ["a", "b"]; public static array $more = ["c"]; }
$x = $argc > 0 ? C::$strs : C::$more;
var_dump($x);
function g(int $n) { $y = $n > 0 ? C::$strs : C::$more; var_dump($y); }
g($argc);
g(0);
"#,
    );
    assert_eq!(
        out,
        "array(2) {\n  [0]=>\n  string(1) \"a\"\n  [1]=>\n  string(1) \"b\"\n}\n\
         array(2) {\n  [0]=>\n  string(1) \"a\"\n  [1]=>\n  string(1) \"b\"\n}\n\
         array(1) {\n  [0]=>\n  string(1) \"c\"\n}\n"
    );
}


/// Verifies ternaries over static string, object, int/float and untyped properties keep each
/// arm's value: strings and objects were read back as `0`, and a float arm was truncated.
#[test]
fn test_ternary_over_static_scalar_object_and_untyped_properties() {
    let out = compile_and_run(
        r#"<?php
class O { public int $v = 5; }
class C {
    public static string $s1 = "hello";
    public static string $s2 = "world";
    public static ?O $o1 = null;
    public static ?O $o2 = null;
    public static int $i = 7;
    public static float $f = 1.5;
    public static $untyped = ["u"];
}
C::$o1 = new O();
$t = new O();
$t->v = 9;
C::$o2 = $t;
echo $argc > 0 ? C::$s1 : C::$s2, "\n";
echo strlen($argc > 5 ? C::$s1 : C::$s2), "\n";
echo ($argc > 0 ? C::$o1 : C::$o2)->v, "\n";
echo ($argc > 5 ? C::$o1 : C::$o2)->v, "\n";
var_dump($argc > 0 ? C::$i : C::$f);
var_dump($argc > 5 ? C::$i : C::$f);
var_dump($argc > 0 ? C::$untyped : C::$s1);
"#,
    );
    assert_eq!(
        out,
        "hello\n5\n5\n9\nint(7)\nfloat(1.5)\narray(1) {\n  [0]=>\n  string(1) \"u\"\n}\n"
    );
}


/// Verifies `?:`, `match`, `self::`/`static::` arms, a `foreach` source and a copied result
/// over static array properties, and that writing the copy leaves the property untouched.
#[test]
fn test_short_ternary_match_and_foreach_over_static_array_properties() {
    let out = compile_and_run(
        r#"<?php
class C {
    public static array $strs = ["a", "b"];
    public static array $more = ["c"];
    public static string $s = "hello";
    public static function pick(int $n): array { return $n > 0 ? self::$strs : static::$more; }
}
echo implode(",", C::$strs ?: C::$more), "\n";
echo implode(",", match ($argc) { 1 => C::$strs, default => C::$more }), "\n";
echo match ($argc) { 1 => C::$s, default => "other" }, "\n";
echo implode(",", C::pick($argc)), "|", implode(",", C::pick(0)), "\n";
foreach ($argc > 0 ? C::$strs : C::$more as $v) {
    echo $v, ";";
}
echo "\n";
$y = $argc > 0 ? C::$strs : C::$more;
$y[0] = "changed";
echo count($y), " ", C::$strs[0], " ", $y[0], "\n";
"#,
    );
    assert_eq!(out, "a,b\na,b\nhello\na,b|c\na;b;\n2 a changed\n");
}


/// Verifies indexed and associative array literals type a static-property element from its
/// declaration: an array element was stamped `int` and printed as its count, and the
/// associative form failed to compile with an unsupported `hash_set` value type.
#[test]
fn test_array_literals_with_static_property_elements() {
    let out = compile_and_run(
        r#"<?php
class C {
    public static array $strs = ["a", "b"];
    public static string $s = "hello";
    public static float $f = 1.5;
    public static $untyped = ["u"];
}
var_dump([C::$strs, C::$s, C::$f]);
var_dump(["k" => C::$strs, "s" => C::$s, "f" => C::$f, "u" => C::$untyped]);
"#,
    );
    assert_eq!(
        out,
        "array(3) {\n  [0]=>\n  array(2) {\n    [0]=>\n    string(1) \"a\"\n    [1]=>\n    string(1) \"b\"\n  }\n  [1]=>\n  string(5) \"hello\"\n  [2]=>\n  float(1.5)\n}\n\
         array(4) {\n  [\"k\"]=>\n  array(2) {\n    [0]=>\n    string(1) \"a\"\n    [1]=>\n    string(1) \"b\"\n  }\n  [\"s\"]=>\n  string(5) \"hello\"\n  [\"f\"]=>\n  float(1.5)\n  [\"u\"]=>\n  array(1) {\n    [0]=>\n    string(1) \"u\"\n  }\n}\n"
    );
}


/// Verifies indexed and associative literals of a nullable scalar static property box the
/// element instead of stamping the literal with the inline `TaggedScalar` representation:
/// the associative form panicked in `hash_value_type_tag`, and the indexed form read every
/// non-null payload as `NULL`. Covers `null`, `0` and a non-zero value in both literal shapes.
#[test]
fn test_array_literals_with_nullable_static_property_elements() {
    let out = compile_and_run(
        r#"<?php
class C {
    public static ?int $n5 = 5;
    public static ?int $n0 = 0;
    public static ?int $nn = null;
    public static ?bool $bf = false;
    public static ?string $bs = "s";
}
var_dump([C::$n5]);
var_dump([C::$n0]);
var_dump([C::$nn]);
var_dump(["k" => C::$n5]);
var_dump(["k" => C::$n0]);
var_dump(["k" => C::$nn]);
var_dump([C::$bf, C::$bs]);
var_dump(["b" => C::$bf, "s" => C::$bs]);
"#,
    );
    assert_eq!(
        out,
        "array(1) {\n  [0]=>\n  int(5)\n}\n\
         array(1) {\n  [0]=>\n  int(0)\n}\n\
         array(1) {\n  [0]=>\n  NULL\n}\n\
         array(1) {\n  [\"k\"]=>\n  int(5)\n}\n\
         array(1) {\n  [\"k\"]=>\n  int(0)\n}\n\
         array(1) {\n  [\"k\"]=>\n  NULL\n}\n\
         array(2) {\n  [0]=>\n  bool(false)\n  [1]=>\n  string(1) \"s\"\n}\n\
         array(2) {\n  [\"b\"]=>\n  bool(false)\n  [\"s\"]=>\n  string(1) \"s\"\n}\n"
    );
}


/// Verifies nullable static-property arms keep `null`, `0` and `false` through ternary,
/// `match` and `??` merges, where a narrower merge temp could read a tagged payload as zero
/// or lose the null.
#[test]
fn test_nullable_static_property_arms_through_branch_merges() {
    let out = compile_and_run(
        r#"<?php
class C {
    public static ?int $n5 = 5;
    public static ?int $nn = null;
    public static ?bool $bf = false;
    public static ?string $bs = "s";
}
var_dump($argc > 0 ? C::$n5 : C::$nn);
var_dump($argc > 5 ? C::$n5 : C::$nn);
var_dump(match ($argc) { 1 => C::$n5, default => C::$nn });
var_dump(C::$nn ?? C::$n5);
var_dump(C::$n5 ?? C::$nn);
var_dump($argc > 0 ? C::$bf : C::$bs);
var_dump($argc > 0 ? C::$bs : C::$bf);
"#,
    );
    assert_eq!(
        out,
        "int(5)\nNULL\nint(5)\nint(5)\nint(5)\nbool(false)\nstring(1) \"s\"\n"
    );
}


/// Verifies an `int` and a `bool` static-property join keeps each arm's runtime tag in both
/// argument orders and across ternary, `?:` and `match`: letting one side win labelled a taken
/// `int(7)` as `bool(true)` and a taken `false` as `int(0)`.
#[test]
fn test_int_and_bool_static_arms_keep_their_own_tags() {
    let out = compile_and_run(
        r#"<?php
class C {
    public static int $i = 7;
    public static bool $flag = false;
    public static bool $on = true;
}
var_dump($argc > 0 ? C::$i : C::$flag);
var_dump($argc > 0 ? C::$flag : C::$i);
var_dump($argc > 0 ? C::$on : C::$i);
var_dump($argc > 0 ? C::$i : C::$on);
var_dump($argc > 5 ? C::$i : C::$flag);
var_dump($argc > 5 ? C::$flag : C::$i);
var_dump(match ($argc) { 1 => C::$i, default => C::$flag });
var_dump(match ($argc) { 1 => C::$flag, default => C::$i });
var_dump(C::$flag ?: C::$i);
var_dump(C::$i ?: C::$flag);
"#,
    );
    assert_eq!(
        out,
        "int(7)\nbool(false)\nbool(true)\nint(7)\nbool(false)\nint(7)\nint(7)\n\
         bool(false)\nint(7)\nint(7)\n"
    );
}


/// Verifies static-property and call arms in a loop release every merged value: the heap is
/// clean at exit, so no arm leaks the reference its merge temp acquired.
#[test]
fn test_static_property_and_call_arms_in_a_loop_are_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class O { public $v = 5; }
class C {
    public static array $strs = ["a", "b"];
    public static array $more = ["c"];
    public static string $s1 = "hello";
    public static string $s2 = "world";
    public static ?O $o1 = null;
    public static ?O $o2 = null;
}
function f() { return ["f1", "f2"]; }
class D { public function m() { return ["mm"]; } }
C::$o1 = new O();
C::$o2 = new O();
$d = new D();
$total = 0;
for ($i = 0; $i < 20 + $argc; $i++) {
    $a = $i % 2 ? C::$strs : C::$more;
    $b = $i % 3 ? C::$s1 : C::$s2;
    $o = $i % 2 ? C::$o1 : C::$o2;
    $c = C::$strs ?: C::$more;
    $m = match ($i % 3) { 0 => C::$strs, 1 => C::$more, default => ["lit"] };
    $l = [C::$strs, C::$s1, "k" => C::$o1];
    $g = $i % 2 ? f() : $d->m();
    $total += count($a) + strlen($b) + $o->v + count($c) + count($m) + count($l) + count($g);
}
echo $total;
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "405");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}


/// Verifies dynamic property reads, nullsafe dynamic property and method calls, `new $cls()`
/// and `clone` arms keep their values: arrays printed counts and objects failed to compile.
#[test]
fn test_ternary_over_dynamic_members_dynamic_new_and_clone() {
    let out = compile_and_run(
        r#"<?php
class O {
    public int $v = 5;
    public array $p = ["a", "b"];
    public function xs(): array { return ["x", "y"]; }
}
$c = new O();
$z = $argc > 0 ? new O() : null;
$pn = "p";
$mn = "xs";
echo implode(",", $argc > 0 ? $c->$pn : $c->$pn), "\n";
echo implode(",", $argc > 0 ? $c->$mn() : $c->$mn()), "\n";
echo implode(",", $argc > 0 ? $z?->$pn : $z?->$pn), "\n";
echo implode(",", $argc > 0 ? $z?->$mn() : $z?->$mn()), "\n";
$cls = "O";
$a = $argc > 0 ? new $cls() : new $cls();
echo $a->v, "\n";
$q = new O();
$q->v = 8;
$b = $argc > 0 ? clone $q : clone $c;
echo $b->v, "\n";
"#,
    );
    assert_eq!(out, "a,b\nx,y\na,b\nx,y\n5\n8\n");
}


/// Verifies a null-only static property (no declared type, or a null default) boxes as `mixed`
/// in both literal shapes: stamping `Void` made the hash store refuse the value, and the
/// indexed form read the null sentinel back as `int(9223372036854775806)`.
#[test]
fn test_array_literals_with_null_only_static_property_elements() {
    let out = compile_and_run(
        r#"<?php
class C { public static $value; public static $n = null; }
var_dump(["k" => C::$value]);
var_dump([C::$value]);
var_dump(["k" => C::$n]);
var_dump([C::$n]);
"#,
    );
    assert_eq!(
        out,
        "array(1) {\n  [\"k\"]=>\n  NULL\n}\n\
         array(1) {\n  [0]=>\n  NULL\n}\n\
         array(1) {\n  [\"k\"]=>\n  NULL\n}\n\
         array(1) {\n  [0]=>\n  NULL\n}\n"
    );
}

/// Verifies ternary arms over null-only static properties merge as `null`, not as the null
/// sentinel integer: the syntactic `int` temp read the sentinel back as
/// `int(9223372036854775806)` where PHP prints `NULL`.
#[test]
fn test_null_only_static_property_arms_merge_as_null() {
    let out = compile_and_run(
        r#"<?php
class C { public static $value; public static $n = null; public static ?int $ni = null; }
var_dump($argc > 0 ? C::$value : C::$n);
var_dump($argc > 0 ? C::$ni : C::$n);
var_dump($argc > 5 ? C::$value : C::$n);
"#,
    );
    assert_eq!(out, "NULL\nNULL\nNULL\n");
}
/// Verifies branch arms whose container type the merge cannot read before lowering — a
/// property read on an untyped receiver and subscripts of a static property or a call
/// result — merge as boxed `Mixed` instead of the syntactic `int`, which made `implode`
/// receive an integer and fail with an unsupported EIR backend feature.
#[test]
fn test_ternary_over_untyped_receiver_property_and_subscript_arms() {
    let out = compile_and_run(
        r#"<?php
class C { public static array $m = ["k" => ["a", "b"], "j" => ["c"]]; public $p = ["p1", "p2"]; }
function f() { return [["x", "y"], ["z"]]; }
function wrap(string $s): array { return [$s, $s]; }
function pick($o, int $n) {
    echo implode(",", $n > 0 ? $o->p : $o->p), "\n";
}
pick(new C(), $argc);
echo implode(",", $argc > 0 ? C::$m["k"] : C::$m["j"]), "\n";
echo implode(",", $argc > 0 ? f()[0] : f()[1]), "\n";
echo implode(",", $argc > 0 ? ("w" |> wrap(...)) : ("v" |> wrap(...))), "\n";
"#,
    );
    assert_eq!(out, "p1,p2\na,b\nx,y\nw,w\n");
}

/// Verifies array-literal elements that are subscripts or magic static calls stamp from
/// what they resolve to, not the syntactic `int`: the element was stamped as an integer
/// and read back as a count (`int(2)`, `int(1)`) where PHP keeps the array.
#[test]
fn test_array_literals_with_subscript_and_magic_static_call_elements() {
    let out = compile_and_run(
        r#"<?php
class C { public static array $m = ["k" => ["a", "b"]]; }
class M { public static function __callStatic($n, $a): array { return ["static", $n]; } }
function f() { return [["x", "y"]]; }
var_dump([C::$m["k"]]);
var_dump([f()[0]]);
var_dump([M::items()]);
var_dump(["k" => M::items()]);
"#,
    );
    assert_eq!(
        out,
        "array(1) {\n  [0]=>\n  array(2) {\n    [0]=>\n    string(1) \"a\"\n    [1]=>\n    string(1) \"b\"\n  }\n}\n\
         array(1) {\n  [0]=>\n  array(2) {\n    [0]=>\n    string(1) \"x\"\n    [1]=>\n    string(1) \"y\"\n  }\n}\n\
         array(1) {\n  [0]=>\n  array(2) {\n    [0]=>\n    string(6) \"static\"\n    [1]=>\n    string(5) \"items\"\n  }\n}\n\
         array(1) {\n  [\"k\"]=>\n  array(2) {\n    [0]=>\n    string(6) \"static\"\n    [1]=>\n    string(5) \"items\"\n  }\n}\n"
    );
}

/// Verifies array-literal elements whose result the syntax cannot name — a dynamic member
/// read, a dynamic `new` and a pipe — stamp `mixed` instead of the syntactic `int`, which
/// read the element back as a count (`int(2)`, `int(0)`) where PHP keeps the array or
/// object. Same root cause as the merge arms (#1501), in the element typers.
#[test]
fn test_array_literals_with_dynamic_member_new_and_pipe_elements() {
    let out = compile_and_run(
        r#"<?php
class P { public array $arr = ["a", "b"]; }
function untyped($o) { return $o; }
function wrap(string $s): array { return [$s, $s]; }
$o = untyped(new P());
$prop = "arr";
$cls = "P";
var_dump([$o->$prop]);
var_dump(["k" => $o->$prop]);
$list = [new $cls()];
echo $list[0]->arr[1], "\n";
var_dump(["w" |> wrap(...)]);
var_dump(["k" => "w" |> wrap(...)]);
"#,
    );
    assert_eq!(
        out,
        "array(1) {\n  [0]=>\n  array(2) {\n    [0]=>\n    string(1) \"a\"\n    [1]=>\n    string(1) \"b\"\n  }\n}\n\
         array(1) {\n  [\"k\"]=>\n  array(2) {\n    [0]=>\n    string(1) \"a\"\n    [1]=>\n    string(1) \"b\"\n  }\n}\n\
         b\n\
         array(1) {\n  [0]=>\n  array(2) {\n    [0]=>\n    string(1) \"w\"\n    [1]=>\n    string(1) \"w\"\n  }\n}\n\
         array(1) {\n  [\"k\"]=>\n  array(2) {\n    [0]=>\n    string(1) \"w\"\n    [1]=>\n    string(1) \"w\"\n  }\n}\n"
    );
}
