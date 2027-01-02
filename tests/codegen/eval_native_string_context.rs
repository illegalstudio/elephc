//! Purpose:
//! Verifies string contexts on eval subclasses backed by native parent methods.
//!
//! Called from:
//! - The executable codegen CI suites.
//!
//! Key details:
//! - Inherited hooks, eval overrides, parameter coercion and throws share the same dispatch.

use crate::support::*;

/// Eval subclasses retain inherited native string conversion without hiding eval overrides.
#[test]
fn test_eval_subclasses_inherit_native_tostring_bundle() {
    let source = r#"<?php
class NativeInheritedString {
    public function __toString(): string { echo 'native|'; return 'base'; }
}
class NativeThrowingString {
    public function __toString(): string { throw new RuntimeException('cast failed'); }
}
class NativeNoString {}
$code = $argc > 0 ? '
class EvalInheritedString extends NativeInheritedString {}
class EvalIndirectString extends EvalInheritedString {}
class EvalOverrideString extends EvalInheritedString {
    public function __toString(): string { echo "eval|"; return "child"; }
}
class EvalThrowingString extends NativeThrowingString {}
class EvalNoString extends NativeNoString {}
function evalInheritedStringParameter(string $text): void { echo "param:", $text, "|"; }
$one = new EvalInheritedString();
$two = new EvalIndirectString();
echo $one, "|";
echo "concat:", "" . $two, "|";
evalInheritedStringParameter($two);
echo new EvalOverrideString(), "|";
try { echo new EvalThrowingString(); } catch (RuntimeException $error) { echo $error->getMessage(), "|"; }
try { echo new EvalNoString(); } catch (Error $error) { echo $error->getMessage(), "|"; }
unset($one, $two, $error);
' : '';
eval($code);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, concat!(
        "native|base|concat:native|base|native|param:base|eval|child|cast failed|",
        "Object of class EvalNoString could not be converted to string|",
    ));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every native conversion route runs the `__toString()` of an eval class whose compiled parent
/// also has one, and the converted strings are released.
#[test]
fn test_eval_tostring_overrides_win_in_native_string_contexts() {
    let source = r#"<?php
class Nat { public function __toString(): string { return "nat"; } }
class Plain {}
class Slot { public string $text = ""; }
$code = 'class Own extends Nat { public function __toString(): string { return "own" . strtoupper("x"); } }
class Inherits extends Own {}
class CallsParent extends Nat { public function __toString(): string { return parent::__toString() . "+"; } }
class Keeps extends Nat {}
class Adds extends Plain { public function __toString(): string { return "adds"; } }
return [new Own(), new Inherits(), new CallsParent(), new Keeps(), new Adds()];' . ' //' . $argc;
$all = eval($code);
function viaMixed(mixed $m): string { return "$m" . (string) $m; }
function viaStringable(Stringable $m): string { echo $m, ","; return "$m" . (string) $m . $m->__toString(); }
function viaParent(Nat $m): string { echo $m, ","; return "$m" . (string) $m . $m->__toString(); }
function viaNullable(?Nat $m): string { return $m->__toString() . $m?->__toString(); }
function viaString(string $m): string { return $m; }
function viaPlain(Plain $m): string { return "$m"; }
function store(Slot $slot, mixed $m): void { $slot->text = $m; }
foreach ($all as $r) {
    echo $r, "|$r|", (string) $r, "|", strlen($r), "|";
    echo sprintf("%s-%6s", $r, $r), "|", implode(",", [$r, $r]), "|", $r . "", "|";
    echo viaMixed($r), "|", viaStringable($r), "|", viaString($r), "|";
    if ($r instanceof Nat) {
        $slot = new Slot();
        store($slot, $r);
        echo viaParent($r), "|", viaNullable($r), "|", $slot->text;
    }
    if ($r instanceof Plain) { echo viaPlain($r); }
    echo "\n";
}
echo viaParent(new Nat()), "\n";
unset($all, $r, $slot);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let nat_line = |text: &str| {
        let len = text.len();
        format!(
            "{text}|{text}|{text}|{len}|{text}-{text:>6}|{text},{text}|{text}|{text}{text}|\
             {text},{text}{text}{text}|{text}|{text},{text}{text}{text}|{text}{text}|{text}\n"
        )
    };
    let expected = [
        nat_line("ownX"),
        nat_line("ownX"),
        nat_line("nat+"),
        nat_line("nat"),
        "adds|adds|adds|4|adds-  adds|adds,adds|adds|addsadds|adds,addsaddsadds|adds|adds\n".into(),
        "nat,natnatnat\n".into(),
    ]
    .concat();
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An exception thrown by the override reaches the native `catch`, and a class without a
/// conversion is reported under its eval name.
#[test]
fn test_eval_tostring_override_errors_reach_native_catch() {
    let source = r#"<?php
class Nat { public function __toString(): string { return "nat"; } }
class Plain {}
$all = eval('class Throws extends Nat { public function __toString(): string { throw new LogicException("boom"); } }
class NoString extends Plain {}
return [new Throws(), new NoString()]; //' . $argc);
function viaMixed(mixed $m): string { return "$m"; }
function viaParent(Nat $m): string { return "$m"; }
function viaEcho(Nat $m): void { echo $m; }
function viaPlain(Plain $m): string { return "$m"; }
try { echo viaMixed($all[0]); } catch (LogicException $e) { echo $e->getMessage(), "|"; }
try { echo viaParent($all[0]); } catch (LogicException $e) { echo $e->getMessage(), "|"; }
try { viaEcho($all[0]); } catch (LogicException $e) { echo $e->getMessage(), "|"; }
try { echo viaMixed($all[1]); } catch (Error $e) { echo $e->getMessage(), "|"; }
try { echo viaPlain($all[1]); } catch (Error $e) { echo $e->getMessage(), "|"; }
unset($all, $e);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, concat!(
        "boom|boom|boom|",
        "Object of class NoString could not be converted to string|",
        "Object of class NoString could not be converted to string|",
    ));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `unserialize()`'s `allowed_classes` and `exit()` convert through their own helpers.
#[test]
fn test_eval_tostring_overrides_win_in_unserialize_and_exit() {
    let out = compile_and_run(r#"<?php
class Nat { public function __toString(): string { return "Missing"; } }
$own = eval('class Own extends Nat { public function __toString(): string { return "stdClass"; } }
return new Own(); //' . $argc);
echo get_class(unserialize('O:8:"stdClass":0:{}', ["allowed_classes" => [$own]])), "|";
exit($own);
"#);
    assert_eq!(out, "stdClass|stdClass");
}

/// Eval subclasses of a builtin or compiled exception use their own conversion, and the
/// inherited builtin one prints the eval class name and the previous exceptions, including one of
/// a compiled user class.
#[test]
fn test_eval_throwable_tostring_uses_the_eval_class() {
    let source = r#"<?php
class MyEx extends Exception { public function __toString(): string { return "my:" . $this->getMessage(); } }
class Compiled extends Exception {}
function viaThrowable(Throwable $x): string { return "$x" . $x->__toString(); }
function viaException(Exception $x): string { echo $x, ","; return (string) $x; }
function viaMyEx(MyEx $x): string { return "$x" . $x->__toString(); }
$all = eval('class Own extends RuntimeException { public function __toString(): string { return "own:" . $this->getMessage(); } }
class OwnMy extends MyEx { public function __toString(): string { return "ownmy:" . parent::__toString(); } }
class Bare extends RuntimeException {}
class Wraps extends RuntimeException { public function __toString(): string { return "<" . parent::__toString() . ">"; } }
return [new Own("a"), new OwnMy("b"), new Bare("c", 0, new Compiled("root", 0, new DomainException("deep"))), new Wraps("d")]; //' . $argc);
echo viaThrowable($all[0]), "|", viaException($all[0]), "|";
echo viaThrowable($all[1]), "|", viaMyEx($all[1]), "|", viaMyEx(new MyEx("n")), "\n";
echo $all[2], "\n", viaException($all[3]), "\n";
unset($all);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let trace = "\nStack trace:\n#0 {main}";
    assert_eq!(out.stdout, format!(
        "own:aown:a|own:a,own:a|ownmy:my:bownmy:my:b|ownmy:my:bownmy:my:b|my:nmy:n\n\
         DomainException: deep{trace}\n\nNext Compiled: root{trace}\n\nNext Bare: c{trace}\n<Wraps: d{trace}>,<Wraps: d{trace}>\n"
    ));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The uncaught-exception report names an eval class, not its compiled parent, for the thrown
/// exception and for its previous one.
#[test]
fn test_uncaught_report_names_the_eval_exception_class() {
    let out = compile_and_run_capture_raw(r#"<?php
$e = eval('class Inner extends LogicException {} class Outer extends RuntimeException {}
return new Outer("outer", 0, new Inner("inner")); //' . $argc);
throw $e;
"#);
    assert_eq!(out.status.code(), Some(255), "stdout={} stderr={}", out.stdout, out.stderr);
    assert!(out.stdout.contains("Fatal error: Uncaught Inner: inner"), "{}", out.stdout);
    assert!(out.stdout.contains("Next Outer: outer"), "{}", out.stdout);
}

/// A typed property with a `string` member converts an eval class that ADDS `__toString()` to a
/// compiled parent without one, and refuses an eval class without it under its own name.
#[test]
fn test_eval_added_tostring_converts_in_typed_properties() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Plain {}
class Holder { public string $s = "old"; public ?string $n = "old"; public string|int $u = "old"; }
$all = eval('class Adds extends Plain { public function __toString(): string { return "ad" . strtolower("DS"); } }
class Child extends Adds {}
class Lone { public function __toString(): string { return "lo" . strtolower("NE"); } }
class Bare extends Plain {}
class Throws extends Plain { public function __toString(): string { throw new LogicException("boom"); } }
return [new Adds(), new Child(), new Lone(), new Bare(), new Throws(), new Plain()]; //' . $argc);
function storeS(Holder $h, mixed $v): void { $h->s = $v; }
function storeN(Holder $h, mixed $v): void { $h->n = $v; }
function storeU(Holder $h, mixed $v): void { $h->u = $v; }
foreach ($all as $v) {
    $h = new Holder();
    try { storeS($h, $v); } catch (Throwable $e) { echo $e->getMessage(), "|"; }
    try { storeN($h, $v); } catch (Throwable $e) { echo $e->getMessage(), "|"; }
    try { storeU($h, $v); } catch (Throwable $e) { echo $e->getMessage(), "|"; }
    echo $h->s, ",", $h->n, ",", $h->u, "\n";
}
$h->s = eval('return new Adds(); //' . $argc);
$h->u = eval('return new Adds(); //' . $argc);
echo $h->s, $h->u;
unset($all, $v, $h, $e);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let refused = |class: &str| {
        format!(
            "Cannot assign {class} to property Holder::$s of type string|\
             Cannot assign {class} to property Holder::$n of type ?string|\
             Cannot assign {class} to property Holder::$u of type string|int|old,old,old\n"
        )
    };
    let expected = format!(
        "adds,adds,adds\nadds,adds,adds\nlone,lone,lone\n{}boom|boom|boom|old,old,old\n{}addsadds",
        refused("Bare"),
        refused("Plain"),
    );
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A union stores the object itself when the eval class satisfies one of its class members, also
/// an interface only the eval class implements, and converts it to a string otherwise.
#[test]
fn test_eval_added_tostring_keeps_exact_union_members() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Plain {}
class Holder {
    public Plain|string $p = "old"; public Countable|string $c = "old"; public Stringable|string $t = "old";
}
$all = eval('class Adds extends Plain { public function __toString(): string { return "adds"; } }
class Counts extends Adds implements Countable { public function count(): int { return 3; } }
class Lone { public function __toString(): string { return "lone"; } }
return [new Adds(), new Counts(), new Lone()]; //' . $argc);
function store(Holder $h, mixed $v): void { $h->p = $v; $h->c = $v; $h->t = $v; }
function show(mixed $v): string { return is_object($v) ? "object " . get_class($v) : "string " . $v; }
foreach ($all as $v) {
    $h = new Holder();
    store($h, $v);
    echo show($h->p), ",", show($h->c), ",", show($h->t), "\n";
}
unset($all, $v, $h);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, concat!(
        "object Adds,string adds,object Adds\n",
        "object Counts,object Counts,object Counts\n",
        "string lone,string lone,object Lone\n",
    ));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The `assert()` fixture body both `strict_types` modes run: a borrowed and an owned
/// description cell, for a failed and a passed assertion.
const ASSERT_DESCRIPTIONS: &str = r#"
class Plain {}
$all = eval('class Adds extends Plain { public function __toString(): string { return "ad" . strtolower("DS"); } }
class Lone { public function __toString(): string { return "lone"; } }
class Bare extends Plain {}
class Throws extends Plain { public function __toString(): string { throw new LogicException("boom"); } }
return [new Adds(), new Lone(), new Bare(), new Throws(), new Plain()]; //' . $argc);
function viaMixed(bool $ok, mixed $d): void { assert($ok, $d); }
function viaPlain(bool $ok, Plain $d): void { assert($ok, $d); }
function report(Throwable $e): void {
    echo str_replace("assert(): Argument #2 (\$description) must be of type Throwable|string|null, ", "", $e->getMessage()), "|";
}
foreach ($all as $v) {
    try { viaMixed(false, $v); } catch (Throwable $e) { report($e); }
    try { viaMixed(true, $v); echo "passed|"; } catch (Throwable $e) { report($e); }
    if ($v instanceof Plain) { try { viaPlain(false, $v); } catch (Throwable $e) { report($e); } }
}
unset($all, $v, $e);
"#;

/// `assert()` converts a description whose eval class adds `__toString()`, and refuses one
/// without it under the eval class's name.
#[test]
fn test_eval_added_tostring_converts_in_assert_descriptions() {
    let out = compile_and_run_with_heap_debug(&format!("<?php{ASSERT_DESCRIPTIONS}"));
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, concat!(
        "adds|passed|adds|lone|passed|Bare given|Bare given|Bare given|",
        "boom|boom|boom|Plain given|Plain given|Plain given|",
    ));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Under `strict_types` `assert()` refuses every object description, still by its eval name.
#[test]
fn test_strict_assert_names_the_eval_class_of_a_description() {
    let out = compile_and_run_with_heap_debug(&format!(
        "<?php declare(strict_types=1);{ASSERT_DESCRIPTIONS}"
    ));
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, concat!(
        "Adds given|Adds given|Adds given|Lone given|Lone given|Bare given|Bare given|Bare given|",
        "Throws given|Throws given|Throws given|Plain given|Plain given|Plain given|",
    ));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Dynamic eval compares native and eval objects with strings and catches their exceptions.
#[test]
fn test_eval_object_string_comparison() {
    let source = r#"<?php
class A { function __construct(private string $v = 'x') {} function __toString(): string { return $this->v; } }
class T { function __toString(): string { throw new RuntimeException('boom'); } }
class P {}
$c = $argc > 0 ? '
$a = new A; var_dump($a == "x", "x" == $a, $a != "x", $a < "y", $a >= "y", $a <=> "x", "a" <=> $a, new P == "x", new P <=> "x", "x" < new P);
foreach (["==", "<", "<=>"] as $i) { try { $r = match($i) { "==" => new T == "x", "<" => new T < "x", "<=>" => "x" <=> new T }; echo "bad"; } catch (RuntimeException $e) { echo $e->getMessage(), $i, "\n"; } }
class E1 { function __toString(): string { return "10"; } } var_dump(new E1 == "1e1", new E1 <=> "9");
switch (new A) { case "q": echo "q"; break; case "x": echo "hit\n"; break; }
return new E1;' : '';
$o = eval($c);
function h(mixed $o, mixed $s): void { var_dump($o == $s, $s <=> $o); }
h($o, '10');
"#;
    assert_eq!(compile_and_run(source), r#"bool(true)
bool(true)
bool(false)
bool(true)
bool(false)
int(0)
int(-1)
bool(false)
int(1)
bool(true)
boom==
boom<
boom<=>
bool(true)
int(1)
hit
bool(true)
int(0)
"#);
}

/// Every eval operation that compares values catches an exception from a native or an eval
/// `__toString()`, directly and inside arrays and objects.
#[test]
fn test_eval_comparison_builtins_catch_string_conversion_exceptions() {
    let source = r#"<?php
class A { function __construct(private string $v = 'x') {} function __toString(): string { return $this->v; } }
class T { function __toString(): string { throw new RuntimeException('native'); } }
class Box { public function __construct(public mixed $v) {} }
$c = $argc > 0 ? '
class ET { function __toString(): string { throw new LogicException("eval"); } }
function attempt(string $n, callable $f): void { try { $r = $f(); echo $n, " bad\n"; } catch (Exception $e) { echo $n, " ", get_class($e), " ", $e->getMessage(), "\n"; } }
foreach ([new T, new ET] as $t) {
  attempt("min", function () use ($t) { return min($t, "a" . "b"); });
  attempt("max", function () use ($t) { return max("ab", "b", $t); });
  attempt("clamp", function () use ($t) { return clamp($t, "a", "c"); });
  attempt("bound", function () use ($t) { return clamp("b", "a", $t); });
  attempt("array", function () use ($t) { return [1, $t] == [1, "x"]; });
  attempt("hash", function () use ($t) { return ["k" => "x"] == ["k" => $t]; });
  attempt("deep", function () use ($t) { return [[$t]] != [["x"]]; });
  attempt("object", function () use ($t) { return new Box($t) == new Box("x"); });
  attempt("in_array", function () use ($t) { return in_array([$t], [["x"]]); });
  attempt("search", function () use ($t) { return array_search(["x"], [[$t]]); });
  attempt("switch", function () use ($t) { switch ([$t]) { case ["x"]: return 1; } return 2; });
  attempt("sort", function () use ($t) { $a = ["b", $t, "a"]; sort($a); return $a; });
  attempt("rsort", function () use ($t) { $a = ["b", $t, "a"]; rsort($a); return $a; });
  attempt("asort", function () use ($t) { $a = ["b", $t, "a"]; asort($a); return $a; });
  attempt("arsort", function () use ($t) { $a = ["b", $t, "a"]; arsort($a); return $a; });
}
var_dump([1, new A] == [1, "x"], ["x"] == [new A], [new A] == ["y"], new Box(new A) == new Box("x"), [1, 2] == ["1", "2"], ["a" => 1, "b" => 2] == ["b" => 2, "a" => 1], [] == false, null == []);
var_dump(min("b", new A("a")) instanceof A, (string) max("b", new A("c")), (string) clamp(new A("q"), "a", "f"));
' : '';
eval($c);
"#;
    assert_eq!(compile_and_run(source), r#"min RuntimeException native
max RuntimeException native
clamp RuntimeException native
bound RuntimeException native
array RuntimeException native
hash RuntimeException native
deep RuntimeException native
object RuntimeException native
in_array RuntimeException native
search RuntimeException native
switch RuntimeException native
sort RuntimeException native
rsort RuntimeException native
asort RuntimeException native
arsort RuntimeException native
min LogicException eval
max LogicException eval
clamp LogicException eval
bound LogicException eval
array LogicException eval
hash LogicException eval
deep LogicException eval
object LogicException eval
in_array LogicException eval
search LogicException eval
switch LogicException eval
sort LogicException eval
rsort LogicException eval
asort LogicException eval
arsort LogicException eval
bool(true)
bool(true)
bool(false)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
string(1) "c"
string(1) "f"
"#);
}

/// Eval applies PHP's loose equality table to every pair of value kinds, including arrays,
/// objects and nested elements. The values and searches come from php-src
/// `Zend/tests/compare_001_64bit.phpt` and `ext/standard/tests/array/{in_array,array_search}_variation3.phpt`,
/// extended with objects that convert to strings.
#[test]
fn test_eval_loose_equality_matrix() {
    let source = r#"<?php
class test {}
class A { function __construct(private string $v) {} function __toString(): string { return $this->v; } }
$c = $argc > 0 ? '
$a = [[1,2,3], "", 1, 2.5, 0, "string", "123", "2.5", null, true, false, new test, new test, new stdClass, [], PHP_INT_MIN, (string) PHP_INT_MIN, new A("123"), new A("string"), [1, 2, new A("3")]];
set_error_handler(function () { return true; });
foreach ($a as $x) { foreach ($a as $y) { echo $x == $y ? "=" : "."; } echo "\n"; }
$sub = ["one", [1, 2 => "two", "three" => 3], 4 => "four", "five" => 5, ["", "i"]];
var_dump(in_array("four", $sub), in_array(3, $sub[1]), in_array(["", "i"], $sub));
var_dump(array_search("four", $sub), array_search(3, $sub[1]), array_search(["", "i"], $sub));

' : '';
eval($c);
"#;
    assert_eq!(compile_and_run(source), r#"=........=..........
.=......=.=.........
..=......=.===...==.
...=...=.=..........
....=...=.=.........
.....=...=........=.
......=..=.......=..
...=...=.=..........
.=..=...=.=...=.....
=.==.===.=.===.=====
.=..=...=.=...=.....
..=......=.==.......
..=......=.==.......
..=......=...=......
........=.=...=.....
.........=.....==...
.........=.....==...
..=...=..=.......=..
..=..=...=........=.
.........=.........=
bool(true)
bool(true)
bool(true)
int(4)
string(5) "three"
int(5)
"#);
}

/// `==` between objects inside eval requires the same eval class, not only the native class
/// that stores both, and matches dynamic properties by name whatever their order. Each letter
/// is the answer of one comparison, with PHP 8.3 as the reference.
#[test]
fn test_eval_object_equality_uses_class_and_property_names() {
    let source = r#"<?php
error_reporting(0);
set_error_handler(function () { return true; });
class P { public $a = 1; }
class P2 extends P {}
class N { private $z; function __construct(mixed $z) { $this->z = $z; } }
$c = $argc > 0 ? '$o1 = new stdClass; $o1->x=1;
$o2=new stdClass; $o2->x=1;
$s1 = new stdClass; $s1->k1 = 1; $s1->k2 = "b";
$s2 = new stdClass; $s2->k2 = "b"; $s2->k1 = 1;
$s3 = new stdClass; $s3->k2 = "b"; $s3->kz = 1;
$i1 = new stdClass; $i1->{"5"} = 1;
$i2 = new stdClass; $i2->{"6"} = 1;
$i3 = new stdClass; $i3->{"5"} = "1";
$n1 = new stdClass; $n1->{"x"} = null;
$n2 = new stdClass; $n2->{"y"} = null;
$p1 = new P;
$p2 = new P;
$p3 = new P2;class A { public $x = 1; }
class B { public $x = 1; }
class C1 extends P {}
class C2 extends P {}
class E {}
class F {}
class SC { public static $s = 1; const K = 2; public $v = [1, 2]; }
class R { private $p; function __construct($p) { $this->p=$p; } }
class R2 extends R { public $p = 5; }
class U { public int $u; public $w = 1; }
enum E1 { case A; case B; }
enum E2 { case A; } $a=new A;
$b=new B;
$a2=new A;
$a3=new A; $a3->x=2;
$f = new A; $f->dyn = 1;
$q = new SC;
$r = new SC; $r->v[] = 3;
$u = new U;
$u2 = new U; $u2->u = 1;
$u3 = new U; $u3->u = 1;
$g = clone $f;
$g2 = new A; $g2->dyn = null;
$g3 = new A; $g3->other = 1;
$cl = function () { return 1; };
$cm = function () { return 1; };
echo ($a==$b) ? "y" : "n";
echo ($a==$a2) ? "y" : "n";
echo ($a==$a3) ? "y" : "n";
echo ($a==$a) ? "y" : "n";
echo (new C1==new C2) ? "y" : "n";
echo (new C1==new C1) ? "y" : "n";
echo (new C1==$p1) ? "y" : "n";
echo (new E==new F) ? "y" : "n";
echo (new E==new E) ? "y" : "n";
echo ([$a]==[$b]) ? "y" : "n";
echo ([$a]==[$a2]) ? "y" : "n";
echo (new E == new stdClass) ? "y" : "n";
echo (new R(1)==new R(1)) ? "y" : "n";
echo (new R(1)==new R(2)) ? "y" : "n";
echo (new R(new R(1))==new R(new R("1"))) ? "y" : "n";
echo (new R2(1)==new R2(1)) ? "y" : "n";
echo (new R2(1)==new R2(2)) ? "y" : "n";
echo (in_array($b, [$a])) ? "y" : "n";
echo (in_array($a2, [$a])) ? "y" : "n";
echo (in_array($a3,[$a])) ? "y" : "n";
echo (array_search($b, [1, $b, $a])) ? "y" : "n";
echo ($f == $a) ? "y" : "n";
echo ($a == $f) ? "y" : "n";
echo ($f==$g) ? "y" : "n";
echo ($f==$g2) ? "y" : "n";
echo ($f==$g3) ? "y" : "n";
echo ($o1==$a) ? "y" : "n";
echo ($q == $r) ? "y" : "n";
echo (new SC == $q) ? "y" : "n";
echo ($p1 == new C1) ? "y" : "n";
echo (new R($a)==new R($b)) ? "y" : "n";
echo (new R($a)==new R($a2)) ? "y" : "n";
echo ($u==$u2) ? "y" : "n";
echo ($u2==$u3) ? "y" : "n";
echo ($u==new U) ? "y" : "n";
echo (E1::A==E1::A) ? "y" : "n";
echo (E1::A==E1::B) ? "y" : "n";
echo (E1::A==E2::A) ? "y" : "n";
echo ($cl==$cm) ? "y" : "n";
echo ($cl==$cl) ? "y" : "n";
echo ($f==$s1) ? "y" : "n";
echo ($a != $b) ? "y" : "n";
echo ($o1==$o2) ? "y" : "n";
echo ($s1==$s2) ? "y" : "n";
echo ($s2==$s1) ? "y" : "n";
echo ($s1==$s3) ? "y" : "n";
echo ($i1==$i2) ? "y" : "n";
echo ($i1==$i3) ? "y" : "n";
echo ($n1==$n2) ? "y" : "n";
echo ($o1==$i1) ? "y" : "n";
echo ($p1==$p2) ? "y" : "n";
echo ($p1==$p3) ? "y" : "n";
echo ($s1!=$s2) ? "y" : "n";
echo ($o1==$s1) ? "y" : "n";
echo ($s1==$o1) ? "y" : "n";
echo (new N(1)==new N(1)) ? "y" : "n";
echo (new N(1)==new N(2)) ? "y" : "n";
echo ([$s1]==[$s2]) ? "y" : "n";' : '';
eval($c);
"#;
    assert_eq!(compile_and_run(source), "nynynynnynynynyynnynnnnynnnnynnynyyynnnynyyyynnynnynnnnyny");
}

/// `switch`, `in_array()` and `array_search()` in eval own the values they compare, so a
/// `__toString()` that replaces the source variables cannot free them, and nothing leaks on a
/// match, a miss, a return or an exception.
#[test]
fn test_eval_switch_and_search_own_their_operands() {
    let source = r#"<?php
class NC { function __toString(): string { global $s, $h; $s = str_repeat('x', 2); $h = [str_repeat('w', 90)]; $t = [str_repeat('q', 1), str_repeat('v', 9)]; return 'xx'; } }
class NT { function __toString(): string { throw new RuntimeException('t'); } }
$n = $argc * 3; $m = 'all';
$c = $argc > 0 ? 'class C { function __toString(): string { global $s, $h; $s = str_repeat("x", 2); $h = [str_repeat("w", 90)]; $t = str_repeat("q", 2); return "xx"; } }
function run($o, $m) { global $s, $h;
  if ($m == "all" || $m == "sw") { $s = "x" . strrev("x"); switch ($s) { case "a": echo "bad"; break; case $o: echo "hit", strlen($s), " "; break; default: echo "miss "; } }
  if ($m == "all" || $m == "in") { $s = "x" . strrev("x"); echo in_array($s, ["a", $o, "b"]) ? "in" : "out", strlen($s), " "; $s = "xx"; echo array_search($s, ["p" => "a", "q" => $o]), " "; }
  if ($m == "all" || $m == "ha") { $h = ["a", $o, "x" . strrev("x"), "k"]; echo array_search("k", $h), " "; }
}
function r($o) { switch ($o) { case "xx": return "ret"; default: return "def"; } }
function t($v) { switch ($v) { case "a": break; case new NT: echo "no"; } }
for ($i = 0; $i < $n; $i++) { run(new C, $m); run(new NC, $m); if ($m == "all" || $m == "r") echo r(new NC), r("yy" . strrev("y")), " "; try { if ($m == "all" || $m == "t") t("x" . strrev("x")); } catch (RuntimeException $e) { echo $e->getMessage(); }
  echo "\n"; }' : '';
eval($c);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"hit2 in2 q 3 hit2 in2 q 3 retdef t
hit2 in2 q 3 hit2 in2 q 3 retdef t
hit2 in2 q 3 hit2 in2 q 3 retdef t
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A dynamic property with an empty name takes part in object equality like any other name.
#[test]
fn test_object_equality_compares_empty_property_names() {
    let source = r#"<?php
$c = $argc > 0 ? '$a = new stdClass; $a->{""} = 1; $b = new stdClass; $b->{""} = 1; $d = new stdClass; $d->{""} = 2; $e = new stdClass; $e->{"0"} = 1; $f = new stdClass; $f->z = 1; $f->{""} = 1; $g = new stdClass; $g->{""} = 1; $g->z = 1; echo json_encode([$a == $b, $a == $d, $a == $e, $a == $f, $f == $g, in_array($b, [$a])]);' : '';
eval($c);
$a = new stdClass; $a->{""} = 1; $b = new stdClass; $b->{""} = 1; $d = new stdClass; $d->{""} = 2; $e = new stdClass; $e->{"0"} = 1; $f = new stdClass; $f->z = 1; $f->{""} = 1; $g = new stdClass; $g->{""} = 1; $g->z = 1; echo json_encode([$a == $b, $a == $d, $a == $e, $a == $f, $f == $g, in_array($b, [$a])]);
"#;
    assert_eq!(compile_and_run(source), "[true,false,false,false,true,true][true,false,false,false,true,true]");
}
