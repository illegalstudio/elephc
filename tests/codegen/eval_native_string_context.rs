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
/// inherited builtin one prints the eval class name and the previous exception.
#[test]
fn test_eval_throwable_tostring_uses_the_eval_class() {
    let source = r#"<?php
class MyEx extends Exception { public function __toString(): string { return "my:" . $this->getMessage(); } }
function viaThrowable(Throwable $x): string { return "$x" . $x->__toString(); }
function viaException(Exception $x): string { echo $x, ","; return (string) $x; }
function viaMyEx(MyEx $x): string { return "$x" . $x->__toString(); }
$all = eval('class Own extends RuntimeException { public function __toString(): string { return "own:" . $this->getMessage(); } }
class OwnMy extends MyEx { public function __toString(): string { return "ownmy:" . parent::__toString(); } }
class Bare extends RuntimeException {}
class Wraps extends RuntimeException { public function __toString(): string { return "<" . parent::__toString() . ">"; } }
return [new Own("a"), new OwnMy("b"), new Bare("c", 0, new LogicException("root", 0, new DomainException("deep"))), new Wraps("d")]; //' . $argc);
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
         DomainException: deep{trace}\n\nNext LogicException: root{trace}\n\nNext Bare: c{trace}\n<Wraps: d{trace}>,<Wraps: d{trace}>\n"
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

/// `==`, `in_array()` and `array_search()` against a string run the eval class's own
/// conversion, in compiled code and in eval code, and its exception reaches a native catch.
#[test]
fn test_eval_tostring_overrides_win_in_loose_comparisons() {
    let source = r#"<?php
class Nat { public function __toString(): string { return "nat"; } }
class Plain {}
$all = eval('class Own extends Nat { public function __toString(): string { return "own" . strtolower("X"); } }
class Keeps extends Nat {}
class Adds extends Plain { public function __toString(): string { return "adds"; } }
class Alone { public function __toString(): string { return "alone"; } }
class NoString extends Plain {}
class Throws extends Nat { public function __toString(): string { throw new LogicException("boom"); } }
return [new Own(), new Keeps(), new Adds(), new Alone(), new NoString(), new Throws()]; //' . $argc);
function check(mixed $r, string $s): string {
    return ($s == $r ? "1" : "0") . ($r != $s ? "1" : "0") . (in_array($s, [$r]) ? "1" : "0")
        . (in_array($r, [$s]) ? "1" : "0") . json_encode(array_search($s, [$r]));
}
function typed(Nat $n): string { return ($n == "ownx" ? "1" : "0") . ("nat" == $n ? "1" : "0"); }
foreach ($all as $r) {
    foreach (["ownx", "nat", "adds", "alone"] as $s) {
        try { echo check($r, $s), " "; } catch (LogicException $e) { echo $e->getMessage(), " "; }
    }
    try { echo in_array("nat", [$r]) ? "in" : "out", "\n"; } catch (LogicException $e) { echo "caught\n"; }
}
echo typed($all[0]), typed($all[1]), "\n";
unset($all, $r, $e);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let (hit, miss) = ("10110", "0100false");
    assert_eq!(out.stdout, format!(
        "{hit} {miss} {miss} {miss} out\n{miss} {hit} {miss} {miss} in\n\
         {miss} {miss} {hit} {miss} out\n{miss} {miss} {miss} {hit} out\n\
         {miss} {miss} {miss} {miss} out\nboom boom boom boom caught\n1001\n"
    ));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Loose comparisons that run inside eval code convert compiled and eval-declared objects.
#[test]
fn test_loose_comparisons_inside_eval_convert_objects() {
    let out = compile_and_run(r#"<?php
class Nat { public function __toString(): string { return "nat"; } }
class Boom { public function __toString(): string { throw new LogicException("boom"); } }
class Plain {}
$nat = new Nat(); $boom = new Boom(); $plain = new Plain();
eval('class Own extends Nat { public function __toString(): string { return "own"; } }
foreach ([$nat, new Own(), $plain, $boom] as $r) {
    foreach (["nat", "own"] as $s) {
        try {
            echo $s == $r ? 1 : 0, $r != $s ? 1 : 0, in_array($s, [$r]) ? 1 : 0, json_encode(array_search($s, [$r]));
            switch ($r) { case $s: echo "S"; break; default: echo "D"; }
        } catch (LogicException $e) { echo $e->getMessage(); }
        echo "|";
    }
} //' . $argc);
"#);
    assert_eq!(out, "1010S|010falseD|010falseD|1010S|010falseD|010falseD|boom|boom|");
}

/// Loose comparisons inside eval code release the converted string and every scanned key,
/// element and result, also when the conversion throws.
#[test]
fn test_loose_comparisons_inside_eval_are_heap_clean() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Nat { public function __toString(): string { return "n" . strtolower("AT"); } }
class Boom { public function __toString(): string { throw new LogicException("boom"); } }
$nat = new Nat(); $boom = new Boom();
eval('$hits = 0; $caught = 0;
for ($i = 0; $i < 5; $i++) {
    if ("nat" == $nat && $nat != "own" && in_array("nat", ["q", $nat])) $hits++;
    if (array_search("nat", ["a" => "q", "z" => $nat]) === "z" && in_array("b", ["a", "b"], true)) $hits++;
    try { "nat" == $boom; } catch (LogicException $e) { $caught++; }
    try { in_array("nat", ["q", $boom]); } catch (LogicException $e) { $caught++; }
}
echo $hits, "|", $caught; //' . $argc);
unset($nat, $boom, $e);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "10|10");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `BcMath\Number` compares through its own handler before any string conversion, in compiled
/// and eval code: the two values differ only beyond float precision, so comparing the converted
/// string would wrongly report them equal.
#[test]
fn test_loose_comparisons_inside_eval_keep_internal_comparisons() {
    let out = compile_and_run(r#"<?php
$n = new BcMath\Number("1.00000000000000000000000000001");
$near = "1.00000000000000000000000000002";
$same = "1.000000000000000000000000000010";
function check(mixed $n, string $s): string {
    switch ($n) { case $s: $case = true; break; default: $case = false; }
    return json_encode([$n == $s, $s != $n, in_array($s, [$n]), array_search($n, [$s]), $case]);
}
echo check($n, $near), check($n, $same), "\n";
eval('foreach ([$near, $same] as $s) {
    switch ($n) { case $s: $case = true; break; default: $case = false; }
    echo json_encode([$n == $s, $s != $n, in_array($s, [$n]), array_search($n, [$s]), $case]);
} //' . $argc);
"#);
    let expected = "[false,true,false,false,false][true,false,true,0,true]";
    assert_eq!(out, format!("{expected}\n{expected}"));
}
