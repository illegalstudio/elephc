//! Purpose:
//! Checks `isset()` and `empty()` on subscripts whose receiver is only known at run time to be
//! an `ArrayAccess` object: `mixed`, untyped and partly-object union slots.
//!
//! Called from:
//! - The Core class codegen integration tests.
//!
//! Key details:
//! - Expected output was taken from PHP; the probe class prints every accessor call.
//! - Every fixture also requires a clean heap-debug run.
//! - The SimpleXML and ResourceBundle cases need their managed native packages.

use crate::support::*;

/// The probing class shared by the fixtures: `?` marks `offsetExists`, `<` marks `offsetGet`.
const PROBE: &str = r#"<?php
class RtProbe implements ArrayAccess {
    public function __construct(private array $d = []) {}
    public function offsetExists(mixed $o): bool { echo "?", $o, " "; return array_key_exists($o, $this->d); }
    public function offsetGet(mixed $o): mixed { echo "<", $o, " "; return $this->d[$o]; }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
function b(bool $v): void { echo $v ? "T " : "F "; }
"#;

/// Compiles the probe class plus `body`, and checks its output and a leak-free exit.
fn assert_probe(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("{PROBE}{body}"));
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `isset()` asks only `offsetExists`; `empty()` reads the value only when it said yes.
#[test]
fn test_core_array_access_isset_empty_runtime_receiver_kinds() {
    assert_probe(r#"
function m(mixed $p, $k): void { b(isset($p[$k])); b(empty($p[$k])); echo "\n"; }
function u($p, $k) { b(isset($p[$k])); b(empty($p[$k])); echo "\n"; }
function un(RtProbe|array|string|null $p, $k): void { b(isset($p[$k])); b(empty($p[$k])); echo "\n"; }
function lit(mixed $p): void { b(isset($p["a"], $p["q"])); b(empty($p["a"])); echo "\n"; }
$d = ["a" => 5, "z" => 0, "n" => null];
foreach (["a", "z", "n", "q"] as $k) { m(new RtProbe($d), $k); u(new RtProbe($d), $k); un(new RtProbe($d), $k); }
lit(new RtProbe($d));
unset($d);
"#, concat!(
        "?a T ?a <a F \n?a T ?a <a F \n?a T ?a <a F \n",
        "?z T ?z <z T \n?z T ?z <z T \n?z T ?z <z T \n",
        "?n T ?n <n T \n?n T ?n <n T \n?n T ?n <n T \n",
        "?q F ?q T \n?q F ?q T \n?q F ?q T \n",
        "?a ?q F ?a <a F \n",
    ));
}

/// Arrays, strings, null and scalars in the same slots keep their silent element read.
#[test]
fn test_core_array_access_isset_empty_runtime_slots_keep_native_values() {
    assert_probe(r#"
function m(mixed $p, $k): void { b(isset($p[$k])); b(empty($p[$k])); }
function un(RtProbe|array|string|null $p, $k): void { b(isset($p[$k])); b(empty($p[$k])); echo "| "; }
$d = ["a" => 5, "z" => 0, "n" => null, 3 => "three"];
foreach (["a", "z", "n", "q", 3, "3"] as $k) { m($d, $k); un($d, $k); }
echo "\n";
foreach ([0, 1, 9, -1, "1", "x"] as $k) { m("a0c", $k); un("a0c", $k); }
echo "\n";
m(null, "a"); un(null, "a"); m(5, "a"); m(1.5, 0); m(true, 0); m([1, 0], 1); m([1, 0], 7);
echo "\n";
unset($d);
"#, concat!(
        "T F T F | T T T T | F T F T | F T F T | T F T F | T F T F | \n",
        "T F T F | T T T T | F T F T | T F T F | T T T T | F T F T | \n",
        "F T F T | F T F T F T T T F T \n",
    ));
}

/// Property, call-result, element and `?->` receivers take the same route, evaluating receiver
/// and key once and in PHP's order; an uninitialized typed property reads as null.
#[test]
fn test_core_array_access_isset_empty_runtime_receiver_places() {
    assert_probe(r#"
class RtHolder { public mixed $m; public RtProbe|array $u; public static mixed $s = null; public static ?RtProbe $n = null; }
function make(): mixed { echo "make "; return new RtProbe(["a" => 1]); }
function key1(string $k): string { echo "key "; return $k; }
function chain(?RtHolder $h): void { b(isset($h?->m["a"])); b(empty($h?->m["q"])); echo "\n"; }
$h = new RtHolder();
b(isset($h->m["a"])); b(empty($h->m["a"])); b(isset($h->u["a"])); b(empty($h->u["a"])); echo "\n";
$h->m = make(); $h->u = new RtProbe(["a" => 1]); RtHolder::$s = $h->m; RtHolder::$n = new RtProbe(["a" => 1]); echo "\n";
b(isset($h->m["a"])); b(empty($h->m["q"])); b(isset($h->u["q"])); b(empty($h->u["a"])); echo "\n";
b(isset(RtHolder::$s["a"])); b(empty(RtHolder::$s["q"])); b(isset(RtHolder::$n["q"])); b(empty(RtHolder::$n["q"])); echo "\n";
b(isset(make()[key1("a")])); b(empty(make()[key1("a")])); b(empty(make()[key1("q")])); echo "\n";
$list = ["o" => new RtProbe(["in" => ["x" => 1, "y" => null]]), "i" => 1];
b(isset($list["o"]["in"]["x"])); b(isset($list["o"]["in"]["y"])); b(empty($list["o"]["q"]["y"])); b(isset($list["i"]["q"])); echo "\n";
chain($h); chain(null);
RtHolder::$s = null; RtHolder::$n = null;
unset($h, $list);
"#, concat!(
        "F T F T \nmake \n?a T ?q T ?q F ?a <a F \n?a T ?q T ?q F ?q T \n",
        "make key ?a T make key ?a <a F make key ?q T \n",
        "?in <in T ?in <in F ?q T F \n?a T ?q T \nF T \n",
    ));
}

/// The object that answered `offsetExists` also answers `offsetGet` and dies with the
/// expression, a key reassigning a variable receiver runs before it is read, and a throw from
/// an accessor or from the key leaks neither operand.
#[test]
fn test_core_array_access_isset_empty_runtime_receiver_lifetimes() {
    assert_probe(r#"
class RtSwap implements ArrayAccess {
    public function offsetExists(mixed $o): bool { global $g; echo "swap "; $g = null; return true; }
    public function offsetGet(mixed $o): mixed { echo "read "; return "0"; }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
    public function __destruct() { echo "gone "; }
}
class RtThrow implements ArrayAccess {
    public function offsetExists(mixed $o): bool { if ($o === "e1") throw new Exception("exists"); return true; }
    public function offsetGet(mixed $o): mixed { throw new Exception("get"); }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
function swap(): void { global $g; b(empty($g["a"])); $g = new RtSwap(); b(isset($g["a"])); echo "\n"; }
function reassign(mixed $p): void { b(isset($p[($p = new RtProbe(["b" => 1])) ? "b" : "c"])); echo "\n"; }
function boom(): string { throw new Exception("key"); }
function fresh(): mixed { return new RtProbe(["a" => 1]); }
function throwing(mixed $p, int $n): void {
    try { b(isset($p["e" . $n])); } catch (Exception $e) { echo $e->getMessage(), " "; }
    try { b(empty($p["e" . $n])); } catch (Exception $e) { echo $e->getMessage(), " "; }
    try { b(isset($p[boom()])); } catch (Exception $e) { echo $e->getMessage(), " "; }
    try { b(empty(fresh()[boom()])); } catch (Exception $e) { echo $e->getMessage(), " "; }
    echo "\n";
}
$g = new RtSwap();
swap();
reassign(new RtProbe(["c" => 1]));
throwing(new RtThrow(), 1);
throwing(new RtThrow(), 2);
"#, "swap read gone T swap gone T \n?b T \nexists exists key key \nT get key key \n");
}

/// Internal storage behind `mixed`: a null held by an `ArrayObject` or `ArrayIterator` is not
/// set unless the class overrides `offsetExists`, and list, map and object stores answer
/// through their own `offsetExists` instead of throwing from `offsetGet`.
#[test]
fn test_core_array_access_isset_empty_runtime_internal_storage() {
    assert_probe(r#"
class RtStore extends ArrayObject { public function offsetExists(mixed $k): bool { echo "own "; return $k !== "no"; } }
class RtStoreChild extends RtStore {}
function m(mixed $p, mixed $k): void { b(isset($p[$k])); b(empty($p[$k])); echo "| "; }
$d = ["a" => 5, "n" => null];
foreach (["a", "n", "no"] as $k) { m(new ArrayObject($d), $k); m(new ArrayIterator($d), $k); m(new RtStoreChild($d), $k); echo "\n"; }
$list = new SplDoublyLinkedList(); $list->push(1); $list->push(null);
m($list, 0); m($list, 1); m($list, 9);
$fixed = new SplFixedArray(2); $fixed[0] = 1;
m($fixed, 0); m($fixed, 1); m($fixed, 9); echo "\n";
$o = new stdClass(); $weak = new WeakMap(); $weak[$o] = 1; $set = new SplObjectStorage(); $set[$o] = null;
m($weak, $o); m($weak, new stdClass()); m($set, $o); m($set, new stdClass()); echo "\n";
unset($d, $list, $fixed, $weak, $set, $o);
"#, concat!(
        "T F | T F | own T own F | \nF T | F T | own T own T | \nF T | F T | own F own T | \n",
        "T F | T T | F T | T F | F T | F T | \n",
        "T F | F T | T T | F T | \n",
    ));
}

/// A SimpleXML element behind `mixed` or a union keeps its native container probes, even when
/// its class implements `ArrayAccess`, while a user object beside it is asked `offsetExists`.
#[test]
fn test_core_array_access_isset_empty_runtime_simplexml() {
    if skip_without_xml_native("test_core_array_access_isset_empty_runtime_simplexml") { return; }
    assert_probe(r#"
class RtXml extends SimpleXMLElement implements ArrayAccess {
    public function offsetExists(mixed $o): bool { echo "bad "; return false; }
    public function offsetGet(mixed $o): mixed { echo "bad "; return 5; }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
class RtXmlHolder { public mixed $m; }
function m(mixed $p, $k): void { b(isset($p[$k])); b(empty($p[$k])); echo "| "; }
function un(RtProbe|SimpleXMLElement|array $p, $k): void { b(isset($p[$k])); b(empty($p[$k])); echo "| "; }
$x = new SimpleXMLElement('<r a="1" z="0"><c/></r>');
$d = ["a" => 1, "z" => 0];
foreach (["a", "z", "q"] as $k) {
    m($x, $k); un($x, $k); m(new RtXml('<r a="1" z="0"/>'), $k); m(new RtProbe($d), $k); un(new RtProbe($d), $k); un($d, $k); echo "\n";
}
$h = new RtXmlHolder();
b(isset($h->m["a"])); b(empty($h->m["a"]));
$h->m = $x; b(isset($h->m["a"])); b(empty($h->m["q"]));
$h->m = new RtProbe($d); b(isset($h->m["a"])); b(empty($h->m["q"])); echo "\n";
unset($x, $h, $d);
"#, concat!(
        "T F | T F | T F | ?a T ?a <a F | ?a T ?a <a F | T F | \n",
        "T T | T T | T T | ?z T ?z <z T | ?z T ?z <z T | T T | \n",
        "F T | F T | F T | ?q F ?q T | ?q F ?q T | F T | \n",
        "F T T T ?a T ?q T \n",
    ));
}

