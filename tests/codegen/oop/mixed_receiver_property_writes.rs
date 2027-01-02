//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of a property write whose
//! receiver is statically `mixed` or an object union, which must reach the declared slot of
//! whatever class the payload turns out to be rather than only stdClass.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout.
//! - Expected output is verbatim `LC_ALL=C php` 8.5.10.

use super::*;

/// An inherited constructor and compound write retain the parent's private array and its COW.
#[test]
fn test_indexed_private_ancestor_storage_keeps_descendant_dynamic_entries_separate() {
    let out = compile_and_run_with_heap_debug(r#"<?php
#[AllowDynamicProperties]
class PrivateIndexedStorageBase {
    private array $items = [];
    public function __construct(array $options) {
        foreach ($options as $key => $value) { $this->items[$key] = $value; }
    }
    public function change(): void { $this->items[2] += 1; }
    public function snapshot(): array { return $this->items; }
}
class PrivateIndexedStorageChild extends PrivateIndexedStorageBase {}
function privateIndexedStorageExternal(mixed $object): void { $object->items[0] += 1; }
$child = new PrivateIndexedStorageChild([2 => 2, 1005 => 1, 1002 => true]);
$snapshot = $child->snapshot();
$child->items = [99]; privateIndexedStorageExternal($child);
$child->change();
echo json_encode($snapshot), '|', json_encode($child->snapshot()), '|', json_encode($child->items);
unset($snapshot, $child);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"2\":2,\"1005\":1,\"1002\":true}|{\"2\":3,\"1005\":1,\"1002\":true}|[100]");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Issue #1094's own repro: the write is not landing in a copy, it is not landing at all, so the
/// callee's own read-back is already wrong.
#[test]
fn test_mixed_receiver_property_write_reaches_a_declared_class() {
    let out = compile_and_run(
        r#"<?php
class T { public int $n = 1; }
function w(mixed $o): void { $o->n = 9; var_dump($o->n); }
$t = new T();
w($t);
var_dump($t->n);
"#,
    );
    assert_eq!(out, "int(9)\nint(9)\n");
}

/// An object UNION receiver takes the same lowering path as `mixed`.
#[test]
fn test_object_union_receiver_property_write_reaches_the_declared_class() {
    let out = compile_and_run(
        r#"<?php
class T { public int $n = 1; }
function w(T|int $o): void { $o->n = 9; }
$t = new T();
w($t);
var_dump($t->n);
"#,
    );
    assert_eq!(out, "int(9)\n");
}

/// The property's own declaration does not decide this: a typed `string`, an untyped property and
/// a `float` all took the same discarded path.
#[test]
fn test_mixed_receiver_writes_typed_string_and_float_properties() {
    let out = compile_and_run(
        r#"<?php
class T { public string $s = "a"; public float $f = 1.5; }
function ws(mixed $o): void { $o->s = "z"; }
function wf(mixed $o): void { $o->f = 2.5; }
$t = new T();
ws($t);
wf($t);
var_dump($t->s, $t->f);
"#,
    );
    assert_eq!(out, "string(1) \"z\"\nfloat(2.5)\n");
}

/// A same-type write into a refined untyped slot now lands: PHP stores the value as-is, and the
/// runtime tag matches the slot's refined representation.
#[test]
fn test_mixed_receiver_write_accepts_a_matching_refined_untyped_property() {
    let out = compile_and_run(
        r#"<?php
class T { public $u = 1; }
function write(mixed $o): void { $o->u = 9; }
$t = new T();
write($t);
var_dump($t->u);
"#,
    );
    assert_eq!(out, "int(9)\n");
}

/// The issue's reproduction: int- and string-refined untyped properties both accept a same-type
/// write through a `mixed` receiver, matching PHP's `6b`.
#[test]
fn test_mixed_receiver_write_reaches_untyped_refined_scalars() {
    let out = compile_and_run(
        r#"<?php
class T { public $pub = 3; public $s = "a"; }
function direct(mixed $o): void { $o->pub = 6; $o->s = "b"; }
$t = new T();
direct($t);
echo $t->pub, $t->s, "\n";
"#,
    );
    assert_eq!(out, "6b\n");
}

/// A runtime type the refined slot cannot represent still fails closed rather than coercing it,
/// which would diverge from PHP's store-as-is rule for an untyped property.
#[test]
fn test_mixed_receiver_write_refuses_a_mismatched_refined_untyped_property() {
    let out = compile_and_run_capture(
        r#"<?php
class T { public $u = 1; }
function write(mixed $o): void { $o->u = "z"; }
        write(new T());
"#,
    );
    let diagnostic = format!("{}{}", out.stdout, out.stderr);
    assert!(
        !out.success,
        "mismatched refined untyped property write unexpectedly succeeded"
    );
    assert!(
        diagnostic.contains("Unsupported dynamic property write: runtime Mixed value cannot be stored safely in the refined untyped property T::$u"),
        "output: {}",
        diagnostic
    );
}

/// A runtime value of an UNRELATED class must be refused, not stored and then read back through
/// the refined class's offsets (#1319 review). The slot's layout belongs to the refined class
/// alone, so a foreign object would read the wrong words. The method is checked after the
/// constructor has refined the slot.
#[test]
fn test_mixed_receiver_write_refuses_a_mismatched_refined_untyped_object_property() {
    let out = compile_and_run_capture(
        r#"<?php
class A { public $x = 10; public $n = 3; }
class B { public $n = 2; }
class H { public $o; function __construct() { $this->o = new A(); } }
class W { function w(mixed $h, mixed $v): void { $h->o = $v; } }
$h = new H();
(new W())->w($h, new B());
var_dump($h->o->n);
"#,
    );
    let diagnostic = format!("{}{}", out.stdout, out.stderr);
    assert!(
        !out.success,
        "an unrelated class into a refined object slot unexpectedly succeeded"
    );
    assert!(
        diagnostic.contains("Unsupported dynamic property write: runtime Mixed value cannot be stored safely in the refined untyped property H::$o"),
        "output: {}",
        diagnostic
    );
}

/// A function whose write is checked while the slot has only held null opens the slot to any
/// value, so an unrelated class, a scalar and an array are stored and read back as in PHP.
#[test]
fn test_mixed_receiver_write_from_a_function_stores_any_value_in_a_null_slot() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { public $x = 10; public $n = 3; }
class B { public $n = 2; }
class H { public $o; function __construct() { $this->o = new A(); } }
function w(mixed $h, mixed $v): void { $h->o = $v; }
$h = new H(); var_dump($h->o->x);
w($h, new B()); var_dump($h->o->n);
w($h, new A()); var_dump($h->o->n, $h->o->x);
w($h, 5); var_dump($h->o); w($h, 'abc'); var_dump($h->o); w($h,[1]); echo count($h->o),"\n"; w($h,null); var_dump($h->o);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"int(10)
int(2)
int(3)
int(10)
int(5)
string(3) "abc"
1
NULL
"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A same-class or subclass runtime value still lands in the refined untyped object slot: the
/// slot's layout is the refined class's, and a subclass shares that prefix (#1319 review).
#[test]
fn test_mixed_receiver_write_accepts_same_and_subclass_into_a_refined_untyped_object_property() {
    let out = compile_and_run(
        r#"<?php
class A { public $x = 10; public $n = 3; }
class Sub extends A { public $m = 5; }
class H { public $o; function __construct() { $this->o = new A(); } }
function w(mixed $h, mixed $v): void { $h->o = $v; }
$h = new H();
w($h, new A());
var_dump($h->o->n);
w($h, new Sub());
var_dump($h->o->n, $h->o->x);
"#,
    );
    assert_eq!(out, "int(3)\nint(3)\nint(10)\n");
}

/// Two classes declaring the same property name is what makes this a runtime dispatch rather than
/// a static resolution: each receiver must reach ITS own slot.
#[test]
fn test_mixed_receiver_write_dispatches_on_the_runtime_class() {
    let out = compile_and_run(
        r#"<?php
class T { public int $n = 1; }
class U { public int $n = 2; public int $m = 3; }
function w(mixed $o): void { $o->n = 9; }
$t = new T();
$u = new U();
w($t);
w($u);
var_dump($t->n, $u->n, $u->m);
"#,
    );
    assert_eq!(out, "int(9)\nint(9)\nint(3)\n");
}

/// A property declared on the PARENT, written through a child instance.
#[test]
fn test_mixed_receiver_write_reaches_an_inherited_property() {
    let out = compile_and_run(
        r#"<?php
class P { public int $n = 1; }
class C extends P {}
function w(mixed $o): void { $o->n = 9; }
$c = new C();
w($c);
var_dump($c->n);
"#,
    );
    assert_eq!(out, "int(9)\n");
}

/// A whole-property array assignment through the same receiver.
#[test]
fn test_mixed_receiver_writes_a_whole_array_property() {
    let out = compile_and_run(
        r#"<?php
class T { public array $items = [1]; }
function w(mixed $o): void { $o->items = [9, 9, 9]; }
$t = new T();
w($t);
var_dump(count($t->items), $t->items[0]);
"#,
    );
    assert_eq!(out, "int(3)\nint(9)\n");
}

/// The loop shape from the issue: `$o` is `T|null` at the write, so it is boxed, and the write
/// went to the same discarded path with no `mixed` written anywhere in the source.
#[test]
fn test_loop_widened_receiver_property_write_survives() {
    let out = compile_and_run(
        r#"<?php
class T { public int $n = 1; }
$o = null;
for ($i = 0; $i < 1; $i++) { $o = new T(); $o->n = 9; }
var_dump($o->n);
"#,
    );
    assert_eq!(out, "int(9)\n");
}

/// Rebinding an EXISTING object inside the loop: the original owner must observe the write too,
/// which is what rules out "the write landed in a copy".
#[test]
fn test_loop_rebound_shared_object_sees_the_write() {
    let out = compile_and_run(
        r#"<?php
class T { public int $n = 1; }
$o = null;
$t = new T();
for ($i = 0; $i < 1; $i++) { $o = $t; $o->n = 9; }
var_dump($t->n, $o->n);
"#,
    );
    assert_eq!(out, "int(9)\nint(9)\n");
}

/// A BORROWED source — a caller's local passed in as a parameter — must survive the write.
///
/// Both backend paths for a runtime-typed receiver RETAIN what they store, so the store never
/// consumes its source. An earlier cut of this fix cancelled that retain in the backend on a
/// type-only test, which destroyed the property's own reference for a borrowed source: `count($a)`
/// printed a pointer and `--heap-debug` reported a bad refcount. The release now lives in lowering,
/// gated on the source actually owning something.
#[test]
fn test_mixed_receiver_write_of_a_borrowed_source_keeps_both_alive() {
    let out = compile_and_run(
        r#"<?php
class T { public array $items = [0]; }
function w(mixed $o, array $a): void { $o->items = $a; }
$t = new T();
$a = [1, 2, 3];
w($t, $a);
var_dump(count($a), count($t->items), $t->items[1]);
"#,
    );
    assert_eq!(out, "int(3)\nint(3)\nint(2)\n");
}

/// The control the fix must not disturb: a stdClass payload keeps going through
/// `__rt_mixed_property_set`, which writes it as a dynamic property.
#[test]
fn test_mixed_receiver_stdclass_write_is_unchanged() {
    let out = compile_and_run(
        r#"<?php
function w(mixed $o): void { $o->n = 9; $o->fresh = 7; }
$t = new stdClass();
$t->n = 1;
w($t);
var_dump($t->n, $t->fresh);
"#,
    );
    assert_eq!(out, "int(9)\nint(7)\n");
}

/// Every non-object payload raises PHP's catchable Error, naming the receiver's type.
///
/// Scalars used to drop the write in silence while only `null` raised.
#[test]
fn test_mixed_receiver_non_object_payload_raises_php_error() {
    let out = compile_and_run(
        r#"<?php
function w(mixed $o): void { $o->n = 9; }
foreach ([7, "x", null] as $receiver) {
    try { w($receiver); } catch (Error $error) { echo $error->getMessage(), '|'; }
}
echo "survived";
"#,
    );
    assert_eq!(
        out,
        "Attempt to assign property \"n\" on int|Attempt to assign property \"n\" on string|\
         Attempt to assign property \"n\" on null|survived"
    );
}

/// The runtime-name spelling has always dispatched this way; pinned so the two paths cannot drift
/// apart again — the static spelling being the odd one out is exactly what #1094 was.
#[test]
fn test_runtime_name_and_static_name_mixed_writes_agree() {
    let out = compile_and_run(
        r#"<?php
class T { public int $n = 1; }
function ws(mixed $o): void { $o->n = 8; }
function wd(mixed $o, string $p): void { $o->{$p} = 9; }
$t = new T();
ws($t);
$a = $t->n;
wd($t, "n");
var_dump($a, $t->n);
"#,
    );
    assert_eq!(out, "int(8)\nint(9)\n");
}

/// A runtime class-id match still enforces property visibility from the current lexical scope.
#[test]
fn test_mixed_receiver_write_does_not_bypass_private_property_visibility() {
    let out = compile_and_run(
        r#"<?php
class T {
    private int $secret = 1;
    public function writeInside(mixed $o): void { $o->secret = 7; }
    public function readSecret(): int { return $this->secret; }
}
function writeOutside(mixed $o): void { $o->secret = 9; }
$t = new T();
try { writeOutside($t); } catch (Error $e) { echo "blocked|"; }
$t->writeInside($t);
echo $t->readSecret();
"#,
    );
    assert_eq!(out, "blocked|7");
}

#[test]
/// Verifies the mixed-property-write example preserves its documented output.
fn test_example_mixed_property_write_compiles_and_runs() {
    let out = compile_and_run(include_str!("../../../examples/mixed-property-write/main.php"));
    assert_eq!(
        out,
        "Ada\n"
    );
}

/// A dynamic-name write (`$o->{$name} = $v`, the shape of `fetch_object()` / PDO `FETCH_CLASS`
/// hydration) into an UNTYPED property that nothing else assigns: php treats the slot as
/// `mixed`, so it lands in the declared slot, not in a duplicate dynamic property. An untyped
/// slot inferred `null` used to refuse the write at compile time (or, through a boxed receiver,
/// fall into the property hash and crash `var_dump`), and one inferred `int` coerced a string.
#[test]
fn test_dynamic_name_write_reaches_untyped_null_and_int_slots() {
    let out = compile_and_run(
        r#"<?php
class Plain { public $id; public $untouched; }
class Counter { public $n = 0; }
function make(string $class): mixed { return new $class(); }
function assign(mixed $object, string $name, mixed $value): mixed {
    $object->{$name} = $value;
    return $object;
}
$plain = assign(make("Plain"), "id", "7");
var_dump($plain);
$direct = new Plain();
$name = "id";
$direct->{$name} = [1];
var_dump($direct->id);
$counter = assign(make("Counter"), "n", "hello");
var_dump($counter->n);
"#,
    );
    assert_eq!(
        out,
        "object(Plain)#1 (2) {\n  [\"id\"]=>\n  string(1) \"7\"\n  [\"untouched\"]=>\n  NULL\n}\narray(1) {\n  [0]=>\n  int(1)\n}\nstring(5) \"hello\"\n"
    );
}

/// A runtime name on a receiver declared `object` reaches declared slots and dynamic entries, for
/// reads and writes alike: the declared type names no class layout to select a slot from.
#[test]
fn test_object_typed_receiver_reads_and_writes_runtime_property_names() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ObjectTypedReceiver { public $a = 1; public string $s = "x"; }
function writeName(object $o, string $n, mixed $v): void { $o->$n = $v; }
function readName(object $o, string $n): mixed { return $o->$n; }
$p = new ObjectTypedReceiver;
writeName($p, 'a', $argc + 4);
writeName($p, 's', 'y' . $argc);
$q = new stdClass;
writeName($q, 'z', [$argc]);
var_dump(readName($p, 'a'), readName($p, 's'), readName($q, 'z'));
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "int(5)\nstring(2) \"y1\"\narray(1) {\n  [0]=>\n  int(1)\n}\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
