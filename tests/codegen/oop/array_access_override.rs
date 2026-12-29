//! Purpose:
//! End-to-end tests for `ArrayAccess` syntax on receivers whose runtime class overrides the
//! methods of their static type, and for the other implicit method calls sharing that path.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the OOP test module.
//!
//! Key details:
//! - Every fixture runs under heap debug: an override may return a value in another shape, so a
//!   wrong target also shows up as a leak or a corrupted heap.
//! - Overrides reached through a retired vtable slot go through their EIR adapter.
//! - Expected output is copied from PHP 8.3.

use super::*;

/// Runs `source` under heap debug and asserts its output and a leak-free exit.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Reads, writes, appends, `isset`, `empty`, `??` and `unset` run the runtime class's methods
/// through parent, nullable, interface and property receivers, with and without overrides.
#[test]
fn test_array_access_operations_dispatch_to_overrides() {
    assert_clean_output(
        r#"<?php
class P implements ArrayAccess {
    function offsetExists($o): bool { echo "P? "; return true; }
    function offsetGet($o): mixed { echo "P< "; return 5; }
    function offsetSet($o, $v): void { echo "P=", var_export($o, true), " "; }
    function offsetUnset($o): void { echo "P- "; }
}
class C extends P {
    function offsetExists($o): bool { echo "C? "; return $o === "ab"; }
    function offsetGet($o): mixed { echo "C< "; return "abc" . $o; }
    function offsetSet($o, $v): void { echo "C=", var_export($o, true), " "; }
    function offsetUnset($o): void { echo "C- "; }
}
class D extends C {}
class E extends D { function offsetGet($o): mixed { echo "E< "; return [$o, 1.5]; } }
interface I extends ArrayAccess {}
class Q extends C implements I {}
class Holder { public P $p; function __construct(P $p) { $this->p = $p; } }
function viaParent(P $p, string $k) {
    echo json_encode($p[$k]), " "; $p[$k] = 1; $p[] = 2; echo json_encode([isset($p[$k]), empty($p[$k]), $p[$k] ?? "none"]), " "; unset($p[$k]); echo "\n";
}
function viaNullable(?P $p, string $k) {
    echo json_encode($p[$k]), " "; $p[$k] = 1; $p[] = 2; echo json_encode([isset($p[$k]), empty($p[$k]), $p[$k] ?? "none"]), " "; unset($p[$k]); echo "\n";
}
function viaInterface(ArrayAccess $p, string $k) {
    echo json_encode($p[$k]), " "; $p[$k] = 1; $p[] = 2; echo json_encode([isset($p[$k]), empty($p[$k]), $p[$k] ?? "none"]), " "; unset($p[$k]); echo "\n";
}
function viaChildInterface(I $p, string $k) {
    echo json_encode($p[$k]), " "; $p[$k] = 1; $p[] = 2; echo json_encode([isset($p[$k]), empty($p[$k]), $p[$k] ?? "none"]), " "; unset($p[$k]); echo "\n";
}
function viaProperty(Holder $h, string $k) {
    echo json_encode($h->p[$k]), " "; $h->p[$k] = 1; $h->p[] = 2; echo json_encode([isset($h->p[$k]), empty($h->p[$k]), $h->p[$k] ?? "none"]), " "; unset($h->p[$k]); echo "\n";
}
foreach (["a", "z"] as $first) {
    $k = $first . "b";
    foreach ([new P, new C, new D, new E, new Q] as $o) {
        viaParent($o, $k); viaNullable($o, $k); viaInterface($o, $k); viaProperty(new Holder($o), $k);
    }
    viaChildInterface(new Q, $k);
}
"#,
        r#"P< 5 P='ab' P=NULL P? P? P< P? P< [true,false,5] P- 
P< 5 P='ab' P=NULL P? P? P< P? P< [true,false,5] P- 
P< 5 P='ab' P=NULL P? P? P< P? P< [true,false,5] P- 
P< 5 P='ab' P=NULL P? P? P< P? P< [true,false,5] P- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
E< ["ab",1.5] C='ab' C=NULL C? C? E< C? E< [true,false,["ab",1.5]] C- 
E< ["ab",1.5] C='ab' C=NULL C? C? E< C? E< [true,false,["ab",1.5]] C- 
E< ["ab",1.5] C='ab' C=NULL C? C? E< C? E< [true,false,["ab",1.5]] C- 
E< ["ab",1.5] C='ab' C=NULL C? C? E< C? E< [true,false,["ab",1.5]] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
C< "abcab" C='ab' C=NULL C? C? C< C? C< [true,false,"abcab"] C- 
P< 5 P='zb' P=NULL P? P? P< P? P< [true,false,5] P- 
P< 5 P='zb' P=NULL P? P? P< P? P< [true,false,5] P- 
P< 5 P='zb' P=NULL P? P? P< P? P< [true,false,5] P- 
P< 5 P='zb' P=NULL P? P? P< P? P< [true,false,5] P- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
E< ["zb",1.5] C='zb' C=NULL C? C? C? [false,true,"none"] C- 
E< ["zb",1.5] C='zb' C=NULL C? C? C? [false,true,"none"] C- 
E< ["zb",1.5] C='zb' C=NULL C? C? C? [false,true,"none"] C- 
E< ["zb",1.5] C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
C< "abczb" C='zb' C=NULL C? C? C? [false,true,"none"] C- 
"#,
    );
}

/// An abstract class with no `offsetGet` body, a child interface and a final class with `parent::`
/// calls all select the right implementation.
#[test]
fn test_array_access_through_abstract_and_final_receivers() {
    assert_clean_output(
        r#"<?php
interface Named extends ArrayAccess { function name(): string; }
abstract class Base implements Named { function name(): string { return static::class; }
  function offsetExists(mixed $o): bool { return $o === "in"; } }
class X extends Base { function offsetGet(mixed $o): int { return 3; } function offsetSet(mixed $o, mixed $v): void { echo "X=\n"; } function offsetUnset(mixed $o): void { echo "X-\n"; } }
final class Y extends X { function offsetGet(mixed $o): int { return parent::offsetGet($o) + 1; } function offsetSet(mixed $o, mixed $v): void { parent::offsetSet($o, $v); echo "Y=\n"; } function offsetExists(mixed $o): bool { return !parent::offsetExists($o); } }
function n(Named $n) { echo $n->name(), ":"; var_dump($n["in"], isset($n["in"])); $n["a"] = 1; $n[] = 2; unset($n["a"]); }
function b(Base $n) { echo $n->name(), ":"; var_dump($n["in"], isset($n["in"])); $n["a"] = 1; $n[] = 2; unset($n["a"]); }
function x(X $n) { echo $n->name(), ":"; var_dump($n["in"] + 1, isset($n["in"])); $n["a"] = 1; $n[] = 2; unset($n["a"]); }
function y(Y $n) { echo $n->name(), ":"; var_dump($n["in"] + 1, isset($n["in"])); $n["a"] = 1; $n[] = 2; unset($n["a"]); }
foreach ([new X, new Y] as $o) { n($o); b($o); x($o); } y(new Y);
"#,
        r#"X:int(3)
bool(true)
X=
X=
X-
X:int(3)
bool(true)
X=
X=
X-
X:int(4)
bool(true)
X=
X=
X-
Y:int(4)
bool(false)
X=
Y=
X=
Y=
X-
Y:int(4)
bool(false)
X=
Y=
X=
Y=
X-
Y:int(5)
bool(false)
X=
Y=
X=
Y=
X-
Y:int(5)
bool(false)
X=
Y=
X=
Y=
X-
"#,
    );
}

/// Overrides returning another representation than the parent, declared or inferred, keep their
/// values when a subscript read reaches them through the parent type.
#[test]
fn test_array_access_override_with_another_return_type() {
    assert_clean_output(
        r#"<?php
class A implements ArrayAccess {
    function offsetExists($o): bool { return true; }
    function offsetGet($o): mixed { return 5; }
    function offsetSet($o, $v): void {}
    function offsetUnset($o): void {}
}
class IntOf extends A { function offsetGet($o): int { return 7; } }
class StrOf extends A { function offsetGet($o): string { return "s" . $o; } }
class FloatOf extends A { function offsetGet($o): float { return 2.5; } }
class ArrOf extends A { function offsetGet($o): array { return [$o, 2]; } }
class WideOf extends A { function offsetGet($o, int $x = 3): ?string { return $x > 2 ? null : "q"; } }
class StrStrOf extends StrOf { function offsetGet($o): string { return "t" . $o; } }
class SelfOf extends A { function offsetGet($o): A { return $this; } }
function viaA(A $a, string $k) { return $a[$k]; }
function viaStr(StrOf $a, string $k) { return $a[$k]; }
$k = "k" . strlen("ab");
foreach ([new A, new IntOf, new StrOf, new FloatOf, new ArrOf, new WideOf, new StrStrOf] as $o) {
    echo json_encode(viaA($o, $k)), "\n";
}
echo viaStr(new StrOf, $k), viaStr(new StrStrOf, $k), get_class(viaA(new SelfOf, $k)), "\n";
class U implements ArrayAccess {
    function offsetExists($o): bool { return true; }
    #[\ReturnTypeWillChange]
    function offsetGet($o) { return 5; }
    function offsetSet($o, $v): void {}
    function offsetUnset($o): void {}
}
class UStr extends U { #[\ReturnTypeWillChange] function offsetGet($o) { return "u" . $o; } }
class UArr extends U { #[\ReturnTypeWillChange] function offsetGet($o) { return [$o]; } }
class UFloat extends U { function offsetGet($o): float { return 1.5; } }
function viaU(U $u, string $k): mixed { return $u[$k]; }
foreach ([new U, new UStr, new UArr, new UFloat] as $o) { echo json_encode(viaU($o, $k)), "\n"; }
"#,
        r#"5
7
"sk2"
2.5
["k2",2]
null
"tk2"
sk2tk2SelfOf
5
"uk2"
["k2"]
1.5
"#,
    );
}

/// A `string`-returning `offsetGet` hands the read an owned string: every use of it, including a
/// discarded one, leaves a clean heap.
#[test]
fn test_array_access_string_results_are_released() {
    assert_clean_output(
        r#"<?php
class A implements ArrayAccess {
    protected string $v = "init";
    function offsetExists($o): bool { return true; }
    function offsetGet($o): string { return $this->v . $o; }
    function offsetSet($o, $v): void { $this->v = "A" . $v; }
    function offsetUnset($o): void { $this->v = "gone"; }
}
class Literal extends A { function offsetGet($o): string { return "lit"; } }
class Stored extends A { function offsetGet($o): string { return $this->v; } }
final class Fixed extends A {}
function size(string $s) { return strlen($s) . $s; }
function every_use(A $a, string $k) {
    echo $a[$k], " "; $a[$k];
    $x = $a[$k]; $y = $a["z" . $k]; echo $x . $y, strlen($a[$k]), " ";
    $list = [$a[$k], $a[$k . "q"]]; $list[] = $a[$k]; echo implode(",", $list), " ", size($a[$k . "w"]), " ";
    $a[$k] = str_repeat("m", 3); echo "v=$a[$k] ";
    for ($i = 0; $i < 3; $i++) { $x = $a[$k . $i]; }
    echo $x, $a[$k] === "lit" ? "same" : "diff", " ";
    unset($a[$k]); echo $a[$k] ?? "none", empty($a[$k]) ? "E" : "F", " ";
    if ($a[$k]) { echo "truthy "; }
    return $a[$k];
}
function fixed(Fixed $f, string $k) { $f[$k] = "f"; return $f[$k] . $f["b" . $k]; }
$k = "k" . strlen("ab");
foreach ([new A, new Literal, new Stored, new Fixed] as $o) { echo every_use($o, $k), "\n"; }
echo fixed(new Fixed, $k), "\n";
"#,
        r#"initk2 initk2initzk26 initk2,initk2q,initk2 7initk2w v=Ammmk2 Ammmk22diff gonek2F truthy gonek2
lit litlit3 lit,lit,lit 3lit v=lit litsame litF truthy lit
init initinit4 init,init,init 4init v=Ammm Ammmdiff goneF truthy gone
initk2 initk2initzk26 initk2,initk2q,initk2 7initk2w v=Ammmk2 Ammmk22diff gonek2F truthy gonek2
Afk2Afbk2
"#,
    );
}

/// An `ArrayObject` receiver runs a subclass's methods, and `$a[] = $v` calls its
/// `offsetSet(null, $v)` instead of the internal append.
#[test]
fn test_array_object_subclass_overrides_subscripts() {
    assert_clean_output(
        r#"<?php
class Items extends ArrayObject {
    function offsetExists($i): bool { echo "O? "; return true; }
    function offsetGet($i): mixed { return "O" . $i; }
    function offsetSet($i, $v): void { echo "O=", var_export($i, true), " "; parent::offsetSet($i, $v); }
    function offsetUnset($i): void { echo "O- "; }
}
class Marked extends ArrayObject { public int $mark = 1; }
function via_object(ArrayObject $a) {
    $a[] = 9; $a[0] = 4; echo $a[0], $a[1], " ", json_encode([isset($a[0]), empty($a[0]), $a[5] ?? "none"]), " ";
    unset($a[0]); echo count($a), "\n";
}
via_object(new ArrayObject([1])); via_object(new Items([1])); via_object(new Marked([1]));
"#,
        r#"49 [true,false,"none"] 1
O=NULL O=0 O0O1 O? O? O? [true,false,"O5"] O- 2
49 [true,false,"none"] 1
"#,
    );
}

/// Containers whose methods are runtime helpers dispatch to a subclass that overrides them, while
/// plain containers keep using the helpers.
#[test]
fn test_runtime_backed_container_subclass_overrides_subscripts() {
    assert_clean_output(
        r#"<?php
class Slots extends SplFixedArray {
    private array $d = [];
    function __construct() {}
    function offsetExists($i): bool { echo "F? "; return isset($this->d[$i]); }
    function offsetGet($i): mixed { return "F" . $this->d[$i]; }
    function offsetSet($i, $v): void { echo "F=", $i, " "; $this->d[$i] = $v; }
    function offsetUnset($i): void { echo "F- "; unset($this->d[$i]); }
}
function via_fixed(SplFixedArray $a) {
    $a[0] = 4; echo $a[0], " ", json_encode(isset($a[0])), " "; unset($a[0]); echo json_encode(isset($a[0])), "\n";
}
via_fixed(new SplFixedArray(2)); via_fixed(new Slots);
class Links extends SplDoublyLinkedList {
    private array $d = [];
    function count(): int { return 70 + count($this->d); }
    function offsetExists($i): bool { echo "L? "; return isset($this->d[$i]); }
    function offsetGet($i): mixed { return "L" . $this->d[$i]; }
    function offsetSet($i, $v): void { echo "L=", var_export($i, true), " "; $this->d[$i ?? 0] = $v; }
    function offsetUnset($i): void { echo "L- "; unset($this->d[$i]); }
}
function via_list(SplDoublyLinkedList $a) {
    $a[] = 3; echo $a[0], " "; $a[0] = 4; echo $a[0], " ", json_encode(isset($a[0])), count($a), " ";
    unset($a[0]); echo json_encode(isset($a[0])), "\n";
}
via_list(new SplDoublyLinkedList); via_list(new SplQueue); via_list(new Links);
"#,
        r#"4 true false
F=0 F4 F? true F- F? false
3 4 true1 false
3 4 true1 false
L=NULL L3 L=0 L4 L? true71 L- L? false
"#,
    );
}

/// String conversions and `count()` share the subscript call path, so they also run the runtime
/// class's `__toString()` and `count()`.
#[test]
fn test_string_conversion_and_count_dispatch_to_overrides() {
    assert_clean_output(
        r#"<?php
class S { function __toString(): string { return "S" . strlen("ab"); } }
class T extends S { function __toString(): string { return "T" . strlen("abc"); } }
function text(S $s) { echo $s, " ", (string) $s, " [$s] ", $s . "!", " ", strlen($s), "\n"; }
text(new S); text(new T);
class One implements Countable { function count(): int { return 1; } }
class Two extends One { function count(): int { return 2; } }
function size(One $c) { return count($c); }
echo size(new One), size(new Two), "\n";
"#,
        r#"S2 S2 [S2] S2! 2
T3 T3 [T3] T3! 2
12
"#,
    );
}

/// Every supported target reads `$p["a"]` through the vtable, not through the static class's body.
#[test]
fn test_array_access_read_uses_the_vtable_on_every_target() {
    let source = r#"<?php
class P implements ArrayAccess {
    function offsetExists($o): bool { return true; }
    function offsetGet($o): mixed { return 5; }
    function offsetSet($o, $v): void {}
    function offsetUnset($o): void {}
}
class C extends P { function offsetGet($o): mixed { return "abc"; } }
function reader(P $p) { return $p["a"]; }
var_dump(reader(new P), reader(new C));
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let dir = make_cli_test_dir("elephc_array_access_vtable");
        let php_path = dir.join("main.php");
        fs::write(&php_path, source).expect("write fixture");
        let mut command = elephc_cli_command(&dir);
        command.args(["--emit-asm", "--target", target]);
        if target.starts_with("ios-") {
            command.args(["--emit", "staticlib"]);
        }
        let output = command.arg(&php_path).output().expect("run elephc build --emit-asm");
        assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
        let assembly = fs::read_to_string(php_path.with_extension("s")).expect("read assembly");
        let start = assembly.find("fn_reader:").unwrap_or_else(|| panic!("{target}: no reader"));
        let body = &assembly[start..];
        let body = &body[..body.find("\n    ret").expect("reader returns")];
        assert!(body.contains("_class_source_vtable_ptrs"), "{target}: static call:\n{body}");
    }
}
