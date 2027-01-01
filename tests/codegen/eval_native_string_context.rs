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
    // The report names the line where `eval(` opens; PHP names the last line of that argument.
    let file = out.stdout.split_once("deep in ").and_then(|(_, rest)| rest.split_once("(7)")).expect(&out.stdout).0;
    let trace = format!(" in {file}(7) : eval()'d code:5\nStack trace:\n#0 {file}(7): eval()\n#1 {{main}}");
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
