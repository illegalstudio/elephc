//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of object property mutations, including class array of objects property access, class property array push, and class property array assign.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// A fallback replacing the local receiver still writes through the originally pinned object.
#[test]
fn test_asymmetric_followup_readonly_coalesce_replaced_local() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Box {
    public readonly int $value;
    public function __destruct() { echo 'D'; }
}
function fallback(&$box): int { echo 'F'; $box = new Box(); return 9; }
$box = new Box();
try { $box->value ??= fallback($box); echo 'bad'; }
catch (Error $error) { echo 'E'; }
unset($box);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "FDED");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Compiles a loop over an array of class instances, reading the `price` field
/// of each `Item` object via `$items[$i]->price` and accumulating the sum.
#[test]
fn test_class_array_of_objects_property_access() {
    let out = compile_and_run(
        r#"<?php
class Item {
    public $name;
    public $price;
    public function __construct($n, $p) { $this->name = $n; $this->price = $p; }
}
$items = [];
$items[] = new Item("Apple", 1);
$items[] = new Item("Banana", 2);
$total = 0;
for ($i = 0; $i < count($items); $i++) {
    $total = $total + $items[$i]->price;
}
echo $total;
"#,
    );
    assert_eq!(out, "3");
}

/// Exercises `$this->items[] = $value` (push operator) on a class property
/// that holds an array, verifying the pushed element is retrievable at the
/// correct index.
#[test]
fn test_class_property_array_push() {
    let out = compile_and_run(
        r#"<?php
class Bucket {
    public $items;

    public function __construct() {
        $this->items = [1, 2];
    }

    public function add($value) {
        $this->items[] = $value;
    }

    public function last(): int {
        return $this->items[2];
    }
}

$bucket = new Bucket();
$bucket->add(7);
echo $bucket->last();
"#,
    );
    assert_eq!(out, "7");
}

/// Exercises indexed write `$this->items[0] = $value` on a class property
/// that holds an array, verifying the replaced element is retrieved correctly.
#[test]
fn test_class_property_array_assign() {
    let out = compile_and_run(
        r#"<?php
class Bucket {
    public $items;

    public function __construct() {
        $this->items = [1, 2, 3];
    }

    public function replaceFirst($value) {
        $this->items[0] = $value;
    }

    public function first(): int {
        return $this->items[0];
    }
}

$bucket = new Bucket();
$bucket->replaceFirst(9);
echo $bucket->first();
"#,
    );
    assert_eq!(out, "9");
}

/// Verifies assigning an untyped function parameter into a typed object property.
#[test]
fn test_typed_int_property_accepts_untyped_function_param_assignment() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public int $n = 0;
}

function set_n(Box $box, $value): void {
    $box->n = $value;
}

$box = new Box();
set_n($box, 7);
echo $box->n;
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies that a typed `public array $headers` property (initialized to `[]`)
/// accepts a string-keyed assignment (`$this->headers["Host"] = ...`) and the
/// value is retrievable via the same key.
#[test]
fn test_typed_array_property_accepts_string_key_assignment() {
    let out = compile_and_run(
        r#"<?php
class Req {
    public array $headers;

    public function __construct() {
        $this->headers = [];
        $this->headers["Host"] = "example.com";
    }
}

$r = new Req();
echo $r->headers["Host"];
"#,
    );
    assert_eq!(out, "example.com");
}

/// Verifies dynamic property writes through a `mixed` receiver can assign
/// method-computed names and values into declared mixed object properties.
#[test]
fn test_dynamic_property_set_on_mixed_receiver_from_method_values() {
    let out = compile_and_run(
        r#"<?php
class Row {
    public mixed $id;
    public mixed $name;
}

class Hydrator {
    private function value(int $i): mixed {
        if ($i == 0) {
            return 1;
        }
        return "Ada";
    }

    private function column(int $i): string {
        if ($i == 0) {
            return "id";
        }
        return "name";
    }

    public function fill(mixed $object): mixed {
        $_name = $this->column(0);
        $object->{$_name} = $this->value(0);
        $_name = $this->column(1);
        $object->{$_name} = $this->value(1);
        return $object;
    }
}

$row = (new Hydrator())->fill(new Row());
echo (($row instanceof Row) ? "Row" : "not-row") . ":" . $row->id . ":" . $row->name;
"#,
    );
    assert_eq!(out, "Row:1:Ada");
}

/// Verifies dynamic property writes through a `mixed` receiver preserve mixed
/// string values built by repeated concatenation before assignment.
#[test]
fn test_dynamic_property_set_on_mixed_receiver_with_concat_built_string() {
    let out = compile_and_run(
        r#"<?php
class Row {
    public mixed $id;
    public mixed $name;
}

class Hydrator {
    private function value(int $i): mixed {
        if ($i == 0) {
            return 1;
        }
        $_out = "";
        $_out = $_out . chr(65);
        $_out = $_out . chr(100);
        $_out = $_out . chr(97);
        return $_out;
    }

    private function column(int $i): string {
        if ($i == 0) {
            return "id";
        }
        return "name";
    }

    public function fill(mixed $object): mixed {
        $_name = $this->column(0);
        $object->{$_name} = $this->value(0);
        $_name = $this->column(1);
        $object->{$_name} = $this->value(1);
        return $object;
    }
}

$row = (new Hydrator())->fill(new Row());
echo (($row instanceof Row) ? "Row" : "not-row") . ":" . $row->id . ":" . $row->name;
"#,
    );
    assert_eq!(out, "Row:1:Ada");
}

/// Verifies dynamic property writes accept runtime-built property names and
/// runtime-built mixed string values when hydrating a declared object.
#[test]
fn test_dynamic_property_set_on_mixed_receiver_with_runtime_name_and_value() {
    let out = compile_and_run(
        r#"<?php
class Row {
    public mixed $id;
    public mixed $name;
}

class Hydrator {
    private function value(int $i): mixed {
        if ($i == 0) {
            return 1;
        }
        $_out = "";
        $_out = $_out . chr(65);
        $_out = $_out . chr(100);
        $_out = $_out . chr(97);
        return $_out;
    }

    private function column(int $i): string {
        $_name = "";
        if ($i == 0) {
            $_name = $_name . chr(105);
            $_name = $_name . chr(100);
            return $_name;
        }
        $_name = $_name . chr(110);
        $_name = $_name . chr(97);
        $_name = $_name . chr(109);
        $_name = $_name . chr(101);
        return $_name;
    }

    public function fill(mixed $object): mixed {
        $_name = $this->column(0);
        $object->{$_name} = $this->value(0);
        $_name = $this->column(1);
        $object->{$_name} = $this->value(1);
        return $object;
    }
}

$row = (new Hydrator())->fill(new Row());
echo (($row instanceof Row) ? "Row" : "not-row") . ":" . $row->id . ":" . $row->name;
"#,
    );
    assert_eq!(out, "Row:1:Ada");
}

/// Verifies a prelude-style hydrator can instantiate from a mixed class-string
/// parameter and then assign runtime dynamic property names into the object.
#[test]
fn test_dynamic_property_set_after_mixed_dynamic_instantiation() {
    let out = compile_and_run(
        r#"<?php
class Row {
    public mixed $id;
    public mixed $name;
}

class Hydrator {
    private function value(int $i): mixed {
        if ($i == 0) {
            return 1;
        }
        $_out = "";
        $_out = $_out . chr(65);
        $_out = $_out . chr(100);
        $_out = $_out . chr(97);
        return $_out;
    }

    private function column(int $i): string {
        $_name = "";
        if ($i == 0) {
            $_name = $_name . chr(105);
            $_name = $_name . chr(100);
            return $_name;
        }
        $_name = $_name . chr(110);
        $_name = $_name . chr(97);
        $_name = $_name . chr(109);
        $_name = $_name . chr(101);
        return $_name;
    }

    private function assign(mixed $object): mixed {
        $_name = $this->column(0);
        $object->{$_name} = $this->value(0);
        $_name = $this->column(1);
        $object->{$_name} = $this->value(1);
        return $object;
    }

    public function fetch(mixed $classOrObject = null): mixed {
        return $this->assign(new $classOrObject());
    }
}

$row = (new Hydrator())->fetch(Row::class);
echo (($row instanceof Row) ? "Row" : "not-row") . ":" . $row->id . ":" . $row->name;
"#,
    );
    assert_eq!(out, "Row:1:Ada");
}

/// Verifies that an untyped `public $headers = []` property (array default)
/// accepts a string-keyed assignment (`$r->headers["Host"] = ...`) and the
/// value is retrievable via the same key.
#[test]
fn test_empty_array_property_default_accepts_string_key_assignment() {
    let out = compile_and_run(
        r#"<?php
class Req {
    public $headers = [];
}

$r = new Req();
$r->headers["Host"] = "example.com";
echo $r->headers["Host"];
"#,
    );
    assert_eq!(out, "example.com");
}

/// Exercises `+=` and `*=` compound assignment on a `public $value` property,
/// verifying the result is `10 + 5 = 15`, then `15 * 3 = 45`.
#[test]
fn test_class_property_compound_assign() {
    let out = compile_and_run(
        r#"<?php
class Counter {
    public $value = 10;
}

$counter = new Counter();
$counter->value += 5;
$counter->value *= 3;
echo $counter->value;
"#,
    );
    assert_eq!(out, "45");
}

/// Regression test: when the receiver of a compound property assignment is a
/// function call (`passthrough($counter)->value += 5`), the function must be
/// evaluated exactly once, not twice. Verifies output is `"r:15"` (not `"rr:15"`).
#[test]
fn test_class_property_compound_assign_evaluates_receiver_once() {
    let out = compile_and_run(
        r#"<?php
class Counter {
    public $value = 10;
}

function passthrough($counter) {
    echo "r";
    return $counter;
}

$counter = new Counter();
passthrough($counter)->value += 5;
echo ":" . $counter->value;
"#,
    );
    assert_eq!(out, "r:15");
}

/// Exercises `+=` and `>>=` compound assignment on an indexed class property
/// (`$bucket->items[1] += 6` and `$bucket->items[2] >>= 1`), verifying the
/// results are `4 + 6 = 10` and `8 >> 1 = 4`.
#[test]
fn test_class_property_array_compound_assign() {
    let out = compile_and_run(
        r#"<?php
class Bucket {
    public $items = [2, 4, 8];
}

$bucket = new Bucket();
$bucket->items[1] += 6;
$bucket->items[2] >>= 1;
echo $bucket->items[1] . "|" . $bucket->items[2];
"#,
    );
    assert_eq!(out, "10|4");
}

/// Regression test: when the receiver of an indexed compound property assignment
/// is a function call (`passthrough($bucket)->items[idx()] -= 3`), both the
/// receiver and the index expression must be evaluated exactly once each.
/// Verifies output is `"ri:5"` (not `"riri:5"` or similar).
#[test]
fn test_class_property_array_compound_assign_evaluates_receiver_and_index_once() {
    let out = compile_and_run(
        r#"<?php
class Bucket {
    public $items = [2, 4, 8];
}

function passthrough($bucket) {
    echo "r";
    return $bucket;
}

function idx() {
    echo "i";
    return 2;
}

$bucket = new Bucket();
passthrough($bucket)->items[idx()] -= 3;
echo ":" . $bucket->items[2];
"#,
    );
    assert_eq!(out, "ri:5");
}

/// Verifies that `??=` on a `readonly` property that has already been initialized
/// does not invoke the fallback expression and preserves the existing value (`7`).
#[test]
fn test_readonly_property_null_coalesce_assignment_keeps_initialized_value() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public readonly int $value;

    public function __construct() {
        $this->value = 7;
    }
}

function fallback() {
    echo "fallback";
    return 9;
}

$box = new Box();
$box->value ??= fallback();
echo $box->value;
"#,
    );
    assert_eq!(out, "7");
}

/// Direct readonly overwrites evaluate owned operands and remain catchable with implicit set access.
#[test]
fn test_asymmetric_review_readonly_direct_write_is_catchable() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Box {
    public readonly string $value;
    public function __construct() { $this->value = 'kept'; }
}
function receiver(): Box { echo 'receiver|'; return new Box(); }
function replacement(): string { echo 'rhs|'; return str_repeat('x', 9); }
try { receiver()->value = replacement(); }
catch (Error $error) { echo $error->getMessage(); }
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "receiver|rhs|Cannot modify readonly property Box::$value");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Readonly coalescing keeps one receiver alive through its lazy fallback and caught Error.
#[test]
fn test_asymmetric_followup_readonly_coalesce_receiver_once() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Box {
    public readonly int $value;
    public function __destruct() { echo 'D'; }
}
function receiver(): Box { echo 'R'; return new Box(); }
function fallback(): int { echo 'F'; return 9; }
try { receiver()->value ??= fallback(); echo 'bad'; }
catch (Error $error) { echo 'E'; }
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "RFDE");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The keep branch releases its captured receiver once without executing the fallback.
#[test]
fn test_asymmetric_followup_readonly_coalesce_keep_receiver() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Box {
    public readonly int $value;
    public function __construct() { $this->value = 7; }
    public function __destruct() { echo 'D'; }
}
function receiver(): Box { echo 'R'; return new Box(); }
function fallback(): int { echo 'F'; return 9; }
receiver()->value ??= fallback();
echo 'K';
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "RDK");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An uninitialized readonly fallback runs before the conditional write raises Error.
#[test]
fn test_asymmetric_review_readonly_null_coalesce_fallback_still_throws() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Box { public readonly int $value; }
function fallback() { echo "fallback:"; return 9; }
$box = new Box();
try {
    $box->value ??= fallback();
    echo "unexpected";
} catch (Error $e) {
    echo "error:", isset($box->value) ? "set" : "unset";
}
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "fallback:error:unset", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Nullable readonly values also keep non-null values and throw only on a fallback write.
#[test]
fn test_asymmetric_review_nullable_readonly_coalesce_is_conditional() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Box {
    public readonly ?int $value;
    public function __construct(?int $value) { $this->value = $value; }
}
function fallback(): int { echo "fallback:"; return 9; }
$none = new Box(null);
try { $none->value ??= fallback(); } catch (Error $e) { echo "error:"; }
echo $none->value === null ? "null|" : "bad|";
$set = new Box(7);
$set->value ??= fallback();
echo $set->value;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "fallback:error:null|7", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `unset($obj->prop)` on a declared (typed) property.
///
/// PHP leaves the property UNINITIALIZED rather than nulled: `isset()` answers false,
/// `print_r` omits it, reading it raises `Error: Typed property … must not be accessed
/// before initialization`, and assigning again brings it back. `unset($a, $b)` clears
/// both targets.
#[test]
fn test_unset_declared_typed_property_leaves_it_uninitialized() {
    let out = compile_and_run(
        r#"<?php
class T { public int $n = 3; public string $s = "x"; public array $a = [1, 2]; }
$t = new T();
unset($t->n, $t->s);
var_dump(isset($t->n), isset($t->s), isset($t->a));
print_r($t);
try { echo $t->n; } catch (\Error $e) { echo "ERR:", $e->getMessage(), "\n"; }
$t->n = 9;
var_dump(isset($t->n), $t->n);
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(false)\nbool(true)\n\
         T Object\n(\n    [a] => Array\n        (\n            [0] => 1\n            [1] => 2\n        )\n\n)\n\
         ERR:Typed property T::$n must not be accessed before initialization\n\
         bool(true)\nint(9)\n"
    );
}

/// Verifies `unset()` on a property the caller cannot see still routes to `__unset`.
///
/// PHP calls `__unset` only for an INACCESSIBLE (or absent) property; a property the
/// caller can see is removed directly and `__unset` is never consulted.
#[test]
fn test_unset_inaccessible_property_calls_magic_unset() {
    let out = compile_and_run(
        r#"<?php
class Pv {
    private $secret = 1;
    public int $open = 2;
    public function __unset($k) { echo "magic:$k\n"; }
}
$p = new Pv();
unset($p->secret);
unset($p->open);
var_dump(isset($p->open));
"#,
    );
    assert_eq!(out, "magic:secret\nbool(false)\n");
}

/// Verifies `unset($std->prop)` on a `stdClass` really REMOVES the dynamic property.
///
/// Every `stdClass` property is a hash entry, so PHP's removal semantics are exact here:
/// `isset()` answers false, `json_encode()` stops listing the key, unsetting the same key
/// again and unsetting a key that was never set are both no-ops, a later write re-appends
/// the key at the END of the property order, `unset($o->b, $o->c)` removes both, and a read
/// of the removed name answers null (observed through `??`, so the fixture does not depend
/// on the undefined-property warning elephc does not yet emit for `stdClass`).
///
/// Expected output is `LC_ALL=C php 8.4.20` verbatim. The fixture deliberately avoids
/// `var_dump($o)`/`print_r($o)`: elephc renders a `stdClass` body as empty regardless of
/// `unset()`, a separate pre-existing gap.
#[test]
fn test_unset_stdclass_dynamic_property_removes_it() {
    let out = compile_and_run(
        r#"<?php
$o = new stdClass();
$o->a = 1;
$o->b = "two";
$o->c = 3;
unset($o->a);
var_dump(isset($o->a), isset($o->b));
echo json_encode($o), "\n";
unset($o->a);
unset($o->never);
echo json_encode($o), "\n";
$o->a = 9;
echo json_encode($o), "\n";
echo $o->a, "|", $o->b, "\n";
unset($o->b, $o->c);
echo json_encode($o), "\n";
var_dump($o->b ?? "gone");
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(true)\n\
         {\"b\":\"two\",\"c\":3}\n\
         {\"b\":\"two\",\"c\":3}\n\
         {\"b\":\"two\",\"c\":3,\"a\":9}\n\
         9|two\n\
         {\"a\":9}\n\
         string(4) \"gone\"\n"
    );
}

/// Verifies `unset()` of an UNDECLARED name on an `#[AllowDynamicProperties]` class removes
/// the hash entry while leaving the class's fixed slots untouched.
///
/// The receiver mixes both storage shapes: `$fixed` is a declared typed slot and `$x`/`$y`
/// are dynamic hash entries. Unsetting the dynamic names must not disturb `$fixed`, and
/// repeat/absent unsets stay no-ops. Expected output is `LC_ALL=C php 8.4.20` verbatim.
#[test]
fn test_unset_dynamic_property_on_allow_dynamic_class() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class Bag { public int $fixed = 7; }
$b = new Bag();
$b->x = 1;
$b->y = "two";
unset($b->x);
var_dump(isset($b->x), isset($b->y), isset($b->fixed));
unset($b->x);
unset($b->missing);
$b->x = 5;
var_dump(isset($b->x));
echo $b->x, "|", $b->y, "|", $b->fixed, "\n";
unset($b->x, $b->y);
var_dump(isset($b->x), isset($b->y), isset($b->fixed));
echo $b->fixed, "\n";
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(true)\nbool(true)\n\
         bool(true)\n\
         5|two|7\n\
         bool(false)\nbool(false)\nbool(true)\n\
         7\n"
    );
}

/// Regression: repeatedly reading the SAME dynamic property must keep answering its value.
///
/// `__rt_hash_get` only borrows the stored `Mixed` cell, but the dynamic-property read
/// hands its result to a caller that releases it, so a missing retain made every read drop
/// a reference the program never took. After enough reads the live hash entry was freed and
/// further reads answered `NULL` — a use-after-free of the property's storage.
/// Expected output is `LC_ALL=C php 8.4.20` verbatim.
#[test]
fn test_repeated_dynamic_property_reads_keep_the_value_alive() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class Slot {}
$s = new Slot();
$s->v = "kept";
echo $s->v, $s->v, $s->v, "\n";
var_dump($s->v, $s->v);
var_dump($s->v);
"#,
    );
    assert_eq!(
        out,
        "keptkeptkept\nstring(4) \"kept\"\nstring(4) \"kept\"\nstring(4) \"kept\"\n"
    );
}

/// Verifies an untyped fixed slot carries observable removed state across rendering and cloning.
///
/// A normal read warns and answers null, reassignment clears the marker, and the untouched
/// property proves renderers skip only the removed slot.
#[test]
fn test_unset_untyped_declared_property_warns_null_and_can_be_reassigned() {
    let out = compile_and_run_capture(
        r#"<?php
class M { public $foo = 1; public $keep = 2; }
$m = new M();
unset($m->foo);
var_dump(isset($m->foo));
print_r($m);
var_dump($m->foo);
$copy = clone $m;
var_dump(isset($copy->foo));
$copy->foo = "again";
var_dump(isset($copy->foo), $copy->foo);
"#,
    );
    assert_eq!(
        out.stdout,
        "bool(false)\nM Object\n(\n    [keep] => 2\n)\nNULL\n\
         bool(false)\nbool(true)\nstring(5) \"again\"\n"
    );
    assert_eq!(out.diagnostics.matches("Undefined property: M::$foo").count(), 1);
}

/// Verifies a missing untyped boxed slot can converge into a nullable scalar result safely.
///
/// This catches stale tag registers when the absent branch materializes null while the present
/// branch would otherwise materialize a payload and a separate scalar tag.
#[test]
fn test_unset_untyped_nullable_slot_materializes_tagged_null() {
    let out = compile_and_run_capture(
        r#"<?php
class Pair { public $value = null; }
$pair = new Pair();
$pair->value = 7;
$name = "value";
unset($pair->{$name});
var_dump(isset($pair->{$name}));
var_dump($pair->{$name});
$pair->{$name} = null;
var_dump(isset($pair->{$name}), $pair->{$name});
"#,
    );
    assert_eq!(
        out.stdout,
        "bool(false)\nNULL\nbool(false)\nNULL\n"
    );
    assert_eq!(
        out.diagnostics.matches("Undefined property: Pair::$value").count(),
        1
    );
}

/// Verifies fixed-slot removal is visible before the displaced value's destructor runs.
///
/// The destructor reads the absent property, recreates it, or recursively removes it. The outer
/// unset must not release the old owner twice or overwrite a value installed during reentry.
#[test]
fn test_unset_untyped_fixed_slot_commits_before_reentrant_destructor() {
    let out = compile_and_run_capture(
        r#"<?php
class ReentrantFixedOwner { public $value = null; }
class ReentrantFixedValue {
    public static ReentrantFixedOwner $owner;
    public static int $mode = 0;
    public function __destruct() {
        $owner = self::$owner;
        echo isset($owner->value) ? "present:" : "absent:";
        if (self::$mode === 1) {
            var_dump($owner->value);
        } elseif (self::$mode === 2) {
            $owner->value = 17;
        } else {
            unset($owner->value);
            echo isset($owner->value) ? "present" : "absent";
        }
    }
}
$owner = new ReentrantFixedOwner();
ReentrantFixedValue::$owner = $owner;
ReentrantFixedValue::$mode = 1;
$owner->value = new ReentrantFixedValue();
echo "r:";
unset($owner->value);
echo "|w:";
ReentrantFixedValue::$mode = 2;
$owner->value = new ReentrantFixedValue();
unset($owner->value);
echo $owner->value, "|u:";
ReentrantFixedValue::$mode = 3;
$owner->value = new ReentrantFixedValue();
unset($owner->value);
echo "|";
"#,
    );
    assert_eq!(
        out.stdout,
        "r:absent:NULL\n|w:absent:17|u:absent:absent|"
    );
    assert_eq!(
        out.diagnostics
            .matches("Undefined property: ReentrantFixedOwner::$value")
            .count(),
        1,
        "{}",
        out.stderr
    );
}

/// Verifies `unset()` of a BY-REFERENCE property is refused rather than silently skipped.
///
/// The slot holds an object-owned ref-cell pointer that the destructor still frees and that
/// a later write would write THROUGH, reviving the alias PHP's `unset()` just broke. The
/// backend used to skip the shape quietly, which left `isset()` answering `true` after an
/// `unset()` where PHP answers `false`.
#[test]
fn test_unset_by_reference_property_is_rejected() {
    let error = compile_source_expect_backend_error(
        r#"<?php
class R { public function __construct(public int &$p) {} }
$v = 3;
$r = new R($v);
unset($r->p);
"#,
    );
    assert!(
        error.contains("unset() of by-reference property R::$p"),
        "the diagnostic must name the by-reference property, got: {}",
        error
    );
}

/// Verifies `unset()` never stamps the removed marker into packed native field storage.
#[test]
fn test_unset_packed_property_is_rejected() {
    let error = compile_source_expect_backend_error(
        r#"<?php
packed class Cell { public int $value; }
buffer<Cell> $cells = buffer_new<Cell>(1);
unset($cells[0]->value);
"#,
    );
    assert!(
        error.contains("unset() of packed class field Cell::$value")
            || error.contains("unset target shape"),
        "the diagnostic must preserve the packed-field refusal, got: {}",
        error
    );
}

/// Verifies `unset()` of a dynamic name on a class that declares `__unset()` is refused.
///
/// PHP consults `__unset()` only when the dynamic property is ABSENT at the unset site and
/// removes the entry silently when it is present — a choice that depends on runtime state.
/// elephc picks the lowering statically, so it declines rather than guessing one of the two
/// behaviors.
#[test]
fn test_unset_dynamic_property_with_magic_unset_is_rejected() {
    let error = compile_source_expect_backend_error(
        r#"<?php
#[AllowDynamicProperties]
class Hooked { public function __unset($n) { echo "magic:$n\n"; } }
$h = new Hooked();
$h->a = 1;
unset($h->a);
"#,
    );
    assert!(
        error.contains("unset target shape"),
        "the runtime-dependent __unset shape must be refused, got: {}",
        error
    );
}

/// Verifies `isset()` on a never-initialized typed property answers false instead of
/// raising the uninitialized-read error, matching PHP.
#[test]
fn test_isset_on_uninitialized_typed_property_is_false() {
    let out = compile_and_run(
        r#"<?php
class U { public ?int $v; public int $w = 1; }
$u = new U();
var_dump(isset($u->v), isset($u->w));
$u->v = 5;
var_dump(isset($u->v), $u->v);
"#,
    );
    assert_eq!(out, "bool(false)\nbool(true)\nbool(true)\nint(5)\n");
}

/// Pins the `??=` container targets that reach the BORROWED-write scope, and the one that does
/// not.
///
/// `??=` writes its result temporary into the container and also hands it to the expression's
/// consumer, so the write only borrows it. A reviewer argued the borrow was unsound for a
/// target whose base is a temporary, and could not be settled by reading the code: the question
/// is which targets reach that scope at all. These three do — a fresh temporary base, a base
/// aliasing a live object, and a right-hand side that is itself an owned string — and each
/// matches `php -n`.
///
/// The refusal below is the other half. `mkArr()[2] ??= 5` is accepted by PHP and refused here,
/// so the accept set is bounded by a compile error rather than by an ownership argument. It is
/// pinned so that widening the set has to come through this test instead of silently opening
/// the borrowed-write scope to a shape nobody measured.
#[test]
fn test_coalesce_assign_borrowed_write_targets() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public array $a = [1, 2];
}
$shared = new Bag();
function mkShared(): Bag {
    global $shared;
    return $shared;
}
function mk(): Bag {
    return new Bag();
}
mkShared()->a[2] ??= 5;
mkShared()->a[3] ??= "o" . "wned";
mkShared()->a[1] ??= 9;
mk()->a[2] ??= 5;
echo implode(",", $shared->a);
"#,
    );
    assert_eq!(out, "1,2,5,owned");
}

/// The bound on that accept set: an element write through a call result the compiler cannot
/// place is refused, where PHP accepts it and prints 5. An over-rejection, not a wrong answer —
/// but it is the reason the shapes above are the whole of what the borrowed-write scope sees.
#[test]
fn test_coalesce_assign_on_a_returned_array_is_refused() {
    let error = compile_expect_type_error(
        r#"<?php
function mkArr(): array {
    return [1, 2];
}
mkArr()[2] ??= 5;
echo "unreachable";
"#,
    );
    assert!(
        error.contains("Nested array assignment requires a Mixed or ArrayAccess target"),
        "expected the nested-assignment refusal, got: {}",
        error
    );
}

/// A declared property written through a `mixed`-typed receiver actually reaches the object.
///
/// The Mixed receiver path used to hand EVERY static-name write to the stdClass helper, which
/// understands stdClass alone and silently dropped the rest. The write was not diagnosed, not
/// applied, and not visible: the reads below returned the class defaults. Compiled PHP now
/// dispatches on the receiver's runtime class id and stores into the declared slot, so this
/// prints what reference PHP prints.
///
/// The fixture covers both slot representations that can be reached this way (an `int` slot and
/// a `string` slot, which owns its payload), a second class declaring the SAME property name so
/// the dispatch has to discriminate on the class id rather than on the name alone, and an
/// unrelated stdClass receiver so the dynamic-property fallback is still exercised.
#[test]
fn test_declared_property_write_through_a_mixed_receiver_reaches_the_object() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public int $k = 1;
    public string $s = "a";
}
class Crate {
    public int $k = 100;
}
function pick(int $which): mixed {
    if ($which === 0) { return new Box(); }
    if ($which === 1) { return new Crate(); }
    return new stdClass();
}
$b = pick(0);
$b->k = 4;
$b->s = "z";
$c = pick(1);
$c->k = 7;
$d = pick(2);
$d->k = 9;
echo $b->k . "|" . $b->s . "|" . $c->k . "|" . $d->k;
"#,
    );
    assert_eq!(out, "4|z|7|9");
}

/// Writes through a mixed receiver must still enforce private and protected visibility.
#[test]
fn test_mixed_receiver_write_to_inaccessible_declared_properties_throws() {
    let out = compile_and_run(
        r#"<?php
class HiddenSlots {
    private int $secret = 1;
    protected int $guard = 2;
    public function readSecret(): int { return $this->secret; }
    public function readGuard(): int { return $this->guard; }
}
function writeSecret(mixed $object): void { $object->secret = 9; }
function writeGuard(mixed $object): void { $object->guard = 8; }
$object = new HiddenSlots();
try { writeSecret($object); echo "no throw;"; }
catch (Error $error) { echo $error->getMessage() . ";"; }
echo $object->readSecret() . ";";
try { writeGuard($object); echo "no throw;"; }
catch (Error $error) { echo $error->getMessage() . ";"; }
echo $object->readGuard();
"#,
    );
    assert_eq!(
        out,
        "Cannot access private property HiddenSlots::$secret;1;Cannot access protected property HiddenSlots::$guard;2"
    );
}

/// Verifies an ordinary runtime-name property access whose name collides with a STRICT ancestor's
/// private property addresses a DYNAMIC property, while the declaring scope keeps its own slot.
///
/// php 7.4 removed shadow properties, so `P`'s `private int $n` is not in `C`'s by-name table:
/// measured against php 8.5.10, this fixture prints `false;1/5/1;true;1/6;3` and deprecates the
/// creation of `C::$zz` and `C::$n` exactly once each. Both values exist side by side afterwards,
/// the outside runtime-name read answers 5 from the hash while `P::readN()` and the PARENT-scope
/// runtime-name read `$this->{$key}` both still answer 1 from the private slot.
///
/// The backend's runtime-name ladder used to be built from the physical slot table with no scope
/// input, so `isset()` reported the ancestor's slot, the read returned its value and the write
/// overwrote it. The `#[AllowDynamicProperties]` child and the stdClass receiver are the controls
/// for the two storage shapes that were already name-addressable.
///
/// The parent-scope probe ECHOES instead of returning on purpose. An inherited method with an
/// undeclared return type whose inferred type is `mixed` is double-boxed at a SUBCLASS call site,
/// which prints a raw pointer; that defect is unrelated to property identity (an assoc-array
/// element read reproduces it), and a declared return type here would hide it rather than leave
/// it visible for its own fix.
#[test]
fn test_runtime_name_write_colliding_with_an_ancestor_private_creates_a_dynamic_property() {
    let out = compile_and_run_capture(
        r#"<?php
class P {
    private int $n = 1;
    public function readN(): int { return $this->n; }
    public function showDyn(string $key): void { echo $this->{$key}; }
}
class C extends P {}
#[AllowDynamicProperties]
class Open extends P {}
$c = new C();
$key = "n";
clone($c, ["zz" => 0]);
echo var_export(isset($c->{$key}), true) . ";";
$c->{$key} = 5;
echo $c->readN() . "/" . $c->{$key} . "/";
$c->showDyn("n");
echo ";" . var_export(isset($c->{$key}), true) . ";";
$open = new Open();
$open->{$key} = 6;
echo $open->readN() . "/" . $open->{$key} . ";";
$plain = new stdClass();
$plain->{$key} = 3;
echo $plain->{$key};
"#,
    );
    assert_eq!(out.stdout, "false;1/5/1;true;1/6;3");
    assert_eq!(
        out.diagnostics
            .matches("Creation of dynamic property C::$n is deprecated")
            .count(),
        1,
        "{}",
        out.stderr
    );
    assert!(
        !out.diagnostics.contains("Open::$n") && !out.diagnostics.contains("stdClass::$n"),
        "an opted-in class and stdClass must not deprecate: {}",
        out.stderr
    );
}

/// Verifies a runtime-name write php REFUSES raises the catchable `Error` instead of storing.
///
/// A strict ancestor's private name is invisible and becomes a dynamic property, but a private
/// property declared by the receiver's OWN class, and a protected one reached from an unrelated
/// scope, are different answers: php raises `Error` and leaves the storage alone. The runtime-name
/// ladder used to carry no visibility check at all, so both wrote the physical slot, which is a
/// private-storage escape that a literal name is refused at compile time for.
///
/// Both messages are php 8.5.10's verbatim wording, with no scope suffix, and both readers below
/// prove the slot still holds its default.
#[test]
fn test_runtime_name_write_to_an_inaccessible_property_raises_the_php_error() {
    let out = compile_and_run(
        r#"<?php
class D { private int $n = 1; public function readN(): int { return $this->n; } }
class Prot { protected int $p = 1; public function readP(): int { return $this->p; } }
class Outsider { public function poke(Prot $o, string $key): void { $o->{$key} = 9; } }
$d = new D();
$key = "n";
try { $d->{$key} = 5; echo "no throw;"; } catch (Error $e) { echo $e->getMessage() . ";"; }
echo $d->readN() . ";";
$p = new Prot();
try { (new Outsider())->poke($p, "p"); echo "no throw;"; } catch (Error $e) { echo $e->getMessage() . ";"; }
echo $p->readP();
"#,
    );
    assert_eq!(
        out,
        "Cannot access private property D::$n;1;Cannot access protected property Prot::$p;1"
    );
}

/// Verifies a runtime-name write selects the private slot the INVOCATION SCOPE owns, not the
/// receiver's shadowing one.
///
/// `Base` and `Child` both declare `private int $p`, so the name addresses two different pieces of
/// storage. The receiver's own by-name table resolves `p` to the CHILD's slot, so a ladder built
/// from it wrote the wrong property whenever the scope was `Base`. php selects the scope's slot:
/// measured against php 8.5.10, this prints `10:2;10:20`.
#[test]
fn test_runtime_name_write_selects_the_scope_private_slot_of_a_shadowed_property() {
    let out = compile_and_run(
        r#"<?php
class Base {
    private int $p = 1;
    public function readP(): int { return $this->p; }
    public function pokeChild(Child $o, string $key): void { $o->{$key} = 10; }
}
class Child extends Base {
    private int $p = 2;
    public function readC(): int { return $this->p; }
    public function pokeSelf(Child $o, string $key): void { $o->{$key} = 20; }
}
$c = new Child();
(new Base())->pokeChild($c, "p");
echo $c->readP() . ":" . $c->readC() . ";";
(new Child())->pokeSelf($c, "p");
echo $c->readP() . ":" . $c->readC();
"#,
    );
    assert_eq!(out, "10:2;10:20");
}

/// Prefix increment returns the value after coercion to an ordinary declared property type.
#[test]
fn test_typed_string_property_prefix_increment_returns_stored_string() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class TypedPrefixResult { public string $value = '5'; }
$object = new TypedPrefixResult();
var_dump(++$object->value, $object->value);
$dynamic = new TypedPrefixResult();
var_dump(++$dynamic->{'value'}, $dynamic->value);
class HookPrefixResult {
    public int $back = 5;
    public int $value {
        get { echo 'G'; return $this->back; }
        set { echo 'S'; $this->back = $value; }
    }
}
class MagicPrefixResult {
    public int $back = 5;
    public function __get(string $name): int { echo 'G'; return $this->back; }
    public function __set(string $name, mixed $value): void { echo 'S'; $this->back = (int)$value; }
}
$hook = new HookPrefixResult();
var_dump(++$hook->value, $hook->back);
$magic = new MagicPrefixResult();
var_dump(++$magic->value, $magic->back);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "string(1) \"6\"\nstring(1) \"6\"\n".repeat(2)
        + "GSint(6)\nint(6)\nGSint(6)\nint(6)\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Computed ordinary statement operands expire at their uses even without XML capability.
#[test]
fn test_computed_property_statement_capture_destructors() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ScopedNameResult {
    public function __toString(): string { echo 'name|'; return 'child'; }
    public function __destruct() { echo '~name|'; }
}
class ScopedTextResult {
    public function __toString(): string { echo 'text|'; return 'x'; }
    public function __destruct() { echo '~text|'; }
}
function scopedNameResult(): ScopedNameResult { return new ScopedNameResult(); }
function scopedTextResult(): ScopedTextResult { return new ScopedTextResult(); }
function scopedCaptureRun(): void {
    $root = new stdClass(); $root->child = new stdClass(); $root->child->value = 'p';
    $root->{scopedNameResult()}->value .= scopedTextResult();
    echo 'after|';
}
scopedCaptureRun();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "name|~name|text|~text|after|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Wrapping logic around a computed property assignment must not require a missing scope.
#[test]
fn test_computed_property_assignment_low_precedence_logic() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ComputedLogicNode { public int $count = 0; public ?int $maybe = null; }
function computedLogicKey(): int { return 0; }
function computedLogicFallback(string $name): bool { echo $name, '|'; return true; }
$rows = [new ComputedLogicNode()];
$rows[computedLogicKey()]->count += 1 or computedLogicFallback('or');
$rows[computedLogicKey()]->count += 1 and computedLogicFallback('and');
$rows[computedLogicKey()]->count += 1 xor computedLogicFallback('xor');
$rows[computedLogicKey()]->maybe ??= 1 or computedLogicFallback('coalesce');
var_dump($rows[0]->count, $rows[0]->maybe);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "and|xor|int(3)\nint(1)\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A property name computed for one access (`$o->{(string) $mixed}`) is a
/// temporary string the access only reads. Neither the write nor the read
/// released it, so each access leaked one block.
#[test]
fn test_computed_dynamic_property_name_is_released() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function name_of(int $i): mixed {
    return $i % 2 === 0 ? "alpha" : "beta";
}
$total = 0;
for ($i = 0; $i < 50; $i++) {
    $o = new stdClass();
    $o->{(string) name_of($i)} = $i;
    $o->{(string) name_of($i + 1)} = 1;
    $total += $o->{(string) name_of($i)};
}
echo $total, "\n";
"#,
    );
    assert!(out.success, "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "1225\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Erased prefix operations preserve typed storage and one hook pair without loading XML.
#[test]
fn test_erased_property_prefix_results_preserve_typed_storage() {
    let source = r#"<?php
class ErasedPrefixString { public string $value = '5'; }
class ErasedPrefixDeclaredMagic {
    public string $value = '5';
    public function __get(string $name): mixed { echo 'unexpected-get'; return '5'; }
    public function __set(string $name, mixed $value): void { echo 'unexpected-set'; }
}
class ErasedPrefixHook {
    public string $value = '5' {
        get { echo 'G'; return $this->value; }
        set { echo 'S'; $this->value = $value; }
    }
}
function erasedPrefixNamed(mixed $object): mixed { return ++$object->value; }
function erasedPrefixDynamic(mixed $object, string $name): mixed { return --$object->{$name}; }
foreach ([new ErasedPrefixString(), new ErasedPrefixDeclaredMagic(), new ErasedPrefixHook()] as $object) {
    var_dump(erasedPrefixNamed($object), erasedPrefixDynamic($object, 'value'));
}
"#;
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(source);
    let expected = "string(1) \"6\"\nstring(1) \"5\"\n".repeat(2) + "GSGSint(6)\nint(5)\n";
    preserve_stdout_mismatches(source, &assembly, std::slice::from_ref(&out), &[&expected]);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Erased compound stores keep assignment errors independently of XML capability reachability.
#[test]
fn test_erased_compound_property_null_errors_bundle() {
    let body = r#"
function compoundNamedFailure(mixed $object): mixed {
    try { return $object->value .= 'x'; }
    catch (Error $error) { echo $error->getMessage(), '|'; unset($error); return null; }
}
function compoundDynamicFailure(mixed $object, string $name): void {
    try { $object->{$name} .= 'x'; }
    catch (Error $error) { echo $error->getMessage(), '|'; unset($error); }
    try { $object->{$name} += 2; }
    catch (Error $error) { echo $error->getMessage(), '|'; unset($error); }
}
compoundNamedFailure(null); compoundDynamicFailure(null, 'value');
"#;
    for xml in [false, true] {
        if xml && crate::support::skip_without_xml_native("test_erased_compound_property_null_errors_bundle") { continue; }
        let capability = if xml {
            "class CompoundFailureXmlCapability extends SimpleXMLElement {} $capability = new CompoundFailureXmlCapability('<r/>'); unset($capability);"
        } else { "" };
        let source = format!("<?php {capability} {body}");
        let out = compile_and_run_with_heap_debug(&source);
        assert!(out.success, "xml={xml}: stdout={} stderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, "Attempt to assign property \"value\" on null|".repeat(3), "xml={xml}");
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "xml={xml}: {}", out.stderr);
        assert!(!out.stderr.contains("Warning:"), "xml={xml}: {}", out.stderr);
    }
}

/// An undeclared write on an ordinary PHP 8.5 class creates a per-instance dynamic property with
/// PHP's deprecation notice; the entry then participates in reads, `isset()`, `unset()` and the
/// warning a later read reports once the entry is gone.
#[test]
fn test_undeclared_property_write_creates_a_deprecated_dynamic_property() {
    let out = compile_and_run_capture(
        r#"<?php
class PlainDynamic { public int $x = 1; }
$b = new PlainDynamic();
$b->y = 3;
echo $b->y, "\n";
// The documented declared-class JSON contract keeps dynamic entries out of `json_encode()`;
// `var_dump()`, `print_r()` and `var_export()` list them.
echo json_encode($b), "\n";
var_dump(isset($b->y), isset($b->z));
unset($b->y);
var_dump(isset($b->y));
var_dump($b->y);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "3\n{\"x\":1}\nbool(true)\nbool(false)\nbool(false)\nNULL\n",
        "{}",
        out.stderr
    );
    assert_eq!(
        out.stderr
            .matches("Deprecated: Creation of dynamic property PlainDynamic::$y is deprecated")
            .count(),
        1,
        "{}",
        out.stderr
    );
    assert_eq!(
        out.stderr
            .matches("Warning: Undefined property: PlainDynamic::$y")
            .count(),
        1,
        "{}",
        out.stderr
    );
    assert!(
        !out.stderr.contains("PlainDynamic::$z"),
        "isset() of a missing dynamic name must stay silent: {}",
        out.stderr
    );
}

/// `#[\AllowDynamicProperties]` keeps its exemption: the same write stores the value without the
/// creation notice.
#[test]
fn test_allow_dynamic_properties_class_still_creates_without_a_notice() {
    let out = compile_and_run_capture(
        r#"<?php
#[\AllowDynamicProperties]
class OpenDynamic { public int $x = 1; }
$b = new OpenDynamic();
$b->y = 3;
echo $b->y, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "3\n", "{}", out.stderr);
    assert!(
        !out.stderr.contains("Creation of dynamic property"),
        "{}",
        out.stderr
    );
}

/// A user `readonly` class compiles the write but raises php-src's exact catchable `Error` at
/// runtime, leaving the object unchanged.
#[test]
fn test_readonly_class_dynamic_property_write_raises_runtime_error() {
    let out = compile_and_run_capture(
        r#"<?php
readonly class ReadonlyDynamic {
    public function __construct(public int $x) {}
}
$b = new ReadonlyDynamic(1);
try {
    $b->y = 3;
    echo "stored\n";
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}
echo $b->x, "\n";
var_dump(isset($b->y));
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "Cannot create dynamic property ReadonlyDynamic::$y\n1\nbool(false)\n",
        "{}",
        out.stderr
    );
}

/// A dynamic-property write through an untyped parameter must reserve the hash on every class
/// the runtime receiver can be. Call-site specialization used to record only the first observed
/// class, so a later instance crashed in the mixed write ladder.
#[test]
fn test_untyped_parameter_dynamic_write_reserves_every_receiver_class() {
    let out = compile_and_run_capture(
        r#"<?php
class UntypedWriteA { }
class UntypedWriteB { }
function untypedWrite($object) { $object->stored = 5; return $object; }
$a = untypedWrite(new UntypedWriteA());
$b = untypedWrite(new UntypedWriteB());
echo "written\n";
var_dump($a->stored, $b->stored);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "written\nint(5)\nint(5)\n", "{}", out.stderr);
    assert_eq!(
        out.stderr
            .matches("Deprecated: Creation of dynamic property")
            .count(),
        2,
        "{}",
        out.stderr
    );
}

/// A declared public property on a class that also declares `__set` keeps its direct slot
/// write through an untyped parameter: php only consults the accessor for a name it cannot
/// resolve to a visible slot.
#[test]
fn test_untyped_parameter_public_property_write_bypasses_magic_set() {
    let out = compile_and_run(
        r#"<?php
class UntypedPublicMagic {
    public int $value = 0;
    public function __set($name, $value) { echo "set:$name\n"; }
}
function untypedPublicWrite($box) { $box->value = 7; return $box; }
$box = untypedPublicWrite(new UntypedPublicMagic());
echo $box->value, "\n";
"#,
    );
    assert_eq!(out, "7\n");
}
