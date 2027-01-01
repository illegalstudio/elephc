//! Purpose:
//! End-to-end tests for user classes that extend the runtime-backed SPL containers
//! `SplDoublyLinkedList`, `SplQueue`, `SplStack` and `SplFixedArray`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the SPL test module.
//!
//! Key details:
//! - Every fixture runs under heap debug and must end with a clean leak summary.
//! - Expected output was taken from PHP 8.3.

use crate::support::compile_and_run_with_heap_debug;

/// Runs one fixture, compares its stdout, and requires a clean heap at exit.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies the four containers' plain subclasses own their storage: inherited methods, subscripts
/// and iteration, including the empty-constructor and sized-constructor forms.
#[test]
fn test_spl_container_subclass_lists_inherit_native_storage() {
    assert_clean_output(
        r##"<?php
class LL extends SplDoublyLinkedList {}
class Q extends SplQueue {}
class S extends SplStack {}
class F extends SplFixedArray {}
function fill(SplDoublyLinkedList $l, string $x): void {
    $l[] = 3; $l->push($x . "a"); $l->unshift("first"); $l->add(1, [1, 2]); $l[1] = "set";
    echo get_class($l), count($l), $l->count(), $l->getIteratorMode(), $l->top(), $l->bottom(), "|";
    foreach ($l as $k => $v) { echo $k, "=", is_array($v) ? count($v) : $v, ","; }
    unset($l[0]);
    echo $l->pop(), $l->shift(), count($l), $l->isEmpty() ? "e" : "n", "\n";
}
foreach ([new LL, new Q, new S] as $list) { fill($list, "x" . $argc); }
$q = new Q; $q->enqueue("a" . $argc); $q->enqueue("b"); echo $q->dequeue(), count($q), "\n";
$f = new F(2); $f[0] = 1; var_dump($f[0], $f[1], isset($f[0]), isset($f[1]), isset($f[5]));
$f->setSize(3); $f[2] = "tail" . $argc; echo $f->getSize(), count($f), json_encode($f), json_encode($f->toArray()), "\n";
foreach ($f as $k => $v) { echo $k, "=", $v ?? "null", ","; }
echo count(new F), get_class(F::fromArray([1, 2])), "\n";
try { new F(-1); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { $f[9] = 1; } catch (RuntimeException $e) { echo $e->getMessage(), "\n"; }
try { $f[] = 1; } catch (Error $e) { echo $e->getMessage(), "\n"; }
"##,
        r##"LL440x1afirst|0=first,1=set,2=3,3=x1a,x1aset1n
Q444x1afirst|0=first,1=set,2=3,3=x1a,x1aset1n
S446x1afirst|3=x1a,2=set,1=2,0=first,setfirst1n
a11
int(1)
NULL
bool(true)
bool(false)
bool(false)
33[1,null,"tail1"][1,null,"tail1"]
0=1,1=null,2=tail1,0SplFixedArray
SplFixedArray::__construct(): Argument #1 ($size) must be greater than or equal to 0
Index invalid or out of range
[] operator not supported for SplFixedArray
"##,
    );
}

/// Verifies `parent::__construct()` sizes the storage, a second call keeps it, and a subclass that
/// never calls it starts empty.
#[test]
fn test_spl_container_subclass_fixed_array_parent_constructor() {
    assert_clean_output(
        r##"<?php
class F extends SplFixedArray { function __construct() { parent::__construct(2); parent::__construct(5); } }
class N extends SplFixedArray { public int $made = 0; function __construct() { $this->made = 1; } }
function f(SplFixedArray $l): void { $l[0] = 3; echo count($l), $l[0], "\n"; }
f(new F);
$n = new N; echo count($n), $n->made; $n->setSize(2); $n[1] = "late" . $argc; echo count($n), $n[1], "\n";
"##,
        r##"23
012late1
"##,
    );
}

/// Verifies own properties of every visibility sit next to the storage without overlapping it,
/// through a second inheritance level.
#[test]
fn test_spl_container_subclass_own_properties() {
    assert_clean_output(
        r##"<?php
class Q extends SplQueue {
    public string $name = "q"; protected array $log = []; private ?int $last = null;
    public function enqueue(mixed $value): void { $this->log[] = "e" . $value; $this->last = count($this); parent::enqueue($value); }
    public function report(): string { return implode(",", $this->log) . ":" . $this->last . ":" . $this->name; }
    public static function of(mixed ...$items): static { $q = new static; foreach ($items as $i) { $q->enqueue($i); } return $q; }
}
final class Q2 extends Q { public array $extra = ["k" => 1]; public float $f = 1.5; }
class F extends SplFixedArray { public array $tags = ["t"]; protected int $hits = 0; function hit(): int { return ++$this->hits + count($this); } }
$q = Q2::of("a" . $argc, 2); $q->name = "renamed" . $argc; $q->extra["z"] = $q->name;
echo $q->report(), count($q), json_encode($q->extra), $q->f, "\n";
foreach ($q as $k => $v) { echo $k, $v, ","; }
$f = new F(2); $f->tags[] = "u" . $argc; $f[1] = $f->tags; echo $f->hit(), $f->hit(), json_encode($f[1]), "\n";
echo json_encode(get_object_vars($q)), var_export(property_exists($q, "__elephc_spl_storage"), true), "\n";
"##,
        r##"ea1,e2:1:renamed12{"k":1,"z":"renamed1"}1.5
0a1,12,34["t","u1"]
{"name":"renamed1","extra":{"k":1,"z":"renamed1"},"f":1.5}false
"##,
    );
}

/// Verifies overrides run through a container-typed receiver for subscripts, `count()`, method
/// calls and `foreach`, and that `parent::` calls reach the native body.
#[test]
fn test_spl_container_subclass_overridden_methods_dispatch() {
    assert_clean_output(
        r##"<?php
class LL extends SplDoublyLinkedList {
    function offsetSet($i, $v): void { echo "[s", var_export($i, true), "]"; parent::offsetSet($i, $v); }
    function offsetGet($i): mixed { echo "[g]"; return parent::offsetGet($i); }
    function offsetExists($i): bool { echo "[e]"; return parent::offsetExists($i); }
    function offsetUnset($i): void { echo "[u]"; parent::offsetUnset($i); }
    function push($v): void { echo "[p]"; parent::push($v); }
    function current(): mixed { return "c" . parent::current(); }
    function key(): int { return 10 + parent::key(); }
    function rewind(): void { echo "[r]"; parent::rewind(); }
    function count(): int { return 42; }
    function top(): mixed { return "T" . parent::top(); }
}
function go(SplDoublyLinkedList $l): void {
    $l[] = "x"; $l->push("y"); $l[1] = "z";
    foreach ($l as $k => $v) { echo $k, "=>", $v, ","; }
    echo count($l), $l->count(), $l[1], $l->top();
    var_dump(isset($l[0]), isset($l[7]), empty($l[0]));
    unset($l[0]); echo $l[0], "\n";
}
go(new LL); go(new SplDoublyLinkedList); go(new SplQueue); go(new SplStack);
function untyped($l) { $l[] = "x"; $l->push("y"); echo count($l), $l[1], $l->top(); foreach ($l as $k => $v) { echo $k, "=>", $v, ","; } echo "\n"; }
untyped(new LL); untyped(new SplQueue);
class F extends SplFixedArray {
    function offsetSet($i, $v): void { echo "[s", var_export($i, true), "]"; parent::offsetSet($i, $v); }
    function offsetGet($i): mixed { echo "[g]"; return parent::offsetGet($i); }
    function count(): int { return 99; }
    function toArray(): array { return ["own"]; }
    function jsonSerialize(): array { return ["j" => 1]; }
}
function fx(SplFixedArray $f): void {
    $f[0] = 1; $f[1] = "b"; foreach ($f as $k => $v) { echo $k, "=>", $v, ","; }
    echo count($f), $f->getSize(), $f[1], json_encode($f->toArray()), json_encode($f), "\n";
    try { $f[] = 3; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } catch (Error $e) { echo "error\n"; }
}
fx(new F(2));
class It extends SplFixedArray { function getIterator(): Iterator { return new ArrayIterator([7, 8]); } }
function each(SplFixedArray $f): void { foreach ($f as $v) { echo $v ?? "null", ","; } echo "\n"; }
each(new It(1)); each(new SplFixedArray(1));
"##,
        r##"[sNULL][p][s1][r]10=>cx,11=>cz,4242[g]zTz[e][e][e][g]bool(true)
bool(false)
bool(false)
[u][g]z
0=>x,1=>z,22zzbool(true)
bool(false)
bool(false)
z
0=>x,1=>z,22zzbool(true)
bool(false)
bool(false)
z
1=>y,0=>z,22zybool(true)
bool(false)
bool(false)
z
[sNULL][p]42[g]yTy[r]10=>cx,11=>cy,
2yy0=>x,1=>y,
[s0][s1]0=>1,1=>b,992[g]b["own"]{"j":1}
[sNULL]Cannot access offset of type null on SplFixedArray
7,8,
null,
"##,
    );
}

/// Verifies a clone owns its elements and properties, rewinds a list, and runs `__clone()`.
#[test]
fn test_spl_container_subclass_clone_separates_storage() {
    assert_clean_output(
        r##"<?php
class S extends SplStack { public $tag = "x"; public array $a = [1]; }
class C extends SplQueue { public int $n = 0; function __clone(): void { $this->n++; $this->enqueue("cloned"); } }
class F extends SplFixedArray { public $tag = "x"; }
$s = new S; $s->push([1]); $s->push("z" . $argc); $s[] = 5;
$c = clone $s; $c->pop(); $c->tag = "y"; $c->a[] = 2;
echo count($s), count($c), $s->tag, $c->tag, count($s->a), count($c->a), $s->top(), $c->top(), $c->getIteratorMode(), "\n";
$s->rewind(); $s->next(); $d = clone $s; echo $s->key(), $d->key(), $d->current()[0], "\n";
$q = new C; $q[] = 1; $r = clone $q; echo count($q), count($r), $q->n, $r->n, $r->top(), "\n";
$f = new F(2); $f[0] = [1]; $f[1] = "s" . $argc; $g = clone $f; $g[0] = 5; $g->setSize(1); $g->tag = "y";
echo json_encode($f->toArray()), json_encode($g->toArray()), $f->tag, $g->tag, "\n";
$b = new SplDoublyLinkedList; $b[] = 1; $e = clone $b; $e[] = 2; $x = new SplFixedArray(1); $y = clone $x; $y[0] = 1;
echo count($b), count($e), var_export($x[0], true), $y[0], "\n";
function dup(object $o): object { return clone $o; }
$m = dup($s); $m->pop(); echo count($s), count($m), get_class($m), "\n";
"##,
        r##"32xy125z16
101
1201cloned
[[1],"s1"][5]xy
12NULL1
32S
"##,
    );
}

/// Verifies class-string and reflection construction give subclasses and the containers their storage
/// and list mode.
#[test]
fn test_spl_container_subclass_dynamic_new() {
    assert_clean_output(
        r##"<?php
class G extends SplFixedArray { public $n = "x"; }
class S extends SplStack { public $n = "s"; }
foreach (["G", "S", "SplStack", "SplQueue", "SplDoublyLinkedList", "SplFixedArray"] as $class) {
    $o = new $class;
    echo get_class($o), count($o), $o instanceof SplDoublyLinkedList ? $o->getIteratorMode() : "-", "\n";
}
$class = $argc > 0 ? "G" : "S"; $o = new $class(3); $o[2] = "v"; echo count($o), $o[2], $o->n, "\n";
$r = (new ReflectionClass("G"))->newInstance(2); echo count($r);
$r = (new ReflectionClass("G"))->newInstanceWithoutConstructor(); echo count($r), "\n";
"##,
        r##"G0-
S06
SplStack06
SplQueue04
SplDoublyLinkedList00
SplFixedArray0-
3vx
20
"##,
    );
}

/// Verifies destructors still see the elements, and cycles through elements and own properties are
/// collected.
#[test]
fn test_spl_container_subclass_destruction_and_cycles() {
    assert_clean_output(
        r##"<?php
class D extends SplStack { public function __destruct() { echo "destroyed", count($this), "\n"; } }
$a = new D; $a[] = [1, "s" . $argc]; $b = clone $a; $b[] = 1; unset($a); unset($b);
class I extends SplQueue { public ?I $self = null; public array $refs = []; }
class F extends SplFixedArray { public ?F $self = null; }
for ($i = 0; $i < 3; $i++) {
    $q = new I; $q->self = $q; $q->enqueue($q); $q->enqueue("p" . $i); $q->refs[] = $q; unset($q);
    $f = new F(2); $f->self = $f; $f[1] = $f; $f[0] = "p" . $i; unset($f);
}
gc_collect_cycles(); echo "done\n";
"##,
        r##"destroyed1
destroyed2
done
"##,
    );
}

/// Verifies reflection does not list the inherited compiler storage slots.
///
/// Only stdout is compared: `ReflectionClass::getProperties()` keeps its member list alive to exit.
#[test]
fn test_spl_container_subclass_reflection_hides_storage() {
    let out = crate::support::compile_and_run(
        r#"<?php
class R extends SplStack { public $n = "x"; protected $p = [1]; }
class RF extends SplFixedArray { public $n = "x"; }
foreach ((new ReflectionClass("R"))->getProperties() as $p) { echo $p->getName(), ","; }
foreach ((new ReflectionClass("RF"))->getProperties() as $p) { echo $p->getName(), ","; }
"#,
    );
    assert_eq!(out, "n,p,n,");
}

/// Verifies eval code can use compiled container subclasses and declare its own.
#[test]
fn test_spl_container_subclass_in_opaque_eval() {
    assert_clean_output(
        r##"<?php
class F extends SplFixedArray { public $n='f'; } class S extends SplStack { public $n='s'; function push($v):void{ parent::push("<$v>"); } }
$f=new F(2); $s=new S; $s->push(1);
$code = $argc > 0 ? '$g=new F(3); $g[1]="a"; echo count($g),$g[1],$g->n,$g->getSize(),"\n"; $f->offsetSet(0,"q"); echo $f[0],"\n"; $s->push(2); echo $s->pop(),count($s),$s->n,"\n"; $c=clone $s; $c->push(9); echo count($s),count($c),"\n"; $h=clone $g; $h[1]="b"; echo $g[1],$h[1],"\n";
class ES extends SplQueue { public $z=4; function enqueue($v):void{ parent::enqueue($v.$v);} } $e=new ES; $e->enqueue("k"); $e[]=1; echo count($e),$e[0],$e->z,"\n"; foreach($e as $k=>$v) echo "$k=>$v\n";
class EF extends SplFixedArray { public $z=5; function __construct(){ parent::__construct(2);} } $e=new EF; $e[1]="w"; echo count($e),$e[1],$e->z,"\n"; foreach($e as $k=>$v) echo $k,"=>",$v ?? "null","\n"; $e2=clone $e; $e2[1]="v"; echo $e[1],$e2[1],"\n"; $q=new SplFixedArray(2); echo count($q),"\n"; $q=new SplStack; $q[]=1; $q[]=2; foreach($q as $v) echo $v; echo "\n"; $n="S"; $w=new $n; echo count($w),$w->getIteratorMode(),"\n";' : '';
eval($code);
"##,
        r##"3af3
q
<2>1s
12
ab
2kk4
0=>kk
1=>1
2w5
0=>null
1=>w
wv
2
21
06
"##,
    );
}

/// Verifies `[]` on a fixed array raises PHP's error unless the object's own class overrides `offsetSet()`.
#[test]
fn test_spl_container_subclass_append_error_follows_the_object() {
    assert_clean_output(
        r##"<?php
class F extends SplFixedArray { public function offsetSet($i, $v): void { echo "set:", $i ?? "null", "\n"; } }
class P extends SplFixedArray { public $n = 1; }
class L extends SplStack { public string $__elephc_spl_mode = "m"; }
function add(ArrayAccess $a) { try { $a[] = [3]; echo count($a), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
function nul(SplFixedArray $a) { try { $a[null] = [3]; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
add(new SplFixedArray(2)); add(new P(1)); add(new F(2)); add(new SplQueue); add(new L); add(new ArrayObject([]));
nul(new F(2)); nul(new P(2));
function js(SplFixedArray $a) { return json_encode($a->jsonSerialize()); }
class J extends SplFixedArray { public function jsonSerialize(): array { return ["j" => parent::jsonSerialize()]; } }
$j = new J(1); $j[0] = "x"; echo js($j), js(new P(2)), js(new SplFixedArray(1)), json_encode($j), "\n";
$l = new L; $l[] = 1; $l[] = 2; echo $l->__elephc_spl_mode, $l->pop(), "\n";
"##,
        r##"Error: [] operator not supported for SplFixedArray
Error: [] operator not supported for SplFixedArray
set:null
2
1
1
1
set:null
TypeError: Cannot access offset of type null on SplFixedArray
{"j":["x"]}[null,null][null]{"j":["x"]}
m2
"##,
    );
}

/// Verifies a direct `jsonSerialize()` call reads the inherited result, and overrides still run.
#[test]
fn test_spl_container_subclass_inherited_json_serialize() {
    assert_clean_output(
        r##"<?php
class F extends SplFixedArray {}
class G extends F { public $z=1; }
class O extends SplFixedArray { public function jsonSerialize(): array { return ["o"=>count($this)]; } }
$f = new F(2); $f[0] = 7; $a = $f->jsonSerialize(); echo count($a), $a[0], json_encode($a), "\n";
foreach ($f->jsonSerialize() as $k => $v) { echo $k, "=", $v ?? "null", ","; }
$g = new G(1); $g[0]="s"; $b=$g->jsonSerialize(); echo $b[0], json_encode($g), "\n";
$o = new O(3); $r=$o->jsonSerialize(); echo $r["o"], json_encode($o), "\n";
"##,
        r##"27[7,null]
0=7,1=null,s["s"]
3{"o":3}
"##,
    );
}

/// Verifies user properties named like the compiler's storage slots keep their declared types.
#[test]
fn test_spl_container_subclass_same_named_user_property() {
    assert_clean_output(
        r##"<?php
class C { public string $__elephc_spl_index = ''; public string $__elephc_spl_storage = 'q'; }
$c = new C; $c->__elephc_spl_index = "abc"; echo $c->__elephc_spl_index, $c->__elephc_spl_storage, "\n";
"##,
        r##"abcq
"##,
    );
}

/// Verifies a container subclass may declare a property named like an inherited storage slot.
#[test]
fn test_spl_container_subclass_shadowed_storage_name() {
    assert_clean_output(
        r##"<?php
class C extends SplStack { public string $__elephc_spl_index = 'z'; }
$c = new C; $c->__elephc_spl_index = "abc"; $c[]=1; echo $c->__elephc_spl_index, count($c), "\n";
"##,
        r##"abc1
"##,
    );
}
