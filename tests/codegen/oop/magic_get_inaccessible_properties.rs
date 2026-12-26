//! Purpose:
//! Regressions for reading a private or protected property from outside its class through `__get()`.
//!
//! Called from:
//! - The OOP codegen integration test binary.
//!
//! Key details:
//! - The read takes the getter's type and ownership, never the property slot's.
//! - Expected output matches PHP, and every runtime fixture must leave a clean debug heap.
//! - The emitter test covers all five supported targets, including those the host cannot run.

use super::*;

/// Runs a fixture under heap debugging and checks its output, exit status and leak summary.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The reported program: a `mixed` getter over an `int` slot printed a heap address.
#[test]
fn test_magic_get_private_int_with_mixed_getter() {
    assert_clean_output(
        r#"<?php
class C { private $count = 3; function __get(string $name): mixed { return $this->count; } }
function run() { $c = new C(); $i = $c->count; echo $i; } run();
"#,
        "3",
    );
}

/// Int, string, float and null slots of both visibilities, with declared and undeclared getter
/// returns, read from a function, an unrelated method and top-level code.
#[test]
fn test_magic_get_inaccessible_scalars_in_every_scope() {
    assert_clean_output(
        r#"<?php
class PrivateDeclared {
    private $i = 3; private $s = "x"; private $f = 1.5; private $n = null;
    function __get(string $k): mixed {
        return match ($k) { "i" => $this->i, "s" => $this->s, "f" => $this->f, "n" => $this->n };
    }
}
class PrivateUndeclared {
    private $i = 3; private $s = "x"; private $f = 1.5; private $n = null;
    function __get($k) {
        if ($k === "i") { return $this->i; }
        if ($k === "s") { return $this->s; }
        if ($k === "f") { return $this->f; }
        return $this->n;
    }
}
class ProtectedDeclared {
    protected $i = 3; protected $s = "x"; protected $f = 1.5; protected $n = null;
    function __get(string $k): mixed {
        return match ($k) { "i" => $this->i, "s" => $this->s, "f" => $this->f, "n" => $this->n };
    }
}
class ProtectedUndeclared {
    protected $i = 3; protected $s = "x"; protected $f = 1.5; protected $n = null;
    function __get($k) {
        if ($k === "i") { return $this->i; }
        if ($k === "s") { return $this->s; }
        if ($k === "f") { return $this->f; }
        return $this->n;
    }
}
function fromFunction() {
    $a = new PrivateDeclared(); echo json_encode([$a->i, $a->s, $a->f, $a->n]);
    $b = new PrivateUndeclared(); echo json_encode([$b->i, $b->s, $b->f, $b->n]);
    $c = new ProtectedDeclared(); echo json_encode([$c->i, $c->s, $c->f, $c->n]);
    $d = new ProtectedUndeclared(); echo json_encode([$d->i, $d->s, $d->f, $d->n]);
    $s = $b->s; $i = $d->i; echo $s . "y", $i + 1, "\n";
}
class Reader {
    function run(PrivateDeclared $a, PrivateUndeclared $b, ProtectedDeclared $c, ProtectedUndeclared $d) {
        var_dump($a->i, $a->s, $a->f, $a->n);
        var_dump($b->i, $b->s, $b->f, $b->n);
        var_dump($c->i, $c->s, $c->f, $c->n);
        var_dump($d->i, $d->s, $d->f, $d->n);
    }
}
fromFunction();
(new Reader())->run(new PrivateDeclared(), new PrivateUndeclared(), new ProtectedDeclared(), new ProtectedUndeclared());
$a = new PrivateDeclared(); var_dump($a->i, $a->s, $a->f, $a->n);
$b = new PrivateUndeclared(); var_dump($b->i, $b->s, $b->f, $b->n);
$c = new ProtectedDeclared(); var_dump($c->i, $c->s, $c->f, $c->n);
$d = new ProtectedUndeclared(); var_dump($d->i, $d->s, $d->f, $d->n);
"#,
        &format!(
            "{}xy4\n{}",
            "[3,\"x\",1.5,null]".repeat(4),
            "int(3)\nstring(1) \"x\"\nfloat(1.5)\nNULL\n".repeat(8),
        ),
    );
}

/// The same reads behave identically without EIR optimization.
#[test]
fn test_magic_get_inaccessible_scalars_no_ir_opt() {
    without_ir_opt(test_magic_get_inaccessible_scalars_in_every_scope);
}

/// A concrete declared getter type wins over a different slot type, and each fresh string, array
/// and object the getter returns is released exactly once.
#[test]
fn test_magic_get_inaccessible_concrete_getter_types_and_owners() {
    assert_clean_output(
        r#"<?php
class Box { public $v = "boxed"; function hi() { return "hi"; } }
class AsInt { private string $p = "a"; function __get(string $n): int { return 4; } }
class AsString { protected int $p = 3; function __get(string $n): string { return "s" . $this->p; } }
class AsFloat { private string $p = "a"; function __get(string $n): float { return 2.5; } }
class AsNullable { private ?int $p = null; function __get(string $n): ?int { return $this->p; } }
class AsArray { private $p = 1; function __get(string $n): array { return [1, "two", $n]; } }
class AsObject { private $p = 1; function __get(string $n): Box { return new Box(); } }
class OnlyNull { private int $p = 5; function __get($n) { echo "[get]"; return null; } }
class NotReady { private int $p; function __get(string $n): mixed { return "lazy"; } }
class ByRef { private $p = "ref"; function &__get($n) { return $this->p; } }
function run() {
    $s = new AsString(); $t = new NotReady(); $o = new AsObject(); $a = new AsArray(); $r = new ByRef();
    var_dump((new AsInt())->p, $s->p, (new AsFloat())->p, (new AsNullable())->p, (new OnlyNull())->p, $t->p);
    $x = $s->p; $x .= "!"; echo $x, " [$s->p] ", $s->{'p'}, "\n";
    foreach ($a->p as $k => $v) { echo "$k=$v,"; }
    echo $a->p[1], " ", $o->p->v, " ", $o->p->hi(), " ", $r->p, "\n";
    echo json_encode([$s->p, $t->p]), json_encode(["k" => $s->p]), true ? $s->p : "no", "\n";
    $arrow = fn() => $s->p;
    $closure = function (AsString $q) { return $q->p; };
    echo $arrow(), $closure($s), "\n";
    $list = [new AsString()];
    echo $list[0]->p, $list[0]->p . "x", "\n";
}
run();
"#,
        "[get]int(4)\nstring(2) \"s3\"\nfloat(2.5)\nNULL\nNULL\nstring(4) \"lazy\"\n\
s3! [s3] s3\n0=1,1=two,2=p,two boxed hi ref\n[\"s3\",\"lazy\"]{\"k\":\"s3\"}s3\ns3s3\ns3s3x\n",
    );
}

/// Scopes that can access the property still read the slot, and a subclass that redeclares it
/// `public` answers from its own slot through a base-typed, nullable or boxed receiver.
#[test]
fn test_magic_get_leaves_visible_properties_and_subclass_slots_alone() {
    assert_clean_output(
        r#"<?php
class P {
    protected $x = 1; private $y = 2; public $z = "pub-z";
    function __get(string $n): int { return 40; }
    function own(P $o) { return $o->x + $o->y; }
}
class Redeclared extends P { public $x = "slot"; }
class Child extends P { function peek(P $o) { var_dump($o->x, $o->y, $o->z); } }
class G1 { protected $x = 1; function __get($n) { return 10; } }
class G2 extends G1 { function __get($n) { return "ten"; } }
function known(P $p) { var_dump($p->x, $p->y, $p->z); }
function nullable(?P $p) { var_dump($p->x); }
function union(P|false $p) { if ($p) { var_dump($p->x); } }
function boxed(mixed $p) { var_dump($p->x, $p->x ?? "d"); }
function getter(G1 $g) { var_dump($g->x); }
known(new P()); known(new Redeclared());
nullable(new P()); nullable(new Redeclared());
union(new P()); union(new Redeclared());
boxed(new P()); boxed(new Redeclared());
(new Child())->peek(new P()); echo (new P())->own(new P()), "\n";
getter(new G1()); getter(new G2());
"#,
        "int(40)\nint(40)\nstring(5) \"pub-z\"\nstring(4) \"slot\"\nint(40)\nstring(5) \"pub-z\"\n\
int(40)\nstring(4) \"slot\"\nint(40)\nstring(4) \"slot\"\n\
int(40)\nint(40)\nstring(4) \"slot\"\nstring(4) \"slot\"\n\
int(1)\nint(40)\nstring(5) \"pub-z\"\n3\nint(10)\nstring(3) \"ten\"\n",
    );
}

/// A subclass that inherits the getter answers an ancestor's private name from `__get()` too,
/// while one that stored a dynamic property of that name answers the stored value.
#[test]
fn test_magic_get_private_property_with_subclasses() {
    assert_clean_output(
        r#"<?php
class Base { private $p = 3; function __get(string $n): string { return "s" . $this->p; } }
class Plain extends Base {}
class Open { private $p = 3; function __get(string $n): string { return "o" . $this->p; } }
#[AllowDynamicProperties]
class Stored extends Open {}
function base(Base $b): string { return $b->p; }
function open(Open $o) { var_dump($o->p); }
echo base(new Base()), base(new Plain()), "\n";
$s = new Stored(); open(new Open()); open($s); $s->p = 7; open($s);
"#,
        "s3s3\nstring(2) \"o3\"\nstring(2) \"o3\"\nint(7)\n",
    );
}

/// `??`, `isset()`, `empty()` and `?->` keep PHP's accessor order and stay silent on null.
#[test]
fn test_magic_get_inaccessible_probes_and_null_receivers() {
    assert_clean_output(
        r#"<?php
class Yes { private int $p = 9; function __isset($n) { echo "[isset]"; return true; } function __get($n) { echo "[get]"; return "v"; } }
class No { private int $p = 9; function __isset($n) { echo "[isset]"; return false; } function __get($n): int { echo "[get]"; return 4; } }
class GetOnly { private int $p = 9; function __get($n): int { echo "[get]"; return 4; } }
class Thrower { private $p = 1; function __get($n) { throw new Exception("no $n"); } }
function coalesce(?GetOnly $g) { echo $g->p ?? "d", $g?->p ?? "n", "\n"; }
function thrown(?Thrower $t) { try { echo $t->p; } catch (Exception $e) { echo $e->getMessage(), "\n"; } }
function run() {
    $y = new Yes(); $n = new No(); $g = new GetOnly();
    echo $y->p ?? "d", $n->p ?? "d", $g->p ?? "d", "\n";
    echo json_encode([isset($y->p), isset($n->p), isset($g->p)]), "\n";
    echo json_encode([empty($y->p), empty($n->p), empty($g->p)]), "\n";
    coalesce($g); coalesce(null); thrown(new Thrower());
    $list = [$g]; echo $list[0]->p ?? "d", $list[5]->p ?? "missing", "\n";
}
run();
"#,
        "[isset][get]v[isset]d[get]4\n[isset][isset][true,false,false]\n\
[isset][get][isset][false,true,true]\n[get]4[get]4\ndn\nno p\n[get]4missing\n",
    );
}

/// A plain read through a null receiver still warns and answers null.
#[test]
fn test_magic_get_inaccessible_read_on_null_warns() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P { private $x = 1; function __get(string $n): int { return 40; } }
function read(?P $p) { var_dump($p->x); }
read(null);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert!(out.stderr.contains("Attempt to read property \"x\" on null"), "{}", out.stderr);
    assert_eq!(out.stdout, "NULL\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every supported target calls the getter for direct, nullable and boxed receivers.
#[test]
fn test_magic_get_inaccessible_supported_target_assembly() {
    let dir = make_cli_test_dir("elephc_magic_get_inaccessible");
    let source = dir.join("main.php");
    fs::write(&source, r#"<?php
final class Guarded { private $p = 3; public function __get(string $n): string { return "v" . $this->p; } }
function read_direct(Guarded $g): string { return $g->p; }
function read_nullable(?Guarded $g): mixed { return $g->p; }
function read_boxed(mixed $g): mixed { return $g->p; }
echo read_direct(new Guarded()), read_nullable(new Guarded()), read_boxed(new Guarded());
"#).unwrap();
    let getter = elephc::names::method_symbol("Guarded", "__get");
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let output = elephc_cli_command(&dir)
            .args(["--ir-opt=off", "--emit-asm", "--emit", "staticlib", "--target", target])
            .arg(&source).output().unwrap();
        assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
        let assembly = fs::read_to_string(dir.join("main.s")).unwrap();
        let call = if target == "linux-x86_64" { "call" } else { "bl" };
        let getter_call = format!("{call} {getter}");
        let direct = super::final_class_dispatch::function_body(&assembly, "read_direct");
        assert!(direct.contains(&getter_call), "{target}: {direct}");
        // Boxed receivers share one outlined read, the only other caller of the getter.
        for function in ["read_nullable", "read_boxed"] {
            let body = super::final_class_dispatch::function_body(&assembly, function);
            assert!(body.contains(&format!("{call} _eir_shared_literal_property_read_")),
                "{target} {function}: {body}");
        }
        assert!(assembly.matches(&getter_call).count() >= 2, "{target}: boxed read skips __get");
    }
}
