//! Purpose:
//! End-to-end tests for by-reference loops in interpreted code over computed places, existing
//! references, objects and unpacked iterators.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - `$argc` keeps the fragments out of the compiler.
//! - Expected texts are PHP's output for the same program.

use crate::support::*;

/// The receiver of a referenced place is computed once, a referenced element stays shared, and
/// `return`, `break 2` and `continue 2` leave a loop over `$GLOBALS`.
#[test]
fn test_eval_reference_loops_evaluate_places_once() {
    let out = compile_and_run(r##"<?php
class H { public array $values = [1, 2]; public int $calls = 0; }
class G { public H $h; function __construct() { $this->h = new H; } function items() { $this->h->calls++; return $this->h; } }
eval($argc > 9 ? '' : <<<'CODE'
$g = new G;
foreach ($g->items()->values as &$v) { $v *= 10; }
unset($v);
$r = &$g->items()->values[0]; $r++;
echo $g->h->calls, " ", implode(",", $g->h->values), "\n";
$name = "values";
foreach ($g->h->$name as &$x) { $x++; } unset($x);
echo $r, " ", implode(",", $g->h->values), "\n";
$a = [1, 2]; $s = &$a[0];
foreach ($a as &$z) { $z += 5; } unset($z);
echo $s, " ", implode(",", $a), "\n";
function f() { foreach ($GLOBALS["items"] as &$v) { if ($v > 1) return "r$v"; $v = 7; } return "end"; }
$GLOBALS["items"] = [1, 2];
echo f(), " ", implode(",", $GLOBALS["items"]), "\n";
for ($i = 0; $i < 2; $i++) { foreach ($GLOBALS["items"] as &$w) { if ($i) break 2; continue 2; } }
echo "i=$i\n";
CODE);
"##);
    assert_eq!(out, "2 11,20\n12 12,21\n6 6,7\nr2 7,2\ni=1\n");
}

/// A by-reference loop over `stdClass` or a compiled object's untyped property writes through
/// inside the body and after the loop.
#[test]
fn test_eval_reference_loops_share_object_properties() {
    let out = compile_and_run(r##"<?php
class P { public $p = 1; public $q = 1; }
$compiled = new P;
eval($argc > 9 ? '' : <<<'CODE'
$o = (object)["p" => 1, "q" => "a"];
foreach ($o as &$v) { $v = 2; echo $o->p; }
$v = 3; echo " ", $o->p, $o->q, "\n";
foreach ($compiled as &$w) { $w = 5; echo $compiled->p, $compiled->q, ";"; }
$w = 9; echo $compiled->p, $compiled->q, "\n";
CODE);
"##);
    assert_eq!(out, "22 23\n51;55;59\n");
}

/// Exceptions thrown while unpacking an iterator or computing a yielded value are caught and
/// leave the program running, however often they repeat.
#[test]
fn test_eval_releases_what_a_throwing_unpack_or_yield_owned() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
function it() { yield str_repeat("v", 1000) => str_repeat("w", 1000); throw new Exception("boom"); }
function bad() { throw new Exception("key"); }
function gen() { for ($i = 0; $i < 2000; $i++) { try { yield str_repeat("k", 1000) => bad(); } catch (Exception $e) {} } yield 1; }
for ($i = 0; $i < 2000; $i++) { try { $a = [...it()]; } catch (Exception $e) {} }
foreach (gen() as $k => $v) echo "$k:$v\n";
echo $e->getMessage(), "\n";
CODE);
"##);
    assert_eq!(out, "0:1\nboom\n");
}

/// A throwing `key()` releases the delegated value, and a generator rejects an unknown argument name.
#[test]
fn test_eval_checks_generator_delegation_and_argument_names() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
class It implements Iterator {
    public function rewind(): void {}
    public function valid(): bool { return true; }
    public function current(): mixed { return str_repeat("v", 100000); }
    public function key(): mixed { throw new Exception("key"); }
    public function next(): void {}
}
function from() { for ($i = 0; $i < 500; $i++) { try { yield from new It(); } catch (Exception $e) {} } yield 1; }
foreach (from() as $v) echo $v, "\n";
function echoing() { while (true) { $x = yield 1; echo "got $x\n"; } }
$g = echoing();
$g->current();
try { $g->send(unknown: 5); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { $g->throw(other: new Exception("x")); } catch (Error $e) { echo $e->getMessage(), "\n"; }
$g->send(value: 7);
CODE);
"##);
    assert_eq!(out, "1\nUnknown named parameter $unknown\nUnknown named parameter $other\ngot 7\n");
}

/// By-reference `foreach` keeps its place when the body removes or replaces elements.
#[test]
fn test_eval_reference_loop_survives_removals() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$a = [1, 2, 3]; foreach ($a as $k => &$v) { echo $v; unset($a[$k]); } echo " ", count($a), "\n"; unset($v);
$a = [1, 2, 3]; foreach ($a as $k => &$v) { echo $v; if ($v == 2) { unset($a[0], $a[1]); } } echo "\n"; unset($v);
$a = [1, 2, 3]; $n = 0; foreach ($a as $k => &$v) { echo $v; if ($k == 1 && $n++ == 0) { unset($a[1]); $a[1] = 7; } } echo "\n"; unset($v);
$a = [1, 2, 3]; $n = 0; foreach ($a as &$v) { echo $v; if ($n++ == 0) { $a = [8, 9]; } } echo "\n"; unset($v);
$a = [1, 2]; foreach ($a as &$v) { echo $v; if ($v < 4) { $a[] = $v + 2; } } echo "\n"; unset($v);
CODE);
"##);
    assert_eq!(out, "123 0\n123\n1237\n189\n12345\n");
}

/// A traversal that throws releases what `iterator_to_array()` had collected.
#[test]
fn test_eval_releases_a_failed_iterator_to_array() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
class It implements Iterator {
    private $n = 0;
    public function rewind(): void { $this->n = 0; }
    public function valid(): bool { return true; }
    public function current(): mixed { return str_repeat("v", 100000); }
    public function key(): mixed { if ($this->n > 2) { throw new Exception("key"); } return $this->n; }
    public function next(): void { $this->n++; }
}
for ($i = 0; $i < 200; $i++) { try { iterator_to_array(new It()); } catch (Exception $e) {} }
echo $e->getMessage(), "\n";
CODE);
"##);
    assert_eq!(out, "key\n");
}

/// A loop over an object reads each property when its turn comes and writes none back stale.
#[test]
fn test_eval_reference_loop_reads_properties_live() {
    let out = compile_and_run(r##"<?php
class Typed { public int $a = 1; public int $b = 2; }
$typed = new Typed();
eval($argc > 9 ? '' : <<<'CODE'
$o = (object) ["a" => 1, "b" => 2];
foreach ($o as $k => &$v) { echo $k, $v, " "; if ($k === "a") { $o->b = 9; $o->c = 3; } }
unset($v);
echo "| ", $o->a, $o->b, $o->c, "\n";
$o = (object) ["a" => 1, "b" => 2, "c" => 3];
foreach ($o as $k => &$v) { echo $k, " "; unset($o->b); }
unset($v);
echo "| ", count(get_object_vars($o)), "\n";
foreach ($typed as $k => &$v) { if ($k === "a") { $typed->a = 7; $typed->b = 8; } else { $v++; } }
unset($v);
echo $typed->a, " ", $typed->b, "\n";
function loop($o) { foreach ($o as &$v) { strlen([]); } }
for ($i = 0; $i < 2000; $i++) { try { loop((object) ["a" => str_repeat("x", 10000)]); } catch (TypeError $e) {} }
echo "done\n";
CODE);
"##);
    assert_eq!(out, "a1 b9 c3 | 193\na c | 2\n7 9\ndone\n");
}

/// Unpacking refuses a key that is neither an integer nor a string, and a generator keeps its file.
#[test]
fn test_eval_checks_unpacked_keys_and_generator_file() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
function floats() { yield 1.5 => "x"; }
try { $a = [...floats()]; } catch (Error $e) { echo $e->getMessage(), "\n"; }
function numeric() { yield "0" => "a"; yield 0 => "b"; yield "5" => "c"; yield "05" => "d"; }
echo json_encode([...numeric()]), "\n";
eval('function boom() { throw new Exception("boom"); yield 1; } $g = boom();');
try { eval('$g->current();'); } catch (Exception $e) { echo basename($e->getFile()), "\n"; }
try { boom()->current(); } catch (Exception $e) { echo basename($e->getFile()), "\n"; }
CODE);
"##);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "Keys must be of type int|string during array unpacking");
    assert_eq!(lines[1], r#"{"0":"a","1":"b","2":"c","05":"d"}"#);
    assert_eq!(lines[2], lines[3], "{out}");
}

/// `unset()` in eval removes a dynamic property rather than emptying it.
#[test]
fn test_eval_unsets_dynamic_properties() {
    let out = compile_and_run(r##"<?php
#[AllowDynamicProperties]
class Bag { public $kept = 1; }
$bag = new Bag();
$bag->extra = str_repeat("x", 3);
eval($argc > 9 ? '' : <<<'CODE'
$o = (object) ["a" => 1, "b" => 2, "c" => 3];
unset($o->b, $o->missing);
echo json_encode($o), " ", property_exists($o, "b") ? "y" : "n", "\n";
$o->b = 4;
echo json_encode($o), "\n";
unset($bag->extra);
echo implode(",", array_keys(get_object_vars($bag))), "\n";
class Own {}
$own = new Own();
@$own->d = 1;
unset($own->d);
echo count(get_object_vars($own)), "\n";
CODE);
echo json_encode($bag), "\n";
"##);
    assert_eq!(out, "{\"a\":1,\"c\":3} n\n{\"a\":1,\"c\":3,\"b\":4}\nkept\n0\n{\"kept\":1}\n");
}

/// Eval reads the declared properties of a compiled object when it dumps, encodes or walks it.
#[test]
fn test_eval_sees_compiled_object_properties() {
    let out = compile_and_run(r##"<?php
class P { public $a = 1; protected $b = 2; private $c = 3; public array $d = [4]; public $self; }
$p = new P();
$p->self = $p;
$q = new P();
eval($argc > 9 ? '' : <<<'CODE'
echo json_encode($q), "\n";
var_dump(json_encode($p));
var_dump($q);
print_r($q);
foreach ($q as $k => $v) { echo $k, " "; }
echo "\n";
foreach ((object) ["x" => 1, "y" => 2] as $k => $v) { echo $k, $v; }
class E { public $m = 5; private $n = 6; }
foreach (new E as $k => $v) { echo " ", $k, $v; }
echo "\n";
CODE);
"##);
    assert!(out.starts_with("{\"a\":1,\"d\":[4],\"self\":null}\nbool(false)\nobject(P)#"), "{out}");
    assert!(out.contains("(5) {\n  [\"a\"]=>\n  int(1)\n  [\"b\":protected]=>\n  int(2)\n  [\"c\":\"P\":private]=>\n  int(3)\n"), "{out}");
    assert!(out.contains("P Object\n(\n    [a] => 1\n    [b:protected] => 2\n    [c:P:private] => 3\n"), "{out}");
    assert!(out.ends_with("a d self \nx1y2 m5\n"), "{out}");
}

/// Array union and the `(object)` cast keep a referenced element shared with its source.
#[test]
fn test_eval_array_copies_keep_references() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$x = 1; $a = [&$x, "k" => &$x, 5];
$b = $a + []; $c = [9 => 0] + $a; $o = (object) $a;
$x = 2;
echo $b[0], $b["k"], $c[0], $o->k, " ", json_encode($b), "\n";
$b[0] = 7;
echo $x, $a[0], "\n";
CODE);
"##);
    assert_eq!(out, "2222 {\"0\":2,\"k\":2,\"1\":5}\n77\n");
}

/// A generator's surplus arguments stay alive after its body has run.
#[test]
fn test_eval_generator_keeps_surplus_arguments() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
function gen() { foreach (func_get_args() as $a) { yield $a; } }
for ($i = 0; $i < 500; $i++) {
    $extra = str_repeat("s", 100);
    $g = gen($extra, str_repeat("t", 100));
    foreach ($g as $v) {}
    unset($g);
    $filler = str_repeat("f", 100);
    if (strlen($extra) !== 100 || $extra[99] !== "s") { echo "corrupt"; break; }
}
echo "ok\n";
CODE);
"##);
    assert_eq!(out, "ok\n");
}

/// Verifies a static variable is one shared cell: suspended generators and reflection see each
/// write when it happens.
#[test]
fn test_eval_static_variables_are_shared_at_once() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
function counter() { static $c = 0; $c++; yield $c; yield $c; }
$a = counter(); $b = counter();
echo $a->current(), $b->current(), $a->current(), " ";
function depth($d) { static $n = 0; $n++; if ($d) depth($d - 1); return $n; }
echo depth(2), " ";
function grow() { static $l = []; $l[] = count($l); return $l; }
$p = grow(); $q = grow(); echo count($p), count($q), " ";
function kept() { static $z = 1; $z++; }
kept(); $seen = (new ReflectionFunction("kept"))->getStaticVariables(); kept(); echo $seen["z"];
CODE);
"#,
    );
    assert_eq!(out, "121 3 12 2");
}

/// Verifies `yield from` asks for the interface, and `(object)` keeps a key that is not UTF-8.
#[test]
fn test_eval_yield_from_refuses_plain_objects_and_cast_keeps_binary_keys() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
class Plain { function getIterator() { return [1, 2]; } }
function walk() { yield from new Plain(); }
try { foreach (walk() as $v) echo $v; } catch (Error $e) { echo $e->getMessage(); }
$o = (object)[chr(255) => 1];
echo " ", bin2hex(array_keys((array)$o)[0]);
CODE);
"#,
    );
    assert_eq!(out, "Can use \"yield from\" only with arrays and Traversables ff");
}

/// Verifies the hidden receiver of a by-reference loop is released when the body throws.
#[test]
fn test_eval_reference_loop_releases_its_receiver_on_throw() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
class Box { public $items = [1]; function __destruct() { echo "gone "; } }
function make() { return new Box(); }
function run() {
    try { foreach (make()->items as &$v) { throw new Exception("stop"); } }
    catch (Exception $e) { unset($v, $e); echo "caught "; }
    echo "end";
}
run();
CODE);
"#,
    );
    assert_eq!(out, "gone caught end");
}

/// Verifies every path that asks an aggregate for its iterator refuses an array, as PHP does.
#[test]
fn test_eval_get_iterator_must_return_a_traversable() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
class A implements IteratorAggregate { #[ReturnTypeWillChange] function getIterator() { return [1]; } }
class Outer implements IteratorAggregate { function getIterator(): Traversable { return new Inner(); } }
class Inner implements IteratorAggregate { function getIterator(): Traversable { return new ArrayIterator([7, 8]); } }
function g() { yield from new A(); }
function refused($walk) {
    try { $walk(); } catch (Exception $e) { echo $e->getMessage() === "Objects returned by A::getIterator() must be traversable or implement interface Iterator" ? "ok " : $e->getMessage(); }
}
refused(function () { foreach (g() as $v) echo $v; });
refused(function () { foreach (new A() as $v) echo $v; });
refused(function () { iterator_to_array(new A()); });
refused(function () { iterator_count(new A()); });
refused(function () { iterator_apply(new A(), function () { return true; }); });
refused(function () { $x = [...new A()]; });
refused(function () { var_dump(...new A()); });
foreach (new Outer() as $v) echo $v;
echo implode([...new Outer()]), iterator_apply(new Outer(), function () { return true; });
function inner() { yield from new Outer(); }
foreach (inner() as $v) echo $v;
echo iterator_count(new Outer());
CODE);
"#,
    );
    assert_eq!(out, "ok ok ok ok ok ok ok 78782782");
}

/// Verifies an aggregate answering itself, or an earlier one of its chain, is refused instead of
/// being followed forever.
#[test]
fn test_eval_self_returning_aggregate_is_refused() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
class A implements IteratorAggregate { function getIterator(): Traversable { return $this; } }
class B implements IteratorAggregate { public $next; function getIterator(): Traversable { return $this->next; } }
function refused($walk) {
    try { $walk(); } catch (Exception $e) { echo "refused "; }
}
refused(function () { foreach (new A() as $v) {} });
refused(function () { $x = [...new A()]; });
refused(function () { iterator_to_array(new A()); });
$b = new B(); $c = new B(); $b->next = $c; $c->next = $b;
refused(function () use ($b) { foreach ($b as $v) {} });
CODE);
"#,
    );
    assert_eq!(out, "refused refused refused refused ");
}

/// Verifies a refused element reference throws and leaves the heap clean when caught repeatedly.
#[test]
fn test_eval_refused_element_reference_does_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
for ($i = 0; $i < 3; $i++) {
    $a = 1;
    try { $r = &$a[0]; } catch (Error $e) { echo $e->getMessage(), "|"; }
}
CODE);
"#,
    );
    assert_eq!(out.stdout, "Cannot use a scalar value as an array|".repeat(3));
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies `new Fiber()` refuses a value that is not callable at construction, as PHP does.
#[test]
fn test_eval_new_fiber_refuses_an_invalid_callback() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
foreach ([123, "nope"] as $callback) {
    try { new Fiber($callback); echo "built "; } catch (TypeError $e) { echo $e->getMessage(), "|"; }
}
CODE);
"#,
    );
    assert_eq!(
        out,
        "Fiber::__construct(): Argument #1 ($callback) must be a valid callback, no array or string given|\
Fiber::__construct(): Argument #1 ($callback) must be a valid callback, function \"nope\" not found or invalid function name|"
    );
}

/// Verifies unpacking keeps a shared element referenced and separates a sole-owner one.
#[test]
fn test_eval_array_unpacking_keeps_shared_references() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
$x = 1; $a = [&$x, "k" => &$x]; $b = [...$a]; $x = 2; echo $b[0], $b["k"];
$c = [1]; foreach ($c as &$v) {} unset($v); $d = [...$c]; $c[0] = 9; echo $d[0];
CODE);
"#,
    );
    assert_eq!(out, "221");
}

/// Verifies a `$GLOBALS` copy keeps `_REQUEST` once evaluated code names it.
#[test]
fn test_eval_globals_copy_keeps_a_named_request_superglobal() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
$copy = $GLOBALS; echo count(array_intersect(["_ENV", "_REQUEST"], array_keys($copy)));
CODE);
eval($argc > 9 ? '' : <<<'CODE'
$_REQUEST = ["id" => 7]; $copy = $GLOBALS; echo $copy["_REQUEST"]["id"];
CODE);
"#,
    );
    assert_eq!(out, "07");
}

/// Verifies a later literal entry replaces a referenced one without writing through it.
#[test]
fn test_eval_array_literal_duplicate_key_leaves_the_reference_alone() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
$x = 1; $a = ["k" => &$x, "z" => 0]; $b = [...$a, "k" => 2]; echo $x, $b["k"], implode(",", array_keys($b)), "|";
$c = ["k" => &$x, "k" => 3]; echo $x, $c["k"], "|";
$y = 1; $d = [5 => &$y, 5 => 4]; echo $y, $d[5];
CODE);
"#,
    );
    assert_eq!(out.stdout, "12k,z|13|14");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies a `$GLOBALS` copy stays shared with a referenced global and separate from others.
#[test]
fn test_eval_globals_copy_keeps_references() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
$x = 1; $p = 1; $alias = &$x; $copy = $GLOBALS; $x = 2; $p = 2;
echo $copy["x"], $copy["alias"], $copy["p"];
CODE);
"#,
    );
    assert_eq!(out, "221");
}

/// Verifies listing an object's properties does not free a referenced one, so it survives the
/// variable it shares.
#[test]
fn test_eval_object_vars_keep_a_referenced_property_alive() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
class H { public $a = 1; function s() { foreach ($this as &$v) { $v *= 10; } unset($v); return $this->a; } }
function f($h) { get_object_vars($h); get_object_vars($h); $x = 3; $h->a = &$x; get_object_vars($h); unset($x); echo $h->a; }
echo (new H())->s(), " "; f(new H());
CODE);
"#,
    );
    assert_eq!(out.stdout, "10 3");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies an eval class may leave out the return types of PHP's own interfaces.
#[test]
fn test_eval_builtin_interface_methods_may_omit_return_types() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
class C implements Countable { function count() { return 4; } }
class A implements ArrayAccess {
    function offsetExists($o) { return true; }
    function offsetGet($o) { return 3; }
    function offsetSet($o, $v) {}
    function offsetUnset($o) {}
}
class G implements IteratorAggregate { function getIterator() { return new ArrayIterator([5]); } }
$a = new A();
echo count(new C()), $a[1];
foreach (new G() as $v) echo $v;
CODE);
"#,
    );
    assert_eq!(out, "435");
}

/// Verifies property loops and `get_object_vars()` keep a name that is not UTF-8.
#[test]
fn test_eval_property_loops_keep_binary_names() {
    let out = compile_and_run(
        r#"<?php
eval($argc > 9 ? '' : <<<'CODE'
$o = (object)[chr(255) => 1, "a" => 2];
foreach ($o as &$v) { $v++; }
unset($v);
foreach ($o as $k => $v) echo bin2hex($k), "=", $v, " ";
foreach (get_object_vars($o) as $k => $v) echo bin2hex($k), $v;
CODE);
"#,
    );
    assert_eq!(out, "ff=2 61=3 ff2613");
}

/// Verifies named arguments to a compiled fiber's `start()` bind by name, not by position.
#[test]
fn test_eval_binds_named_start_arguments_of_a_compiled_fiber() {
    let out = compile_and_run(
        r#"<?php
$f = new Fiber(function (string $a, string $b) { echo $a, $b; });
eval($argc > 9 ? '' : <<<'CODE'
try { $f->start(b: "B", a: "A"); } catch (Error $e) { echo $e->getMessage(); }
CODE);
"#,
    );
    assert_eq!(out, "AB");
}

/// A by-reference loop walks dynamic properties of an evaluated class, and refuses readonly ones
/// with PHP's catchable error, on evaluated and compiled objects.
#[test]
fn test_eval_reference_loop_over_dynamic_and_readonly_properties() {
    let out = compile_and_run(r##"<?php
class C { public readonly int $a; public function __construct() { $this->a = 1; } }
class D extends C {}
$d = new D;
eval($argc > 9 ? '' : <<<'CODE'
#[AllowDynamicProperties] class Bag { public $d = 1; }
$o = new Bag(); $o->p = 1;
foreach ($o as $k => &$v) { if ($k === "d") { $o->q = 10; } $v++; echo "$k;"; }
unset($v);
echo "\n", $o->d, $o->p, $o->q, "\n";
$p = new Bag(); $p->z = [1];
foreach ($p as &$v) { if (is_array($v)) $v[] = 2; }
$c = clone $p; $v = 99; echo $p->z, " ", $c->z, "\n";
class R { public function __construct(public readonly int $a = 1) {}
  function walk() { try { foreach ($this as &$v) { $v++; } } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } echo $this->a, "\n"; } }
(new R)->walk();
try { foreach ($d as &$w) { $w++; } } catch (Error $e) { echo $e->getMessage(), "\n"; }
echo $d->a, "\n";
CODE);
"##);
    assert_eq!(out, r##"d;p;q;
2211
99 99
Error: Cannot acquire reference to readonly property R::$a
1
Cannot acquire reference to readonly property C::$a
1
"##);
}

/// A by-reference loop shares the cell a property already holds, on `stdClass`, on
/// declared properties and inside a function.
#[test]
fn test_eval_reference_loop_shares_existing_property_references() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$x = 1; $o = (object)["p" => &$x]; foreach ($o as &$v) { $v = 2; echo $x; } echo $o->p; $v = 3; echo $x, $o->p, "\n"; unset($v);
#[AllowDynamicProperties] class Bag { public $d = 0; }
$x = 1; $o = new Bag; $o->d = &$x; foreach ($o as &$v) { $v = 2; echo $x; } $v = 3; echo $x, $o->d, "\n"; unset($v);
$o = new Bag; $o->p = 5; foreach ($o as &$v) {} unset($v); foreach ($o as &$v) { $v += 1; echo $o->d, $o->p, ";"; } unset($v); echo "\n";
function run() { $x = 1; $o = new Bag; $o->d = &$x; foreach ($o as &$v) { $v = 2; echo $x; } $v = 3; echo $x, $o->d, "\n"; }
run();
class Two { public $a = 0; public $b = 0; }
$x = 1; $o = new Two; $o->a = &$x; $o->b = &$x; foreach ($o as $k => &$v) { $v++; echo $k, $x, $o->a, $o->b, ";"; } unset($v); $x = 9; echo $o->a, $o->b, "\n";
$y = 1; $o = (object)["a" => &$y, "b" => 2]; for ($i = 0; $i < 3; $i++) { foreach ($o as &$v) { $v++; } unset($v); } echo $y, $o->a, $o->b, "\n";
CODE);
"##);
    assert_eq!(out, r##"2233
233
15;16;
233
a222;b333;99
445
"##);
}

/// `$object->name = &$variable` binds `stdClass` and undeclared properties, and a
/// property bound inside a function keeps sharing with the local.
#[test]
fn test_eval_binds_dynamic_property_references() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$x = 1; $o = new stdClass; $o->p = &$x; $o->p = 5; echo $x; $x = 7; echo $o->p; $y = 2; $o->p = &$y; echo $x, $o->p; $y = 3; echo $x, $o->p, "\n";
$o->q = &$none; var_dump($o->q); $none = 4; echo $o->q, "\n"; unset($o->q); echo $none, "\n";
#[AllowDynamicProperties] class Bag { public $d = 0; }
function run() { $x = 1; $o = new Bag; $o->d = &$x; $o->d = 5; echo $x; $x = 7; echo $o->d, ";"; $z = 1; $o->e = &$z; $z = 8; echo $o->e, ";"; $s = new stdClass; $s->p = &$z; $z = 9; echo $s->p, "\n"; return [$o, $s]; }
[$o, $s] = run(); echo $o->d, $o->e, $s->p, "\n"; $o->d = 1; echo $o->d, "\n";
CODE);
"##);
    assert_eq!(out, r##"577273
NULL
4
4
57;8;9
799
1
"##);
}

/// A by-reference loop or destructuring keeps the place it started on when a key variable changes.
#[test]
fn test_eval_reference_loop_keeps_the_place_it_started_on() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$arrays = [[1, 2], [3, 4]]; $i = 0; foreach ($arrays[$i] as &$v) { echo $v; $i = 1; $v += 10; } unset($v); echo " ", json_encode($arrays), "\n";
$o = new stdClass; $o->a = [1, 2]; $o->b = [3, 4]; $n = "a"; foreach ($o->$n as &$v) { echo $v; $n = "b"; $v++; } unset($v); echo " ", json_encode($o), "\n";
$arrays = [[[1, 2]], [[3, 4]]]; $i = 0; $j = 0; foreach ($arrays[$i][$j] as &$v) { echo $v; $i = 1; $v *= 2; } unset($v); echo " ", json_encode($arrays), "\n";
$arrays = [[1, 0], [1, 1]]; $i = 0; [&$x, $i] = $arrays[$i]; $x = 9; echo $i, " ", json_encode($arrays), "\n";
$arrays = [[1, 2], [3, 4]]; $i = 0; [$i, &$y] = $arrays[$i]; $y = 9; echo $i, " ", json_encode($arrays), "\n";
CODE);
"##);
    assert_eq!(out, r##"12 [[11,12],[3,4]]
12 {"a":[2,3],"b":[3,4]}
12 [[[2,4]],[[3,4]]]
0 [[9,0],[1,1]]
1 [[1,9],[3,4]]
"##);
}

/// Quiet reads and by-reference loops see dynamic properties of `stdClass`.
#[test]
fn test_eval_quiet_reads_see_dynamic_properties() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$o = new stdClass; $o->a = [1, 2]; echo isset($o->a[0]) ? "y" : "n", ($o->a[1] ?? "none"), "\n";
$o = (object)["a" => [1, 2]]; foreach ($o->a as &$v) { $v++; } unset($v); echo json_encode($o), "\n";
$o = new stdClass; $o->a = [1, 2]; echo json_encode($o->a), "\n"; foreach ($o->a as $w) { echo $w; } echo "\n"; foreach ($o->a as &$v) { $v++; } unset($v); echo json_encode($o), "\n";
function f() { $o = new stdClass; $o->a = [1, 2]; foreach ($o->a as &$v) { $v++; } unset($v); echo json_encode($o), "\n"; } f();
CODE);
"##);
    assert_eq!(out, r##"y2
{"a":[2,3]}
[1,2]
12
{"a":[2,3]}
{"a":[2,3]}
"##);
}

/// `isset()` and `??` find dynamic properties of objects made by the program as well.
#[test]
fn test_eval_isset_sees_compiled_dynamic_properties() {
    let out = compile_and_run(r##"<?php
#[AllowDynamicProperties] class D {}
$d = new D; $d->a = [1]; $s = new stdClass; $s->a = [1];
eval($argc > 9 ? '' : <<<'CODE'
$o = new stdClass; $o->a = [1]; var_dump(isset($o->a), isset($s->a), isset($d->a)); echo json_encode([$o->a ?? "none", $s->a ?? "none", $d->a ?? "none"]), "\n";
CODE);
"##);
    assert_eq!(out, r##"bool(true)
bool(true)
bool(true)
[[1],[1],[1]]
"##);
}

/// Binding a property by reference calls neither `__set()` nor `__unset()`, refuses a missing
/// property behind `__get()`, and keeps the property order when it replaces a reference.
#[test]
fn test_eval_binds_property_references_without_magic_writes() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
#[AllowDynamicProperties] class U { public function __unset($n) { echo "unset($n);"; } public function __set($n, $v) { echo "set($n);"; } }
$o = new U; $x = 1; $o->p = &$x; $x = 2; echo $o->p; $y = 5; $o->p = &$y; $y = 6; echo $o->p, $x, "\n"; var_dump(get_object_vars($o) === ["p" => 6]);
#[AllowDynamicProperties] class G { public function __get($n) { echo "get($n);"; return 1; } }
$g = new G; $z = 3; try { $g->q = &$z; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$g->r = 4; $g->r = &$z; $z = 8; echo $g->r, "\n";
$o = new stdClass; $o->a = 1; $o->b = 2; $x = 3; $o->a = &$x; echo json_encode($o); $y = 4; $o->a = &$y; $y = 5; echo json_encode($o), $x, "\n";
class Plain {} $p = new Plain; $w = 1; $p->n = &$w; $w = 2; echo $p->n, "\n";
CODE);
"##);
    assert_eq!(out, r##"262
bool(true)
get(q);Error: Cannot assign by reference to overloaded object
8
{"a":3,"b":2}{"a":5,"b":2}3
2
"##);
}

/// Replacing the reference a property holds moves no property, reads no other one (a get hook
/// stays unrun), keeps binary names in place and leaves a clone's binding alone.
#[test]
fn test_eval_rebinds_property_references_in_place() {
    let out = compile_and_run_with_heap_debug(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$s = (object)["a" => 1, chr(255) => 2, "b" => 3]; $x = 4; $s->a = &$x; $y = 5; $s->a = &$y; $y = 6; foreach ($s as $k => $v) { echo bin2hex($k), "=", $v, ";"; } echo $x, "\n";
$c = new stdClass; $z = 1; $c->p = &$z; $d = clone $c; $w = 9; $c->p = &$w; $w = 10; echo $c->p, $d->p, $z, "\n";
for ($i = 0; $i < 50; $i++) { $t = [$i, "s$i"]; $c->p = &$t; } unset($t); echo json_encode($c), "\n";
#[AllowDynamicProperties] class H { public string $h { get { echo "hook;"; return "x"; } } }
$o = new H; $a = 1; $b = 2; $o->p = &$a; $o->q = 3; $o->p = &$b; $b = 5; echo $o->p, $a, "\n";
CODE);
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r##"61=6;ff=2;62=3;4
1011
{"p":[49,"s49"]}
51
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A compiled destructor that throws while a property reference is replaced reaches the
/// evaluated `catch`, with the property already pointing at its new cell.
#[test]
fn test_eval_catches_destructor_throws_from_replaced_property_references() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class Noisy { public function __destruct() { throw new RuntimeException("boom"); } }
eval($argc > 9 ? '' : <<<'CODE'
$o = new stdClass; $old = new Noisy; $o->p = &$old; unset($old); $new = 1;
try { $o->p = &$new; echo "missed"; } catch (RuntimeException $e) { echo "caught ", $e->getMessage(); }
$new = 2; echo " ", $o->p, "\n";
CODE);
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "caught boom 2\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Binding a reference under a key that already holds one replaces that entry's reference and
/// leaves the variable it pointed at untouched, in locals, copies and property arrays.
#[test]
fn test_eval_rebinds_array_element_references() {
    let out = compile_and_run_with_heap_debug(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$x = 1; $y = 2; $a = [&$x]; $a[0] = &$y; $y = 3; echo $x, $a[0], "\n";
$x = 1; $y = 2; $a = ["k" => &$x, "l" => 7]; $a["k"] = &$y; $y = 3; echo json_encode([$x, $a]), "\n";
$x = 1; $y = 2; $a = [[&$x]]; $a[0][0] = &$y; $y = 3; echo json_encode([$x, $a]), "\n";
$x = 1; $y = 2; $a = [&$x]; $b = $a; $a[0] = &$y; $y = 3; $b[0] = 9; echo json_encode([$x, $a, $b]), "\n";
$x = 1; $y = 2; $o = new stdClass; $o->p = [&$x]; $o->p[0] = &$y; $y = 3; echo json_encode([$x, $o]), "\n";
function f() { $x = 1; $y = 2; $GLOBALS["g"] = [&$x]; $GLOBALS["g"][0] = &$y; $y = 3; echo json_encode([$x, $GLOBALS["g"]]), "\n"; } f();
$x = 1; $y = 2; class S { static $p = []; } S::$p = [&$x]; S::$p[0] = &$y; $y = 3; echo json_encode([$x, S::$p]), "\n";
$x = 1; $y = 2; $a = [&$x]; $r = &$a[0]; $a[0] = &$y; $r = 8; echo json_encode([$x, $y, $a, $r]), "\n";
$a = [1, 2]; $a[0] = &$a[1]; $a[1] = 5; echo json_encode($a), "\n";
CODE);
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r##"13
[1,{"k":3,"l":7}]
[1,[[3]]]
[9,[3],[9]]
[1,{"p":[3]}]
[1,[3]]
[1,[3]]
[8,2,[2],8]
[5,5]
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Rebinding an element's reference keeps the array's internal pointer, valid or not.
#[test]
fn test_eval_rebinding_keeps_the_array_pointer() {
    let out = compile_and_run(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$x = 1; $y = 2; $a = [&$x, 9]; next($a); $a[0] = &$y; echo key($a), current($a), "\n";
$a = [&$x, 9]; next($a); next($a); $a[0] = &$y; var_dump(key($a));
$a = [&$x, 9, 8]; next($a); $b = $a; $a[0] = &$y; echo key($a), key($b), "\n";
$a = ["k" => &$x, "l" => 9]; next($a); $a["k"] = &$y; echo key($a), "\n";
$a = [[&$x, 9]]; next($a[0]); $a[0][0] = &$y; echo json_encode($a), "\n";
$o = new stdClass; $o->p = [&$x, 9]; next($o->p); $o->p[0] = &$y; echo json_encode($o), "\n";
$a = [1, 9]; next($a); $a[0] = 5; echo key($a), "\n";
$a = [1, 9]; next($a); $b = $a; $a[0] = 5; echo key($a), key($b), "\n";
$a = [1, 9]; next($a); $a["s"] = 5; echo key($a), "\n";
$a = [&$x, 9]; next($a); $a["n"] = &$y; echo key($a), "\n";
CODE);
"##);
    assert_eq!(out, "19\nNULL\n11\nl\n[[2,9]]\n{\"p\":[2,9]}\n1\n11\n1\n1\n");
}

/// `foreach` over an object runs only the get hook of the property it is on, so a loop that
/// breaks never reads the later ones.
#[test]
fn test_eval_object_foreach_reads_one_property_at_a_time() {
    let out = compile_and_run_with_heap_debug(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
class H {
    public string $a { get { echo "ga;"; return "A"; } }
    public string $b { get { echo "gb;"; return "B"; } }
}
foreach (new H as $k => $v) { echo $k, "=", $v, ";"; break; } echo "\n";
foreach (new H as $k => $v) { echo $k, "=", $v, ";"; } echo "\n";
CODE);
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "ga;a=A;\nga;a=A;gb;b=B;\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The array union keeps the left array's next automatic key, and the `(object)` cast and the
/// union leave nothing allocated behind.
#[test]
fn test_eval_array_union_keeps_the_next_append_key() {
    let out = compile_and_run_with_heap_debug(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$a = [0 => 'a', 10 => 'b']; unset($a[10]); $b = $a + []; $b[] = 'c'; echo json_encode($b), "\n";
$a = [5 => 1]; unset($a[5]); $b = $a + [1 => 'x']; $b[] = 2; echo json_encode($b), "\n";
$a = ["k" => 1]; $b = $a + [7 => 'x', "k" => 2]; $b[] = 3; echo json_encode($b), "\n";
$a = [1, 2, 3]; array_pop($a); $b = $a + []; $b[] = 4; echo json_encode($b), "\n";
$x = 1; $a = [&$x]; $b = $a + [1, 2]; $x = 5; echo json_encode($b), "\n";
$o = (object)["a" => 1, "b" => [2]]; $p = (object)"s"; echo json_encode([$o, $p, (object)null]), "\n";
CODE);
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r##"{"0":"a","11":"c"}
{"1":"x","2":2}
{"k":1,"7":"x","8":3}
[1,2,4]
[5,2]
[{"a":1,"b":[2]},{"scalar":"s"},{}]
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A numeric property name stays a string key in `foreach` over an object.
#[test]
fn test_eval_object_foreach_keeps_numeric_names_as_strings() {
    let out = compile_and_run_with_heap_debug(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$o = (object)["0" => "a", "7" => "b", "x" => "c"];
foreach ($o as $k => $v) { echo gettype($k), ":", $k, "=", $v, ";"; } echo "\n";
foreach ($o as $k => &$r) { echo gettype($k), ":", $k, "=", $r, ";"; $r .= "!"; } unset($r); echo "\n";
echo json_encode($o), "\n";
CODE);
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r##"string:0=a;string:7=b;string:x=c;
string:0=a;string:7=b;string:x=c;
{"0":"a!","7":"b!","x":"c!"}
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Variables are listed in the order they first appeared, and an array union keeps the left
/// array's internal pointer.
#[test]
fn test_eval_keeps_variable_order_and_the_union_pointer() {
    let out = compile_and_run_with_heap_debug(r##"<?php
$zzz = 1; $aaa = 2;
eval($argc > 9 ? '' : <<<'CODE'
$mmm = 3; $bbb = 4; unset($mmm); $mmm = 5;
foreach (array_keys($GLOBALS) as $name) { if (strlen($name) == 3) { echo $name, ","; } } echo "\n";
function f() { $b = 1; $a = 2; unset($b); $b = 3; print_r(get_defined_vars()); }
f();
$l = [10, 20]; next($l); $u = $l + []; echo key($u); $u = $l + [5 => 1]; echo key($u); $u = [] + $l; echo key($u), "\n";
next($l); next($l); $u = $l + [5 => 1]; var_dump(key($u));
CODE);
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r##"zzz,aaa,mmm,bbb,
Array
(
    [b] => 3
    [a] => 2
)
110
int(0)
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `(object)` leaves a closure as it is, also one compiled outside `eval()`.
#[test]
fn test_eval_object_cast_keeps_closures() {
    let out = compile_and_run_with_heap_debug(r##"<?php
$f = fn() => 7;
class C { public static function m() { return 8; } }
$g = C::m(...);
eval($argc > 9 ? '' : <<<'CODE'
$a = (object)$f; $b = (object)$g; $c = (object)fn() => 9;
echo get_class($a), get_class($b), $c::class, $a(), $b(), $c(), var_export($a === $f, true), "\n";
CODE);
echo $f(), "\n";
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "ClosureClosureClosure789true\n7\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A by-reference loop keeps walking its source after the body unsets the variable holding it.
#[test]
fn test_eval_foreach_reference_keeps_its_source_after_unset() {
    let out = compile_and_run_with_heap_debug(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
$a = [1, 2, 3]; foreach ($a as &$v) { echo $v; unset($a); } unset($v); var_dump(isset($a));
$a = [1, 2]; foreach ($a as &$v) { echo $v; unset($a); $a = [8, 9]; } unset($v); echo json_encode($a), "\n";
$a = [1, 2]; foreach ($a as $k => &$v) { $v *= 10; if ($k == 0) { $a[] = 3; } } unset($v); echo json_encode($a), "\n"; var_dump($a);
$b = ["x" => [4, 5]]; foreach ($b["x"] as &$v) { echo $v; unset($b); } unset($v); echo "\n";
$o = (object)["p" => [6, 7]]; foreach ($o->p as &$v) { echo $v; unset($o); } unset($v); echo "\n";
function f(array $r) { foreach ($r as &$v) { echo $v; unset($r); } } f([3, 4]); echo "\n";
function g() { global $m; foreach ($m as &$v) { echo $v; unset($m); } } $m = [2, 1]; g(); echo "\n"; var_dump($m);
CODE);
"##);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r##"123bool(false)
12[8,9]
[10,20,30]
array(3) {
  [0]=>
  int(10)
  [1]=>
  int(20)
  [2]=>
  int(30)
}
45
67
34
21
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(1)
}
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `var_dump()` and `print_r()` release the property values they read from compiled,
/// evaluated and `__debugInfo()` objects.
#[test]
fn test_eval_object_dumps_release_property_values() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class Plain { public string $s = ""; public array $a = []; }
class Info { public function __debugInfo() { return ['k' => str_repeat('z', 40)]; } }
function make(): Plain { $o = new Plain; $o->s = str_repeat('x', 40); $o->a = [1]; return $o; }
eval($argc > 9 ? '' : <<<'CODE'
class Local { public string $s = ""; }
$o = make(); $info = new Info; $local = new Local; $local->s = str_repeat('e', 40);
$std = new stdClass; $std->a = str_repeat('s', 40);
for ($n = 0; $n < 5; $n++) {
    ob_start();
    var_dump($o, $info, $local, $std);
    print_r($o); print_r($info); print_r($local); print_r($std);
    ob_end_clean();
}
echo strlen($o->s), strlen($local->s), strlen($std->a);
unset($o, $info, $local, $std);
CODE);
"##);
    assert!(out.success, "{}{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "404040");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a property bound by reference is marked `&` while the reference is shared, and that
/// unsetting a declared property leaves the other holders of its reference unchanged.
#[test]
fn test_eval_referenced_properties_dump_and_unset_like_php() {
    let out = compile_and_run_with_heap_debug(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
class Holder { public $d = 0; }
$x = 5; $s = new stdClass; $s->l = &$x; var_dump($s); unset($x); var_dump($s);
$y = 6; $t = new stdClass; $t->l = &$y; $h = new Holder; $h->d = &$y; unset($h->d);
echo $y, $t->l;
unset($s, $t, $h, $y);
CODE);
"##);
    assert!(out.success, "{}{}", out.stdout, out.stderr);
    let dump = |mark: &str| format!("object(stdClass)#1 (1) {{\n  [\"l\"]=>\n  {mark}int(5)\n}}\n");
    assert_eq!(out.stdout, format!("{}{}66", dump("&"), dump("")));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies evaluated code can copy, scan, lock and tune a stream the compiled program left
/// behind a filter, which only the compiled reader can read, and that CSV writes leak nothing.
#[test]
fn test_eval_serves_filtered_program_streams_without_reading_past_the_filter() {
    let out = compile_and_run_with_heap_debug(r##"<?php
file_put_contents("s.txt", "abc 12\ndef 34\n");
function open_filtered() {
    $handle = fopen("s.txt", "r+");
    stream_filter_append($handle, "string.toupper", STREAM_FILTER_READ);
    return $handle;
}
eval($argc > 9 ? '' : <<<'CODE'
$memory = fopen("php://memory", "w+");
echo stream_copy_to_stream(open_filtered(), $memory), "\n";
rewind($memory);
echo stream_get_contents($memory);
echo stream_copy_to_stream(open_filtered(), $memory, 3), stream_copy_to_stream(open_filtered(), $memory, null, 4), "\n";
echo implode("|", fscanf(open_filtered(), "%s %d")), "\n";
$h = open_filtered();
var_dump(flock($h, LOCK_EX), flock($h, LOCK_UN), fsync($h), fdatasync($h), stream_isatty($h));
var_dump(stream_set_blocking($h, true), stream_set_chunk_size($h, 100));
$out = fopen("o.csv", "w");
echo fputcsv($out, ["x y", "z"], ",", "\"", "\\"), "\n";
unset($memory, $h, $out);
CODE);
"##);
    assert!(out.success, "{}{}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "14\nABC 12\nDEF 34\n310\nABC|12\nbool(true)\nbool(true)\nbool(true)\nbool(true)\n\
         bool(false)\nbool(true)\nint(8192)\n8\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies that a by-reference loop goes on after its body removes the current key and adds it
/// again, visiting the appended entry where PHP does.
#[test]
fn test_eval_reference_loop_survives_a_key_added_again() {
    let out = compile_and_run_with_heap_debug(r##"<?php
eval($argc > 9 ? '' : <<<'CODE'
function walk(array $a, int $at, array $drop) {
    $y = 7;
    foreach ($a as $k => &$v) {
        echo $v;
        if ($k === $at && $v !== 7) {
            foreach ($drop as $key) { unset($a[$key]); }
            $a[$at] = &$y;
        }
    }
    unset($v);
    echo " ", implode(",", array_keys($a)), "\n";
}
walk([1, 2, 3], 1, [1]);
walk([1, 2, 3], 1, [0, 1]);
walk([1, 2], 0, [0]);
walk([1, 2], 1, [1]);
CODE);
"##);
    assert!(out.success, "{}{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1237 0,2,1\n1237 2,1\n127 1,0\n12 0,1\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `eval()` binds a compiled object's declared properties by reference in both directions, with
/// PHP's errors for readonly and private ones.
#[test]
fn test_eval_references_to_declared_properties() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class H {
    public int $n = 1; public string $s = "a"; public array $a = [1]; public ?H $o = null;
    private $secret = "p"; public readonly int $ro;
    public ?float $f; public $u;
    public function __construct() { $this->ro = 1; }
    public function bump() { $this->n++; $this->s .= "!"; $this->a[] = 2; }
    public function peek() { return $this->secret; }
    public function run(string $c) { eval($c); }
}
class K extends H { public int $k = 3; }
$h = new H;
$h->run($argc > 9 ? '' : '$v = "q"; $this->secret = &$v; $v = "changed"; $r = &$this->secret; $r .= "?";');
echo $h->peek(), "\n";
eval($argc > 9 ? '' : <<<'CODE'
$n = 10; $s = "x"; $a = [5];
$h->n = &$n; $h->s = &$s; $h->a = &$a;
$h->bump();
var_dump($n, $s, $a);
$n = 100; $h->bump(); echo $h->n, $n, "\n";
$r = &$h->a; $r[] = 3; echo json_encode($h->a), "\n";
$p = &$h->f; $p = 1.5; var_dump($h->f);
$o = new H; $h->o = &$o; echo $h->o->n, "\n";
try { $z = 1; $h->ro = &$z; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { $w = 1; $h->secret = &$w; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$k = new K; $kv = 7; $k->k = &$kv; $kv++; echo $k->k, "\n";
class E extends H { public int $own = 1; }
$e = new E; $ev = 4; $e->n = &$ev; $e->bump(); echo $ev, "\n";
$m = 2; for ($i = 0; $i < 3; $i++) { $h->n = &$m; $m++; } echo $h->n, "\n";
unset($m); echo $h->n, "\n";
$h->u = &$h->n; $h->u++; echo $h->n, "\n";
CODE);
var_dump($h->n, $h->s);
$h->bump(); echo $h->n, "\n";
"#,
    );
    assert_eq!(out.stdout, "changed?\nint(11)\nstring(2) \"x!\"\narray(2) {\n  [0]=>\n  int(5)\n  [1]=>\n  int(2)\n}\n101101\n[5,2,2,3]\nfloat(1.5)\n1\nError: Cannot modify readonly property H::$ro\nError: Cannot access private property H::$secret\n8\n5\n5\n5\n6\nint(6)\nstring(3) \"x!!\"\n7\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A by-reference loop in `eval()` shares each typed property while the body runs.
#[test]
fn test_eval_foreach_by_reference_over_typed_properties_is_live() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class H { public int $n = 1; public string $s = "a"; public ?float $f = null; public $u = 2; }
class Q { public int $z = 1; public function bump() { $this->z = 50; } }
$h = new H; $q = new Q;
eval($argc > 9 ? '' : <<<'CODE'
foreach ($h as $k => &$v) { if ($k === 'n') { $v = 9; echo $h->n, ";"; $h->n = 11; echo $v, ";"; } }
$v = 5; echo $h->u, $h->n, ";";
foreach ($q as &$w) { $q->bump(); echo $w, ";"; $w = 60; echo $q->z, ";"; }
CODE);
var_dump($h->n, $h->u);
var_dump($q->z);
$h->n = 100; var_dump($h->n, $h->u);
"#,
    );
    assert_eq!(out.stdout, "9;11;511;50;60;int(11)\nint(5)\nint(60)\nint(100)\nint(5)\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A write to a typed compiled property from `eval()`, directly or through a reference, converts
/// or throws as PHP does.
#[test]
fn test_eval_writes_follow_declared_property_types() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class H { public int $n = 1; public string $s = "a"; public ?int $m = 0; public float $f = 0.0; public array $a = []; }
$h = new H;
eval($argc > 9 ? '' : <<<'CODE'
try { $h->n = "abc"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$h->n = "12"; $h->s = 5; $h->m = "3"; $h->f = 2; var_dump($h->n, $h->s, $h->m, $h->f);
$r = &$h->n;
try { $r = "abc"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$r = "34"; var_dump($h->n, $r);
$v = "5"; $h->n = &$v; var_dump($v, $h->n);
try { $v = []; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$h->n .= "0"; var_dump($v);
$h->n++; var_dump($v);
try { $w = "x"; $h->f = &$w; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump($w);
CODE);
var_dump($h->n, $h->s, $h->m);
"#,
    );
    assert_eq!(out.stdout, "Cannot assign string to property H::$n of type int\nint(12)\nstring(1) \"5\"\nint(3)\nfloat(2)\nCannot assign string to reference held by property H::$n of type int\nint(34)\nint(34)\nint(5)\nint(5)\nCannot assign array to reference held by property H::$n of type int\nint(50)\nint(51)\nCannot assign string to property H::$f of type float\nstring(1) \"x\"\nint(51)\nstring(1) \"5\"\nint(3)\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `eval()` binds an asymmetric property from the class that may write it, and a by-reference
/// return of an object property keeps compiling in a program that uses `eval()`.
#[test]
fn test_eval_references_to_asymmetric_and_object_properties() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A {
    public private(set) int $p = 1;
    public stdClass $o;
    public function __construct() { $this->o = new stdClass; }
    public function &o(): stdClass { return $this->o; }
    public function run() { eval('$r = &$this->p; $r = 5; $v = 7; $this->p = &$v; $v++;'); echo $this->p; }
}
$a = new A;
$a->run();
$x = &$a->o();
eval('try { $r = &$a->p; } catch (Error $e) { echo " ", $e->getMessage(), " "; } $x->k = 2; $a->o->k++;');
echo $a->p, $a->o->k;
"#,
    );
    assert_eq!(out.stdout, "8 Cannot indirectly modify private(set) property A::$p from global scope 83");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
