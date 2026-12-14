//! Purpose:
//! End-to-end coverage for `new $class(...)` and `new static(...)` binding their arguments to the
//! declared scalar parameters of the constructor the runtime class selects.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is verbatim `php` 8.5 stdout; `__FILE__` is replaced so the "called in"
//!   path is stable. elephc reports deprecations on stderr, where they are checked separately.
//! - Class names are runtime strings, so the checker never sees the constructor being called.

use super::*;
/// Coercive mode: each class converts the argument for its own declared scalar (numeric strings, floats, bools, `int` to `string`), a class without a constructor ignores the arguments, and a refused value throws the `TypeError` naming the selected class.
#[test]
fn test_dynamic_new_binds_weak_mode_scalar_arguments() {
    let output = compile_and_run_capture(
        r##"<?php
class P { function __construct(public int $n) {} }
class F { function __construct(public float $f) {} }
class T { function __construct(public string $s) {} }
class B { function __construct(public bool $b) {} }
class E { public $a = 1; }
$p = 'P'; $fc = 'F'; $t = 'T'; $b = 'B'; $e = 'E';
var_dump((new $p("7"))->n, (new $p(7.0))->n, (new $p(true))->n, (new $p("1.5"))->n);
var_dump((new $fc("1.5"))->f, (new $fc(3))->f);
var_dump((new $t(12))->s, (new $t(1.5))->s, (new $t(false))->s);
var_dump((new $b("0"))->b, (new $b(2))->b);
var_dump((new $e("x", 2))->a);
foreach (['P', 'F', 'T', 'B'] as $c) {
    var_dump((new $c("5"))->{$c === 'P' ? 'n' : ($c === 'F' ? 'f' : ($c === 'T' ? 's' : 'b'))});
}
foreach ([[$p, "abc"], [$fc, "abc"], [$p, []], [$p, null], [$t, null]] as [$c, $v]) {
    try { new $c($v); echo "no error\n"; } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
try { new $p("abc"); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
try { new $b([]); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
"##,
    );
    assert!(output.success, "program failed: {}", output.stderr);
    assert_eq!(
        output.stdout,
        "int(7)\nint(7)\nint(1)\nint(1)\nfloat(1.5)\nfloat(3)\nstring(2) \"12\"\nstring(3) \"1.5\"\nstring(0) \"\"\nbool(false)\nbool(true)\nint(1)\nint(5)\nfloat(5)\nstring(1) \"5\"\nbool(true)\nP::__construct(): Argument #1 ($n) must be of type int, string given, called in F on line 17\nF::__construct(): Argument #1 ($f) must be of type float, string given, called in F on line 17\nP::__construct(): Argument #1 ($n) must be of type int, array given, called in F on line 17\nP::__construct(): Argument #1 ($n) must be of type int, null given, called in F on line 17\nT::__construct(): Argument #1 ($s) must be of type string, null given, called in F on line 17\nP::__construct(): Argument #1 ($n) must be of type int, string given, called in F on line 19\nB::__construct(): Argument #1 ($b) must be of type bool, array given, called in F on line 20\n"
    );
    assert!(output.stderr.contains("Implicit conversion from float-string \"1.5\" to int loses precision"), "{}", output.stderr);
}

/// `strict_types=1` in the calling file: only the `int`-to-`float` widening binds, every other scalar pair throws.
#[test]
fn test_dynamic_new_binds_scalar_arguments_under_caller_strict_types() {
    let out = compile_and_run(
        r##"<?php
declare(strict_types=1);
class P { function __construct(public int $n) {} }
class F { function __construct(public float $f) {} }
class T { function __construct(public string $s) {} }
$p = 'P'; $f = 'F'; $t = 'T';
var_dump((new $f(3))->f, (new $p(4))->n, (new $t("s"))->s);
try { new $p("7"); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
try { new $f("1.5"); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
try { new $t(12); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
try { new $p(1.0); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
"##,
    );
    assert_eq!(
        out,
        "float(3)\nint(4)\nstring(1) \"s\"\nP::__construct(): Argument #1 ($n) must be of type int, string given, called in F on line 8\nF::__construct(): Argument #1 ($f) must be of type float, string given, called in F on line 9\nT::__construct(): Argument #1 ($s) must be of type string, int given, called in F on line 10\nP::__construct(): Argument #1 ($n) must be of type int, float given, called in F on line 11\n"
    );
}

/// Arguments held in `mixed` storage bind with PHP's parameter rules (not explicit casts), including when the class name itself comes from `mixed` storage.
#[test]
fn test_dynamic_new_binds_mixed_arguments_and_mixed_class_names() {
    let out = compile_and_run(
        r##"<?php
class P { function __construct(public int $n) {} }
class T { function __construct(public string $s) {} }
$vals = ["7", 8, "x", 2.5, null];
$p = 'P'; $t = 'T';
foreach ([0, 1] as $i) { $m = $vals[$i]; var_dump((new $p($m))->n); }
foreach ([0, 1, 3] as $i) { $m = $vals[$i]; var_dump((new $t($m))->s); }
foreach ([2, 4] as $i) {
    $m = $vals[$i];
    try { new $p($m); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
$names = ['c' => 'P', 'k' => 1];
$c = $names['c'];
var_dump((new $c("9"))->n);
try { new $c("x"); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
"##,
    );
    assert_eq!(
        out,
        "int(7)\nint(8)\nstring(1) \"7\"\nstring(1) \"8\"\nstring(3) \"2.5\"\nP::__construct(): Argument #1 ($n) must be of type int, string given, called in F on line 10\nP::__construct(): Argument #1 ($n) must be of type int, null given, called in F on line 10\nint(9)\nP::__construct(): Argument #1 ($n) must be of type int, string given, called in F on line 15\n"
    );
}

/// Named arguments bind to the declared parameter they name; promoted and plain constructor parameters bind alike.
#[test]
fn test_dynamic_new_binds_named_and_promoted_constructor_arguments() {
    let out = compile_and_run(
        r##"<?php
class P { function __construct(public int $a, public string $b = "d") {} }
class Q { public int $x; function __construct(int $x, public float $y) { $this->x = $x; } }
$p = 'P'; $q = 'Q';
$o = new $p(b: 3, a: "4");
var_dump($o->a, $o->b);
$o = new $p(a: 9.0);
var_dump($o->a, $o->b);
try { new $p(b: 1, a: "zz"); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
$o = new $q("12", "2");
var_dump($o->x, $o->y);
"##,
    );
    assert_eq!(
        out,
        "int(4)\nstring(1) \"3\"\nint(9)\nstring(1) \"d\"\nP::__construct(): Argument #1 ($a) must be of type int, string given, called in F on line 9\nint(12)\nfloat(2)\n"
    );
}

/// A scalar union and a `?int` parameter bind through `ScalarParamBind` for each selected class.
#[test]
fn test_dynamic_new_binds_scalar_union_and_nullable_parameters() {
    let out = compile_and_run(
        r##"<?php
class U { function __construct(public int|string $v) {} }
class N { function __construct(public ?int $v) {} }
$u = 'U'; $n = 'N';
var_dump((new $u("5"))->v, (new $u(5))->v, (new $u(true))->v, (new $u("abc"))->v);
var_dump((new $n(null))->v, (new $n("3"))->v, (new $n(4))->v);
try { new $n("abc"); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
try { new $u([]); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
"##,
    );
    assert_eq!(
        out,
        "string(1) \"5\"\nint(5)\nint(1)\nstring(3) \"abc\"\nNULL\nint(3)\nint(4)\nN::__construct(): Argument #1 ($v) must be of type ?int, string given, called in F on line 7\nU::__construct(): Argument #1 ($v) must be of type string|int, array given, called in F on line 8\n"
    );
}

/// `new static` binds for the class it selects at run time; `new self` / `new parent` bind the named class even when a subclass declares its own constructor.
#[test]
fn test_new_static_self_and_parent_bind_scalar_arguments_per_class() {
    let out = compile_and_run(
        r##"<?php
class A {
    function __construct(public int $n) {}
    static function make(mixed $x) { return new static($x); }
    static function mk3(mixed $x) { return new self($x); }
}
class B2 extends A {
    function __construct(public int $n) { echo "B2\n"; }
    static function mk4(mixed $x) { return new parent($x); }
}
$v = ["5", 6, 7.0, "8", "q", []];
var_dump(A::make($v[0])->n, B2::make($v[1])->n, A::mk3($v[2])->n, B2::mk4($v[3])->n);
try { A::make($v[4]); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
try { B2::make($v[4]); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
try { A::mk3($v[5]); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
"##,
    );
    assert_eq!(
        out,
        "B2\nint(5)\nint(6)\nint(7)\nint(8)\nA::__construct(): Argument #1 ($n) must be of type int, string given, called in F on line 4\nB2::__construct(): Argument #1 ($n) must be of type int, string given, called in F on line 4\nA::__construct(): Argument #1 ($n) must be of type int, array given, called in F on line 5\n"
    );
}

/// A class inheriting its constructor reports the declaring class; a subclass constructor with a wider parameter binds with its own signature.
#[test]
fn test_dynamic_new_binds_inherited_and_overriding_constructors() {
    let out = compile_and_run(
        r##"<?php
class P { function __construct(public int $n) {} }
class Q extends P { function __construct(public string|int $s) { parent::__construct(5); } }
class R extends P {}
foreach (['P', 'Q', 'R'] as $c) {
    $o = new $c("7");
    echo get_class($o), " ", $o->n, $o instanceof Q ? " " . var_export($o->s, true) : "", "\n";
    try { new $c([]); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
}
"##,
    );
    assert_eq!(
        out,
        "P 7\nP::__construct(): Argument #1 ($n) must be of type int, array given, called in F on line 8\nQ 5 '7'\nQ::__construct(): Argument #1 ($s) must be of type string|int, array given, called in F on line 8\nR 7\nP::__construct(): Argument #1 ($n) must be of type int, array given, called in F on line 8\n"
    );
}

/// Arguments are evaluated once, in source order, before any binding throws; a `Stringable` binds to `string` and a throwing `__toString()` propagates.
#[test]
fn test_dynamic_new_evaluates_arguments_once_before_binding() {
    let out = compile_and_run(
        r##"<?php
class P { function __construct(public int $a, public string $b) { echo "ctor\n"; } }
class S { function __toString(): string { return "str"; } }
class Bad { function __toString(): string { throw new Exception("boom"); } }
class T { function __construct(public string $s) {} }
function arg($v) { echo "arg $v\n"; return $v; }
$p = 'P'; $t = 'T';
$o = new $p(arg("1"), arg(2));
var_dump($o->a, $o->b);
try { new $p(arg("x"), arg(3)); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
$i = 0;
$o = new $p($i++, $i++);
var_dump($o->a, $o->b);
var_dump((new $t(new S))->s);
try { new $t(new Bad); } catch (Exception $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        "arg 1\narg 2\nctor\nint(1)\nstring(1) \"2\"\narg x\narg 3\nP::__construct(): Argument #1 ($a) must be of type int, string given, called in F on line 10\nctor\nint(0)\nstring(1) \"1\"\nstring(3) \"str\"\nException: boom\n"
    );
}

/// Heap debug stays clean when each arm converts, refuses (`TypeError`) or propagates a throwing
/// `__toString()` for refcounted arguments (strings, arrays, objects) staged before the ladder.
#[test]
fn test_dynamic_new_scalar_binding_releases_staged_arguments_on_every_path() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
class P { function __construct(public int $n) {} }
class T { function __construct(public string $s) {} }
class S { function __toString(): string { return str_repeat("s", 2); } }
class Bad { function __toString(): string { throw new Exception("boom"); } }
$vals = ["7", 8, "x", 2.0, [1, 2], new S, new Bad, str_repeat("z", 3), null];
foreach (['P', 'T'] as $c) {
    foreach ($vals as $v) {
        try { $o = new $c($v); echo "ok "; } catch (Throwable $e) { echo get_class($e), " "; }
    }
    try { $o = new $c(str_repeat("q", 2)); echo "ok "; } catch (Throwable $e) { echo get_class($e), " "; }
    try { $o = new $c(new Bad); echo "ok "; } catch (Throwable $e) { echo get_class($e), " "; }
    try { $o = new $c([str_repeat("a", 2)]); echo "ok\n"; } catch (Throwable $e) { echo get_class($e), "\n"; }
}
"##,
    );
    assert!(output.success, "program failed: {}", output.stderr);
    assert_eq!(
        output.stdout,
        "ok ok TypeError ok TypeError TypeError TypeError TypeError TypeError TypeError TypeError TypeError\nok ok ok ok TypeError ok Exception ok TypeError ok Exception TypeError\n"
    );
    assert!(
        output.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected staged dynamic-new arguments to be released, got: {}",
        output.stderr
    );
}

/// A constructor the calling scope may not call is never bound through an arm: a private one
/// from global scope and a protected one from an unrelated class or global scope throw PHP's
/// `Error`, while the declaring class and a subclass construct (and bind) normally.
#[test]
fn test_dynamic_new_scalar_binding_keeps_constructor_visibility() {
    let out = compile_and_run(
        r##"<?php
class S { private function __construct(public int $n) {} static function own(mixed $v) { $c = "S"; return new $c($v); } }
class Base {
    protected function __construct(public int $n) {}
    static function make(mixed $c, mixed $v) { return new $c($v); }
}
class Kid extends Base {
    static function viaKid(mixed $c, mixed $v) { return new $c($v); }
}
class Other { static function viaOther(mixed $c, mixed $v) { return new $c($v); } }
class P { function __construct(public int $n) {} }
$in = ["S", "Base", "5"];
$s = $in[0]; $b = $in[1];
try { new $s("5"); echo "constructed\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump(S::own($in[2])->n);
var_dump(Base::make($b, $in[2])->n, Kid::viaKid($b, $in[2])->n);
try { Other::viaOther($b, $in[2]); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { new $b("8"); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { S::own("x"); } catch (TypeError $e) { echo str_replace(__FILE__, "F", $e->getMessage()), "\n"; }
"##,
    );
    assert_eq!(
        out,
        "Error: Call to private S::__construct() from global scope\nint(5)\nint(5)\nint(5)\nError: Call to protected Base::__construct() from scope Other\nError: Call to protected Base::__construct() from global scope\nS::__construct(): Argument #1 ($n) must be of type int, string given, called in F on line 2\n"
    );
}

/// The constructed object stays rooted while the staged arguments are released, so a staged
/// argument whose destructor throws neither leaks the new object nor the argument cells.
#[test]
fn test_dynamic_new_scalar_binding_roots_the_result_across_a_throwing_argument_destructor() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
class Foo { function __destruct() { throw new Exception("dtor"); } }
class Q { function __construct(public string $n, $o) {} }
$c = "Q";
for ($i = 0; $i < 2; $i++) {
    try { $r = new $c(5, new Foo); echo "ok\n"; } catch (Exception $e) { echo $e->getMessage(), "\n"; }
}
echo isset($r) ? "set" : "unset", "\n";
"##,
    );
    assert!(output.success, "program failed: {}", output.stderr);
    assert_eq!(output.stdout, "dtor\ndtor\nunset\n");
    assert!(
        output.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected the dynamic-new result to be released, got: {}",
        output.stderr
    );
}

/// An `array` argument read from a property is staged in a hidden temporary that keeps its own
/// reference: checking it against the constructor must not release the property's array.
#[test]
fn test_dynamic_new_scalar_binding_keeps_an_array_read_from_a_property() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
final class R {
    public function __construct(public readonly int $a, public readonly array $arr = [], public readonly ?string $s = null) {}
    function with(int $a): static { return new static($a, $this->arr, $this->s); }
}
class H {
    public array $arr = [];
    public ?string $s = "q";
    function go(string $c) { return new $c(3, $this->arr, $this->s); }
}
function run(int $n): void {
    $r = new R($n, [$n, 2], "z");
    for ($i = 0; $i < 3; $i++) { $q = $r->with(10); echo $q->a + count($q->arr), $q->s, " "; }
    unset($q);
    $other = [7, 8, 9];
    echo implode(",", $r->arr), " ", count($other), "\n";
    $h = new H;
    $h->arr = [$n, 5];
    $o = $h->go("R");
    unset($o);
    $other = [4, 5, 6];
    echo implode(",", $h->arr), " ", count($other), "\n";
}
run(1);
"#,
    );
    assert!(output.success, "program failed: {}", output.stderr);
    assert_eq!(output.stdout, "12z 12z 12z 1,2 3\n1,5 3\n");
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// `new static(...)` only constructs the lexical class and its descendants: an unrelated
/// constructor that cannot take the call's arguments (`string` for `?int`) must not be compiled
/// into the dispatch.
#[test]
fn test_static_new_scalar_binding_ignores_unrelated_constructors() {
    let out = compile_and_run(
        r#"<?php
class Tok {
    public function __construct(public int $id, public string $text) {}
    public static function make(mixed $id, mixed $text): static { $t = (string)$text; return new static($id, $t); }
}
class Sub extends Tok {}
class Other { public function __construct(public string $a, public ?int $b = null) {} }
$o = new Other("o", 4);
$t = Tok::make(json_decode("5"), json_decode("\"x\""));
echo get_class($t), $t->id, $t->text, $o->b, " ";
$s = Sub::make(json_decode("6"), json_decode("\"y\""));
echo get_class($s), $s->id, $s->text, "\n";
"#,
    );
    assert_eq!(out, "Tok5x4 Sub6y\n");
}

/// A named argument keeps its name when `new static(...)` reaches a constructor the checked
/// branches leave out, such as a variadic one.
#[test]
fn test_static_new_scalar_binding_keeps_names_for_a_variadic_constructor() {
    let out = compile_and_run(
        r#"<?php
class A {
    public $r;
    function __construct(public int $id, string $text = "x") { $this->r = $text; }
    static function make(mixed $v) { return new static($v, text: "y"); }
}
class B extends A { function __construct(int $id, ...$rest) { $this->id = $id; $this->r = $rest; } }
class C extends A { function __construct(int $id, string $other = "o", string $text = "z") { $this->id = $id; $this->r = "$other/$text"; } }
echo A::make(7)->r, " ", json_encode(B::make(7)->r), " ", C::make(7)->r, "\n";
"#,
    );
    assert_eq!(out, "y {\"text\":\"y\"} o/y\n");
}

/// Staged arguments are released in parameter order, as PHP does: after the construction, while
/// unwinding from the constructor, and when the destructor of an earlier one throws.
#[test]
fn test_dynamic_new_scalar_binding_releases_its_arguments_in_parameter_order() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class D {
    function __construct(public string $n, public bool $t = false) {}
    function __destruct() { echo "~{$this->n} "; if ($this->t) throw new Exception("d{$this->n}"); }
}
class Q { function __construct(public int $n, $a, $b) {} }
class R { function __construct(public int $n, $a, $b) { throw new Exception("r"); } }
function f(string $c, bool $t) { try { $q = new $c("5", new D("A", $t), new D("B")); echo $q->n, " "; } catch (Exception $e) { echo $e->getMessage(), " "; } echo "after\n"; }
function n(string $c, bool $t) { try { $q = new $c(b: new D("B"), a: new D("A", $t), n: "5"); echo $q->n, " "; } catch (Exception $e) { echo $e->getMessage(), " "; } echo "after\n"; }
function r(string $c) { try { new $c("5", new D("A"), new D("B")); } catch (Exception) { echo "r "; } echo "after\n"; }
f("Q", false); f("Q", true); n("Q", false); n("Q", true); r("R");
"#,
    );
    assert!(output.success, "{}", output.stderr);
    let (plain, throwing) = ("~A ~B 5 after\n", "~A ~B dA after\n");
    assert_eq!(output.stdout, [plain, throwing, plain, throwing, "~A ~B r after\n"].concat());
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}
