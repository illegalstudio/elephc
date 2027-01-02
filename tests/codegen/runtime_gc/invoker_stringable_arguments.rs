//! Purpose:
//! Verifies that a `Stringable` bound to a `string` parameter through a runtime argument
//! container leaves exactly one owner of its `__toString()` result.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - The descriptor invoker persisted the already owned conversion result a second time, which
//!   stranded one string block per bound object.
//! - `new $class(...$args)` delivers a hash container. A constructor's `string ...$rest` body
//!   reads raw indexed string storage, so the tail must be rebuilt as such, never handed over
//!   as a hash.
//! - Throwing fixtures convert at least one `Stringable` BEFORE the failing argument, so the
//!   exceptional exit has an owned string (or a partially filled tail) to release.
//! - Each fixture binds several times: a stranded block accumulates instead of hiding.

use crate::support::compile_and_run_with_heap_debug;

/// Classes and dynamic call helpers shared by every fixture.
const PRELUDE: &str = r#"<?php
class Text {
    public function __construct(private string $text) {}
    public function __toString(): string { return $this->text . "!"; }
}
class Literal { public function __toString(): string { return "lit"; } }
class Failing { public function __toString(): string { throw new Exception("boom"); } }
class One { public $v; function __construct(string $a) { $this->v = $a; } }
class Two { public $v; function __construct(string $a, string $b = "dflt") { $this->v = $a . "," . $b; } }
class Counted { public $v; function __construct(string $a, int $n) { $this->v = $a . $n; } }
class Tail {
    public $v = "";
    function __construct(string ...$rest) {
        foreach ($rest as $key => $value) { $this->v .= $key . "=" . $value . ","; }
    }
}
class HeadTail {
    public $v;
    function __construct(string $head, string ...$rest) {
        $this->v = $head . "~" . count($rest) . ":" . implode("|", $rest);
    }
}
class Receiver {
    function regular(string $a, string $b) { return $a . $b; }
    function tail(string ...$rest) { return count($rest) . ":" . implode("|", $rest); }
}
function regular(string $a, string $b) { return $a . $b; }
function tail(string $head, string ...$rest) { return $head . ":" . implode("|", $rest); }
function make($class, array $args) { return new $class(...$args); }
function call($callback, array $args) { return call_user_func_array($callback, $args); }
function method($object, $name, array $args) { return $object->$name(...$args); }
"#;

/// Runs one fixture body after the shared prelude and requires its output and a clean heap.
fn assert_clean(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("{PRELUDE}{body}"));
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Positional, named, defaulted and by-reference container entries each bind one owned string.
#[test]
fn test_invoker_stringable_regular_parameters_are_heap_clean() {
    assert_clean(r#"
for ($i = 0; $i < 3; $i++) {
    echo make("One", [new Literal])->v, ";", make("Two", [new Text("a"), new Text("b")])->v, ";";
    echo make("Two", ["b" => new Text("n"), "a" => "m"])->v, ";", make("Two", [new Text("d")])->v, ";";
    $shared = new Text("r");
    $args = [&$shared];
    echo make("One", $args)->v, ";";
    echo call("regular", [new Text("f"), 7]), ";";
    echo method(new Receiver, "regular", [new Text("o"), new Literal]), "\n";
}
"#, &"lit;a!,b!;m,n!;d!,dflt;r!;f!7;o!lit\n".repeat(3));
}

/// A raw `string ...` tail stores each element once, whatever scalar or object produced it.
#[test]
fn test_invoker_stringable_variadic_parameters_are_heap_clean() {
    assert_clean(r#"
for ($i = 0; $i < 3; $i++) {
    echo make("Tail", [new Literal, "x", 12, 34, 1.5, true, new Text("t")])->v, ";";
    echo make("Tail", [])->v, make("HeadTail", [new Text("h")])->v, ";";
    echo make("HeadTail", [new Text("h"), new Text("a"), "b"])->v, ";";
    echo call("tail", [new Text("h"), new Text("a"), 5]), ";";
    echo method(new Receiver, "tail", [new Text("a"), 12, 34, "b"]), "\n";
}
"#, &"0=lit,1=x,2=12,3=34,4=1.5,5=1,6=t!,;h!~0:;h!~2:a!|b;h!:a!|5;4:a!|12|34|b\n".repeat(3));
}

/// A later regular argument that throws or is refused releases the strings already converted.
#[test]
fn test_invoker_stringable_regular_parameters_unwind_heap_clean() {
    assert_clean(r#"
function attempt($class, array $args) {
    try { make($class, $args); echo "bound"; }
    catch (TypeError $e) { echo "type;"; }
    catch (Exception $e) { echo $e->getMessage(), ";"; }
}
for ($i = 0; $i < 3; $i++) {
    attempt("Two", [new Text("a"), new Failing]);
    attempt("Two", ["b" => new Failing, "a" => new Text("a")]);
    attempt("Counted", [new Text("a"), "abc"]);
    try { echo call("regular", [new Text("a"), new Failing]); } catch (Exception $e) { echo "call\n"; }
}
"#, &"boom;boom;type;call\n".repeat(3));
}

/// A throwing tail element releases the head and the partially filled variadic array.
#[test]
fn test_invoker_stringable_variadic_parameters_unwind_heap_clean() {
    assert_clean(r#"
function attempt($class, array $args) {
    try { make($class, $args); echo "bound"; }
    catch (Exception $e) { echo $e->getMessage(), ";"; }
}
for ($i = 0; $i < 3; $i++) {
    attempt("Tail", [new Text("a"), 12, new Failing, new Text("never")]);
    attempt("HeadTail", [new Text("h"), new Text("a"), new Failing]);
    attempt("HeadTail", [new Failing, new Text("a")]);
    try { echo method(new Receiver, "tail", [new Text("a"), new Failing]); }
    catch (Exception $e) { echo "method\n"; }
}
"#, &"boom;boom;boom;method\n".repeat(3));
}

/// Named tails fill a hash that reallocates as it grows: a late throwing element still releases it.
#[test]
fn test_invoker_growing_named_variadic_tail_unwinds_heap_clean() {
    assert_clean(r#"
function attempt($class, array $args) {
    try { echo strlen(make($class, $args)->v), ";"; }
    catch (Exception $e) { echo $e->getMessage(), ";"; }
}
$many = [];
for ($i = 0; $i < 40; $i++) { $many["k$i"] = new Text("v$i"); }
for ($i = 0; $i < 3; $i++) {
    attempt("Tail", $many);
    attempt("Tail", $many + ["z" => new Failing]);
    attempt("Tail", ["x" => new Text("a"), "y" => new Failing, "z" => new Text("never")]);
    echo method(new Receiver, "tail", [new Text("a")]) === "" ? "" : "method", "\n";
}
"#, &"340;boom;boom;method\n".repeat(3));
}

/// Non-string raw tails read the same indexed storage instead of the container's hash.
#[test]
fn test_invoker_dynamic_constructor_scalar_variadics_keep_indexed_storage() {
    assert_clean(r#"
class Ints { public $v = 0; function __construct(int $base, int ...$n) { $this->v = $base; foreach ($n as $x) { $this->v = $this->v * 10 + $x; } } }
class Floats { public $v = 0.0; function __construct(float ...$n) { foreach ($n as $x) { $this->v += $x; } } }
class Flags { public $v = ""; function __construct(bool ...$n) { foreach ($n as $x) { $this->v .= $x ? "T" : "F"; } } }
echo make("Ints", [1, 2, 3])->v, ";", make("Floats", [1.5, 2.25])->v, ";", make("Flags", [true, false])->v;
"#, "123;3.75;TF");
}
