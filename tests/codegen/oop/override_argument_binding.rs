//! Purpose:
//! End-to-end codegen tests for virtual calls whose runtime method names, orders or defaults its
//! parameters differently from the method the call was checked against.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - PHP binds named, omitted and unpacked arguments against the method it selects at run time.
//! - The dispatch must evaluate every argument once, in source order, and release what it owns.
//! - Every fixture is plain PHP, so `ELEPHC_PHP_CHECK=1` compares it against the interpreter.

use super::*;

/// Asserts one fixture's stdout and that its heap balances.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Renamed, reordered and omitted parameters bind against the runtime class, including an
/// override inherited by a subclass, one restored by a grandchild, and a nullsafe call.
#[test]
fn test_instance_call_binds_arguments_to_runtime_method() {
    assert_clean(
        r#"<?php
class P { function f(int $a = 1, int $b = 2): string { return "P a=$a b=$b"; } }
class C extends P { function f(int $b = 3, int $a = 4): string { return "C a=$a b=$b"; } }
class D extends C {}
class E extends D { function f(int $a = 5, int $b = 6): string { return "E a=$a b=$b"; } }
function run(P $o): string { return $o->f(a: 9) . "|" . $o->f() . "|" . $o->f(7) . "|" . $o->f(b: 8, a: 2) . "|" . $o->f(1, 2); }
function maybe(?P $o): ?string { return $o?->f(a: 9); }
foreach ([new P, new C, new D, new E] as $o) { echo run($o), "|", maybe($o), "\n"; }
var_dump(maybe(null));
"#,
        "P a=9 b=2|P a=1 b=2|P a=7 b=2|P a=2 b=8|P a=1 b=2|P a=9 b=2\n\
         C a=9 b=3|C a=4 b=3|C a=4 b=7|C a=2 b=8|C a=2 b=1|C a=9 b=3\n\
         C a=9 b=3|C a=4 b=3|C a=4 b=7|C a=2 b=8|C a=2 b=1|C a=9 b=3\n\
         E a=9 b=6|E a=5 b=6|E a=7 b=6|E a=2 b=8|E a=1 b=2|E a=9 b=6\n\
         NULL\n",
    );
}

/// A name only the called class declares fills its parameter instead of the variadic, and
/// `func_num_args()` counts what that binding passed.
#[test]
fn test_late_static_variadic_binds_names_to_called_class() {
    assert_clean(
        r#"<?php
class P {
    static function f($x = 0, ...$r): string { return "P x=$x r=" . json_encode($r) . " n=" . func_num_args(); }
    static function run(): string { return static::f(y: 9) . "|" . static::f() . "|" . static::f(1, z: 3) . "|" . static::f(x: 4); }
    function viaThis(): string { return static::f(y: 9) . "|" . $this->f(y: 9); }
}
class C extends P { static function f($y = 7, ...$r): string { return "C y=$y r=" . json_encode($r) . " n=" . func_num_args(); } }
echo P::run(), "\n", C::run(), "\n", (new P)->viaThis(), "\n", (new C)->viaThis(), "\n";
"#,
        "P x=0 r={\"y\":9} n=0|P x=0 r=[] n=0|P x=1 r={\"z\":3} n=1|P x=4 r=[] n=1\n\
         C y=9 r=[] n=1|C y=7 r=[] n=0|C y=1 r={\"z\":3} n=1|C y=7 r={\"x\":4} n=0\n\
         P x=0 r={\"y\":9} n=0|P x=0 r={\"y\":9} n=0\n\
         C y=9 r=[] n=1|C y=9 r=[] n=1\n",
    );
}

/// Late static calls and static methods called on an object use the nearest override, also when
/// a grandchild returns to the parent's own binding.
#[test]
fn test_static_call_defaults_come_from_called_class() {
    assert_clean(
        r#"<?php
class P {
    static function f(int $a, int $b = 2): string { return "P$a,$b"; }
    static function run(): string { return static::f(1) . "|" . static::f(b: 4, a: 3); }
    function viaThis(): string { return $this->f(1) . "|" . static::f(1) . "|" . self::f(1); }
}
class C extends P { static function f(int $b, int $a = 7): string { return "C$a,$b"; } }
class D extends C {}
class E extends D { static function f(int $a, int $b = 2): string { return "E$a,$b"; } }
foreach ([[P::run(), new P], [C::run(), new C], [D::run(), new D], [E::run(), new E]] as [$run, $o]) { echo $run, "|", $o->viaThis(), "\n"; }
"#,
        "P1,2|P3,4|P1,2|P1,2|P1,2\nC7,1|C3,4|C7,1|C7,1|P1,2\n\
         C7,1|C3,4|C7,1|C7,1|P1,2\nE1,2|E3,4|E1,2|E1,2|P1,2\n",
    );
}

/// Interface calls bind against each implementation, also with appended optional parameters,
/// enum implementations and defaults that name the declaring class.
#[test]
fn test_interface_call_binds_arguments_to_implementation() {
    let out = compile_and_run(
        r#"<?php
interface I { const D = 5; function f(int $a = self::D, int $b = 2): string; }
class A implements I { const D2 = 10; function f(int $a = self::D2, int $b = 20): string { return "A$a,$b"; } }
class B implements I { function f(int $b = 30, int $a = 40, int $c = 50): string { return "B$a,$b,$c"; } }
enum En implements I { case X; function f(int $b = 5, int $a = 6): string { return "En$a,$b"; } }
function run(I $o): string { return $o->f(a: 9) . "|" . $o->f() . "|" . $o->f(7) . "|" . $o->f(b: 8); }
foreach ([new A, new B, En::X] as $o) { echo run($o), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "A9,20|A10,20|A7,20|A10,8\nB9,30,50|B40,30,50|B40,7,50|B40,8,50\nEn9,5|En6,5|En6,7|En6,8\n"
    );
}

/// Static and runtime unpacks bind by the runtime method's names, and an override that rejects
/// the arguments throws PHP's error after evaluating them.
#[test]
fn test_unpacked_and_rejected_arguments_bind_to_runtime_method() {
    assert_clean(
        r#"<?php
class P { function f(int $a = 1, int $b = 2): string { return "P$a,$b"; } }
class C extends P { function f(int $b = 5, int $a = 6): string { return "C$a,$b"; } }
class R extends P { function f(int $q = 7, int $z = 8): string { return "R$q,$z"; } }
function say(int $x): int { echo "<$x>"; return $x; }
function dyn(P $o, array $x): string { try { return $o->f(...$x); } catch (Error $e) { return $e->getMessage(); } }
function named(P $o): string { try { return $o->f(say(3), b: say(4)); } catch (Error $e) { return $e->getMessage(); } }
foreach ([new P, new C, new R] as $o) {
    echo $o->f(...[1, 2]), "|", dyn($o, ['a' => 5]), "|", dyn($o, [5]), "|", dyn($o, []), "|", dyn($o, [7, 'b' => 8]), "|", named($o), "\n";
}
"#,
        "P1,2|P5,2|P5,2|P1,2|P7,8|<3><4>P3,4\n\
         C2,1|C5,5|C6,5|C6,5|Named parameter $b overwrites previous argument|<3><4>Named parameter $b overwrites previous argument\n\
         R1,2|Unknown named parameter $a|R5,8|R7,8|Unknown named parameter $b|<3><4>Unknown named parameter $b\n",
    );
}

/// A value that reaches a parameter of another type through its name or position is checked
/// against the runtime method, since the checker saw only the static one.
#[test]
fn test_reordered_parameter_types_are_checked_at_run_time() {
    let out = compile_and_run(
        r#"<?php
class P { function f(int $n = 1, int|string $s = "x"): string { return "P n=$n s=$s"; } }
class C extends P { function f(int|string $s = "y", int|string $n = 7): string { return "C n=$n s=$s"; } }
class D extends P { function f(int $s = 3, int|string $n = 8): string { return "D n=$n s=" . json_encode($s); } }
function run(P $o, string $s): string { try { return $o->f(s: $s); } catch (TypeError $e) { return explode(", called", $e->getMessage())[0]; } }
foreach ([new P, new C, new D] as $o) { echo run($o, "12"), "|", run($o, "zz"), "|", $o->f(n: 5), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "P n=1 s=12|P n=1 s=zz|P n=5 s=x\nC n=7 s=12|C n=7 s=zz|C n=5 s=y\n\
         D n=8 s=12|D::f(): Argument #1 ($s) must be of type int, string given|D n=5 s=3\n"
    );
}

/// Arguments run once and in source order, nested virtual calls included, and temporaries passed
/// to an override, returned from one or alive when one throws are released.
#[test]
fn test_dispatched_arguments_evaluate_once_and_release() {
    assert_clean(
        r#"<?php
class T { function __construct(public string $n) {} function __destruct() { echo "~{$this->n} "; } }
abstract class P {
    abstract function f(?T $a = null, array $l = [1], string $s = "d"): array;
    function n(int $a = 1, int $b = 2): int { return $a * 10 + $b; }
}
class A extends P { function f(?T $a = null, array $l = [1], string $s = "d"): array { return ["A", $a?->n, $l, $s]; } }
class B extends P {
    function f(?T $x = null, array $k = [2, 3], string $s = "e"): array { return ["B", $x?->n, $k, $s]; }
    function n(int $b = 3, int $a = 4): int { return $a * 100 + $b; }
}
class X extends P { function f(?T $a = null, array $l = [9], string $s = "t"): array { throw new Exception("X" . $s); } }
function run(P $o, int $i): string {
    try { return json_encode($o->f(new T("o$i"), s: str_repeat("z", $i))) . json_encode($o->f()); }
    catch (Exception $e) { return $e->getMessage(); }
}
function nested(P $o): string { $x = 5; return $o->n(a: $o->n(b: $o->n())) . "," . $o->n(b: $x++, a: $x++) . ",$x"; }
foreach ([new A, new B, new X] as $o) { echo run($o, 1), run($o, 2), nested($o), "\n"; }
"#,
        "~o1 [\"A\",\"o1\",[1],\"z\"][\"A\",null,[1],\"d\"]~o2 [\"A\",\"o2\",[1],\"zz\"][\"A\",null,[1],\"d\"]222,65,7\n\
         ~o1 [\"B\",\"o1\",[2,3],\"z\"][\"B\",null,[2,3],\"e\"]~o2 [\"B\",\"o2\",[2,3],\"zz\"][\"B\",null,[2,3],\"e\"]80303,605,7\n\
         ~o1 Xz~o2 Xzz222,65,7\n",
    );
}

/// By-reference parameters keep the caller's place when the other arguments bind differently,
/// and by-reference returns still alias the selected method's storage.
#[test]
fn test_references_survive_runtime_binding() {
    assert_clean(
        r#"<?php
class P {
    public int $v = 1;
    function &r(int $a = 1, int $b = 2) { $this->v = $a * 10 + $b; return $this->v; }
    function m(array &$x, int $n = 1, string $t = "p"): void { $x[] = "P$n$t"; }
}
class C extends P {
    function &r(int $b = 3, int $a = 4) { $this->v = $a * 100 + $b; return $this->v; }
    function m(array &$x, int $n = 5, string $t = "c"): void { $x[] = "C$n$t"; }
}
function run(P $o): void {
    $q =& $o->r(a: 5); $q++; echo $o->v, " ";
    $a = []; $copy = $a; $o->m($a); $o->m($a, t: "T"); $o->m(t: str_repeat("w", count($a)), x: $a);
    echo json_encode([$a, $copy]), "\n";
}
run(new P); run(new C);
"#,
        "53 [[\"P1p\",\"P1T\",\"P1ww\"],[]]\n504 [[\"C5c\",\"C5T\",\"C5ww\"],[]]\n",
    );
}

/// Protected overrides and receivers without a common signature (`mixed`, a union, `$this` in a
/// closure) bind against the runtime class too.
#[test]
fn test_protected_and_opaque_receivers_bind_to_runtime_method() {
    let out = compile_and_run(
        r#"<?php
class P {
    function f(int $a = 1, int $b = 2): string { return "P$a,$b"; }
    protected function h(string $x = "px", string $y = "py"): string { return "P$x$y"; }
    function via(): string { return $this->h(y: "Q") . (function () { return $this->h(x: "K"); })(); }
}
class C extends P {
    function f(int $b = 3, int $a = 4): string { return "C$a,$b"; }
    protected function h(string $y = "cy", string $x = "cx"): string { return "C$x$y"; }
}
class U { function f(int $b = 30, int $a = 40): string { return "U$a,$b"; } }
function opaque(mixed $o): string { return $o->f(a: 9) . "|" . $o->f(); }
function union(P|U $o): string { return $o->f(a: 9) . "|" . $o->f(7); }
foreach ([new P, new C, new U] as $o) { echo opaque($o), "|", union($o), "\n"; }
echo (new P)->via(), "|", (new C)->via(), "\n";
"#,
    );
    assert_eq!(
        out,
        "P9,2|P1,2|P9,2|P7,2\nC9,3|C4,3|C9,3|C4,7\nU9,30|U40,30|U9,30|U40,7\nPpxQPKpy|CcxQCKcy\n"
    );
}
