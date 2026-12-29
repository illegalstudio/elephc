//! Purpose:
//! End-to-end tests for PHP reference machinery: aliasing a local to an object
//! property (`$x = &$obj->prop`) with write-through in both directions, by-reference
//! function/method returns (`function &f()`, `function &m()`), capturing them with
//! `$x = &call()`, object properties passed to by-reference method/constructor parameters,
//! and the constant-propagation soundness fix for reference-bound locals.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A reference property's slot holds a pointer to a 16-byte ref-cell; reads and writes
//!   on either the local alias or the property dereference the shared cell, so a write
//!   through one side is observed through the other.
//! - Resolved by-reference returns transfer a managed cell owner to `$x = &call()`;
//!   borrowed cells remain non-owning. Ordinary value calls copy the referenced value.
//! - Every raw cell pointer travels in the integer result register, including cells
//!   containing a string pair or a float, without using string/float result registers.

use crate::support::*;

/// A fresh by-reference foreach value must be canonical null when the source is empty.
/// Capturing it by reference immediately afterwards exercises the raw-to-ref-cell path,
/// which previously promoted an uninitialized frame word when the loop ran zero times.
#[test]
fn test_empty_foreach_initializes_fresh_by_ref_value_before_capture() {
    let out = compile_and_run(
        r#"<?php
$items = [1];
array_pop($items);
foreach ($items as &$value) {
}
$read = function () use (&$value): mixed {
    return $value;
};
echo is_null($read()) ? "null" : "not-null";
$value = "updated";
echo "|", $read();
"#,
    );
    assert_eq!(out, "null|updated");
}

/// `$x = &$obj->prop` aliases a scalar property: writing the local updates the property
/// and writing the property updates the local (write-through in both directions).
#[test]
fn test_reference_to_scalar_property_writes_through_both_ways() {
    let out = compile_and_run(
        "<?php
        class C { public int $v = 1; }
        $o = new C();
        $r = &$o->v;
        $r = 5;
        echo $o->v, \"\\n\";
        $o->v = 9;
        echo $r, \"\\n\";",
    );
    assert_eq!(out, "5\n9\n");
}

/// A later local alias promotes the unbound path after a conditional property reference.
#[test]
fn test_conditional_property_reference_then_local_alias() {
    let out = compile_and_run(
        r#"<?php
class ConditionalRefBox { public int $value = 1; }
function update_conditional_ref(bool $bind): int {
    $local = 1;
    $box = new ConditionalRefBox();
    if ($bind) {
        $local =& $box->value;
    }
    $alias =& $local;
    $alias = 7;
    return $local;
}
echo update_conditional_ref(false) . '|' . update_conditional_ref(true);
"#,
    );
    assert_eq!(out, "7|7");
}

/// `$x = &$obj->prop` aliases an array property: appends through the alias are observed
/// through the property, and clearing the alias to `[]` empties the property (the shape
/// used by `$instanceof = []` after capturing a reference).
#[test]
fn test_reference_to_array_property_appends_and_clears() {
    let out = compile_and_run(
        "<?php
        class C { public array $v = []; }
        $o = new C();
        $r = &$o->v;
        $r[] = 1;
        $r[] = 2;
        echo implode(',', $o->v), \"\\n\";
        $r = [];
        echo count($o->v), \"\\n\";
        $r[] = 9;
        echo $o->v[0], \"\\n\";",
    );
    assert_eq!(out, "1,2\n0\n9\n");
}

/// Reassigning the reference to a non-empty, differently-typed array literal boxes the
/// literal's elements so the property's `Array(Mixed)` reads stay valid (regression: the
/// raw `Array(Int)`/`Array(Str)` payload was stored unboxed and read back as garbage).
#[test]
fn test_reference_array_reassigned_to_typed_literal_boxes_elements() {
    let out = compile_and_run(
        "<?php
        class C { public array $v = []; }
        $o = new C();
        $r = &$o->v;
        $r[] = 1;
        echo implode(',', $o->v), \"\\n\";
        $r = [42, 43];
        echo implode(',', $o->v), \"\\n\";
        echo $o->v[0], \"\\n\";
        echo count($o->v), \"\\n\";
        $r = ['a', 'b', 'c'];
        echo implode('-', $o->v), \"\\n\";",
    );
    assert_eq!(out, "1\n42,43\n42\n2\na-b-c\n");
}

/// The property keeps its declared default until the reference writes through it.
#[test]
fn test_reference_property_keeps_default_until_written() {
    let out = compile_and_run(
        "<?php
        class C { public int $v = 7; }
        $o = new C();
        echo $o->v, \"\\n\";
        $r = &$o->v;
        echo $r, \"\\n\";
        $r = 11;
        echo $o->v, \"\\n\";",
    );
    assert_eq!(out, "7\n7\n11\n");
}

/// A side-effecting receiver in a target-direction property bind is evaluated once, and the
/// resulting object reference property survives main-frame cleanup.
#[test]
fn test_target_reference_to_temporary_receiver_evaluates_once() {
    let out = compile_and_run(
        r#"<?php
class TmpReceiver { public $value; }
function index_once(): int { global $calls; $calls++; return 0; }
$calls = 0;
$items = [new TmpReceiver];
$source = 1;
$items[index_once()]->value =& $source;
$source = 5;
var_dump($items[0]->value, $calls);
"#,
    );
    assert_eq!(out, "int(5)\nint(1)\n");
}

/// A by-reference free function returns a reference to a property; `$x = &f()` aliases it
/// and a write through `$x` updates the property.
#[test]
fn test_by_reference_function_return_aliases_property() {
    let out = compile_and_run(
        "<?php
        class C { public int $v = 10; }
        function &getv(C $o) { return $o->v; }
        $o = new C();
        $r = &getv($o);
        $r = 77;
        echo $o->v, \"\\n\";",
    );
    assert_eq!(out, "77\n");
}

/// A by-reference method returns a reference to `$this->prop`; `$x = &$o->m()` aliases it
/// and appends through the alias update the property's array.
#[test]
fn test_by_reference_method_return_aliases_property() {
    let out = compile_and_run(
        "<?php
        class Box {
            public array $items = [];
            public function &ref() { return $this->items; }
        }
        $b = new Box();
        $r = &$b->ref();
        $r[] = 'x';
        $r[] = 'y';
        echo implode(',', $b->items), \"\\n\";",
    );
    assert_eq!(out, "x,y\n");
}

/// Plain local-to-local aliasing writes through in both directions, even when a write
/// goes through the other alias between reads (regression: reference-bound locals must
/// not carry stale propagated constants).
#[test]
fn test_local_alias_write_through_not_constant_folded() {
    let out = compile_and_run(
        "<?php
        $a = 1;
        $b = &$a;
        $b = 5;
        $a = 7;
        echo $b, \"\\n\";",
    );
    assert_eq!(out, "7\n");
}

/// A by-reference closure returning a captured object's property, called through a variable,
/// aliases the property so appends through the captured reference reach it.
#[test]
fn test_by_reference_closure_return_via_variable() {
    let out = compile_and_run(
        "<?php
        class C { public array $items = []; }
        $o = new C();
        $f = function &() use ($o) { return $o->items; };
        $ref = &$f();
        $ref[] = 'a';
        $ref[] = 'b';
        echo implode(',', $o->items), \"\\n\";",
    );
    assert_eq!(out, "a,b\n");
}

/// An immediately-invoked by-reference closure returning a captured object's property
/// aliases that property.
#[test]
fn test_by_reference_closure_immediate_invoke() {
    let out = compile_and_run(
        "<?php
        class C { public array $items = []; }
        $o = new C();
        $ref = &(function &() use ($o) { return $o->items; })();
        $ref[] = 'x';
        echo implode(',', $o->items), \"\\n\";",
    );
    assert_eq!(out, "x\n");
}

/// The Symfony KernelTrait::configureContainer shape: bind an arrow closure that returns a
/// reference to `$this->prop` to a loader, capture the reference, mutate it through the
/// reference, and clear it — all observed through the loader's property.
#[test]
fn test_closure_bind_by_reference_return_writes_through() {
    let out = compile_and_run(
        "<?php
        class Loader { public array $instanceof = []; }
        $loader = new Loader();
        $instanceof = &\\Closure::bind(fn &() => $this->instanceof, $loader, $loader)();
        $instanceof[] = 'RouteA';
        echo implode(',', $loader->instanceof), \"\\n\";
        $instanceof = [];
        echo count($loader->instanceof), \"\\n\";",
    );
    assert_eq!(out, "RouteA\n0\n");
}

/// `$x = &$obj->prop` aliases a `string` property: the cell pointer is one word, so the
/// write-through works despite the string ABI normally using a `{ptr,len}` register pair.
#[test]
fn test_reference_to_string_property_writes_through_both_ways() {
    let out = compile_and_run(
        "<?php
        class C { public string $s = \"init\"; }
        $o = new C();
        $r = &$o->s;
        $r = \"viaref\";
        echo $o->s, \"\\n\";
        $o->s = \"viaprop\";
        echo $r, \"\\n\";",
    );
    assert_eq!(out, "viaref\nviaprop\n");
}

/// `$x = &$obj->prop` aliases a `float` property: the cell pointer is one word, so the
/// write-through works despite floats normally returning in a floating-point register.
#[test]
fn test_reference_to_float_property_writes_through_both_ways() {
    let out = compile_and_run(
        "<?php
        class C { public float $f = 1.5; }
        $o = new C();
        $r = &$o->f;
        $r = 3.25;
        echo $o->f, \"\\n\";
        $o->f = 9.75;
        echo $r, \"\\n\";",
    );
    assert_eq!(out, "3.25\n9.75\n");
}

/// A by-reference free function returning a `string` property: the caller binds the cell
/// pointer (one word) and a write through the alias updates the property.
#[test]
fn test_by_reference_function_returns_string_property() {
    let out = compile_and_run(
        "<?php
        class C { public string $s = \"init\"; }
        function &slot(C $o): string { return $o->s; }
        $o = new C();
        $r = &slot($o);
        $r = \"viafunc\";
        echo $o->s, \"\\n\";",
    );
    assert_eq!(out, "viafunc\n");
}

/// A by-reference free function returning a `float` property aliases it through the cell
/// pointer rather than the float result register.
#[test]
fn test_by_reference_function_returns_float_property() {
    let out = compile_and_run(
        "<?php
        class C { public float $f = 1.5; }
        function &slot(C $o): float { return $o->f; }
        $o = new C();
        $r = &slot($o);
        $r = 9.75;
        echo $o->f, \"\\n\";",
    );
    assert_eq!(out, "9.75\n");
}

/// A by-reference method returning a `string` property aliases `$this->prop`; the method
/// call result is stored single-word so the alias dereferences the right cell.
#[test]
fn test_by_reference_method_returns_string_property() {
    let out = compile_and_run(
        "<?php
        class Holder {
            public string $tag = \"h0\";
            public function &tagSlot(): string { return $this->tag; }
        }
        $h = new Holder();
        $t = &$h->tagSlot();
        $t = \"viamethod\";
        echo $h->tag, \"\\n\";",
    );
    assert_eq!(out, "viamethod\n");
}

/// The Symfony-shaped immediate-invoke `Closure::bind` over a `string` property: the bound
/// closure returns a reference to `$this->prop`, captured and mutated through the alias.
#[test]
fn test_closure_bind_by_reference_string_property() {
    let out = compile_and_run(
        "<?php
        class C { public string $s = \"init\"; }
        $c = new C();
        $ref = &\\Closure::bind(fn &() => $this->s, $c, $c)();
        $ref = \"bound\";
        echo $c->s, \"\\n\";
        $c->s = \"viaprop\";
        echo $ref, \"\\n\";",
    );
    assert_eq!(out, "bound\nviaprop\n");
}

/// A by-reference `Closure::bind` stored in a variable and called separately (not invoked
/// immediately) still aliases the bound property: the assignment tracks the bound closure as a
/// static callable so `$bound()` lowers to a direct call carrying the cell pointer, instead of
/// the generic descriptor invoker which would box the result.
#[test]
fn test_closure_bind_by_reference_stored_in_variable() {
    let out = compile_and_run(
        "<?php
        class C { public array $items = []; }
        $o = new C();
        $bound = \\Closure::bind(fn &() => $this->items, $o, $o);
        $ref = &$bound();
        $ref[] = 'x';
        $ref[] = 'y';
        echo implode(',', $o->items), \"\\n\";
        $ref = [];
        echo count($o->items), \"\\n\";",
    );
    assert_eq!(out, "x,y\n0\n");
}

/// The same variable-stored by-reference `Closure::bind` over a `string` property: the cell
/// pointer survives the call boundary and write-through works both ways.
#[test]
fn test_closure_bind_by_reference_stored_in_variable_string() {
    let out = compile_and_run(
        "<?php
        class C { public string $s = \"init\"; }
        $o = new C();
        $bound = \\Closure::bind(fn &() => $this->s, $o, $o);
        $ref = &$bound();
        $ref = \"changed\";
        echo $o->s, \"\\n\";
        $o->s = \"viaprop\";
        echo $ref, \"\\n\";",
    );
    assert_eq!(out, "changed\nviaprop\n");
}

/// Two locals aliasing the same property both observe a write through either side.
#[test]
fn test_two_locals_aliasing_same_property() {
    let out = compile_and_run(
        "<?php
        class C { public int $v = 0; }
        $o = new C();
        $a = &$o->v;
        $b = &$o->v;
        $a = 3;
        echo $b, \"\\n\";
        $b = 8;
        echo $o->v, \"\\n\";",
    );
    assert_eq!(out, "3\n8\n");
}

/// `$b =& $a[0]` aliases an indexed-array int element: writing the local updates the array
/// element in place (write-through from the alias to the array).
#[test]
fn test_ref_alias_array_element_int() {
    let out = compile_and_run(r#"<?php $a = [1, 2]; $b =& $a[0]; $b = 9; echo $a[0];"#);
    assert_eq!(out, "9");
}

/// `$b =& $a[0]` aliases an indexed-array int element: reading the local after the array is
/// mutated through another path reflects the change (write-through from the array to the alias).
#[test]
fn test_ref_alias_array_element_int_readback() {
    let out = compile_and_run(
        r#"<?php $a = [1, 2]; $b =& $a[0]; $a[0] = 7; echo $b;"#,
    );
    assert_eq!(out, "7");
}

/// `$b =& $a[0]` aliases an indexed-array string element: writing the local updates the array
/// element's pointer and length in place.
#[test]
fn test_ref_alias_array_element_string() {
    let out = compile_and_run(
        r#"<?php $a = ["hello", "world"]; $b =& $a[0]; $b = "HEY"; echo $a[0];"#,
    );
    assert_eq!(out, "HEY");
}

/// `$b =& $a[1]` aliases a non-zero indexed-array int element: the address computation must
/// scale by the element size and skip the header correctly.
#[test]
fn test_ref_alias_array_element_nonzero_index() {
    let out = compile_and_run(
        r#"<?php $a = [10, 20, 30]; $b =& $a[1]; $b = 99; echo $a[1];"#,
    );
    assert_eq!(out, "99");
}

/// Keeps a captured reference and its originally typed array on the same boxed storage representation.
#[test]
fn test_ref_alias_array_element_capture_retyping() {
    let out = compile_and_run(r#"<?php
$a = [1, 2];
$copy = $a;
$b =& $a[0];
$set = function (mixed $value) use (&$b): void { $b = $value; };
$set(9);
echo $a[0], ":", $b, "\n";
$set("updated");
echo $a[0], ":", $b, "\n";
$set(null);
echo is_null($a[0]) ? "null" : "wrong", ":", is_null($b) ? "null" : "wrong", "\n";
echo $copy[0], ":", $copy[1], "\n";
"#);
    assert_eq!(out, "9:9\nupdated:updated\nnull:null\n1:2\n");
}

/// An object property may be passed to a user method's by-reference parameter.
///
/// The call is lowered as a hidden temporary plus a write-back, so the callee's mutation
/// reaches the property without evaluating the receiver twice.
#[test]
fn test_property_argument_binds_to_method_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
class Value { public function __construct(public int $number) {} }
class Box { public function __construct(public Value $value) {} }
class Ops {
    public function bump(Value &$value): void {
        $value = new Value($value->number + 1);
    }
    public function swap(Value &$left, Value &$right): void {
        $temp = $left;
        $left = $right;
        $right = $temp;
    }
}
$first = new Box(new Value(1));
$second = new Box(new Value(3));
$ops = new Ops();
$ops->bump($first->value);
$ops->swap($first->value, $second->value);
echo $first->value->number, ",", $second->value->number, "\n";
"#,
    );
    assert_eq!(out, "3,2\n");
}

/// A constructor by-reference parameter accepts an object property place too.
#[test]
fn test_property_argument_binds_to_constructor_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
class Value { public function __construct(public int $number) {} }
class Box { public Value $value; }
class Reset { public function __construct(Value &$value) { $value = new Value(9); } }
$box = new Box();
$box->value = new Value(1);
new Reset($box->value);
echo $box->value->number, "\n";
"#,
    );
    assert_eq!(out, "9\n");
}

/// A union holding the declared class plus `false`/`null` is guarded at the call boundary.
#[test]
fn test_object_union_arguments_throw_type_error_for_non_object_alternative() {
    let out = compile_and_run(
        r#"<?php
class Marker {}
class Provider {
    public function absent(): Marker|false { return false; }
    public function nullValue(): ?Marker { return null; }
    public function present(): Marker|false { return new Marker(); }
}
class Sink {
    public function __construct(Marker $value) {}
    public function take(Marker $value): string { return "taken"; }
}
$sink = new Sink(new Marker());
$provider = new Provider();
try {
    $sink->take($provider->absent());
} catch (TypeError $error) {
    $message = $error->getMessage();
    echo str_starts_with($message, 'Sink::take(): Argument #1 ($value) must be of type Marker, false given, called in ') ? "prefix-ok" : $message;
    echo str_contains($message, " on line ") ? ":line-ok\n" : ":no-line\n";
}
try {
    $sink->take($provider->nullValue());
} catch (TypeError $error) {
    $message = $error->getMessage();
    echo str_starts_with($message, 'Sink::take(): Argument #1 ($value) must be of type Marker, null given, called in ') ? "prefix-ok" : $message;
    echo str_contains($message, " on line ") ? ":line-ok\n" : ":no-line\n";
}
try {
    new Sink($provider->absent());
} catch (TypeError $error) {
    $message = $error->getMessage();
    echo str_starts_with($message, 'Sink::__construct(): Argument #1 ($value) must be of type Marker, false given, called in ') ? "prefix-ok" : $message;
    echo str_contains($message, " on line ") ? ":line-ok\n" : ":no-line\n";
}
echo $sink->take($provider->present()), "\n";
"#,
    );
    assert_eq!(
        out,
        "prefix-ok:line-ok\nprefix-ok:line-ok\nprefix-ok:line-ok\ntaken\n"
    );
}

/// Guards a union-typed local even after its storage widened to a boxed Mixed cell.
///
/// The checker accepted `Marker|false`, but lowering saw only Mixed and skipped the guard,
/// then passed `false` as a raw object pointer. The catch block must also stay reachable:
/// the callee is pure, so the exception analysis has to treat the guard as a throw site.
#[test]
fn test_object_union_locals_throw_catchable_type_error() {
    let out = compile_and_run(
        r#"<?php
class Marker {}
function take(Marker $m): string { return "taken"; }
$w = $argc > 5 ? new Marker() : false;
try {
    take($w);
} catch (TypeError $error) {
    $message = $error->getMessage();
    echo str_starts_with($message, 'take(): Argument #1 ($m) must be of type Marker, false given, called in ') ? "prefix-ok" : $message;
    echo str_contains($message, " on line ") ? ":line-ok\n" : ":no-line\n";
}
$v = (function (): Marker|false { return false; })();
try {
    take($v);
} catch (TypeError $error) {
    echo str_starts_with($error->getMessage(), 'take(): Argument #1 ($m) must be of type Marker, false given, called in ') ? "prefix-ok\n" : $error->getMessage();
}
$ok = $argc < 5 ? new Marker() : false;
echo take($ok), "\n";
"#,
    );
    assert_eq!(out, "prefix-ok:line-ok
prefix-ok
taken
");
}

/// A nullsafe method call rewrites object-property by-reference arguments in its call branch.
#[test]
fn test_property_argument_binds_through_nullsafe_method_call() {
    let out = compile_and_run(
        r#"<?php
class Value { public function __construct(public int $number) {} }
class Box { public function __construct(public Value $value) {} }
class Ops {
    public function swap(Value &$left, Value &$right): void {
        $temp = $left;
        $left = $right;
        $right = $temp;
    }
}
$ops = new Ops();
$first = new Box(new Value(1));
$second = new Box(new Value(2));
$ops?->swap($first->value, $second->value);
echo $first->value->number, ",", $second->value->number, "\n";
"#,
    );
    assert_eq!(out, "2,1\n");
}

/// Scalar, string, array, and mixed properties bind by reference through a method call.
#[test]
fn test_scalar_and_array_property_arguments_bind_by_reference() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public int $number = 1;
    public string $label = "a";
    public array $items = [1];
    public mixed $mixed = 0;
}
class Ops {
    public function bump(int &$number): void { $number++; }
    public function append(string &$label): void { $label .= "!"; }
    public function addItem(array &$items): void { $items[] = 9; }
    public function setMixed(mixed &$mixed): void { $mixed = "x"; }
}
$box = new Box();
$ops = new Ops();
$ops->bump($box->number);
$ops->append($box->label);
$ops->addItem($box->items);
$ops->setMixed($box->mixed);
echo $box->number, ",", $box->label, ",", count($box->items), ",", $box->mixed, "\n";
"#,
    );
    assert_eq!(out, "2,a!,2,x\n");
}

/// Union and nullable properties bind by reference with their runtime type preserved.
#[test]
fn test_union_and_nullable_property_arguments_bind_by_reference() {
    let out = compile_and_run(
        r#"<?php
class Box { public int|string $value = 1; public ?int $maybe = 1; }
class Ops {
    public function setUnion(int|string &$value): void { $value = "x"; }
    public function setNullable(?int &$value): void { $value = 5; }
}
$box = new Box();
$ops = new Ops();
$ops->setUnion($box->value);
$ops->setNullable($box->maybe);
var_dump($box->value, $box->maybe);
"#,
    );
    assert_eq!(out, "string(1) \"x\"\nint(5)\n");
}

/// A free function accepts an object property as a by-reference argument.
#[test]
fn test_property_argument_binds_to_free_function_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
class Box { public int $number = 1; }
function bump(int &$number): void { $number++; }
$box = new Box();
bump($box->number);
echo $box->number, "\n";
"#,
    );
    assert_eq!(out, "2\n");
}

/// A static property binds to a static method's by-reference parameter.
#[test]
fn test_static_property_argument_binds_to_static_method_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
class Box { public static int $number = 1; public static array $items = [1]; }
class Ops {
    public static function bump(int &$number): void { $number++; }
    public static function addItem(array &$items): void { $items[] = 9; }
}
Ops::bump(Box::$number);
Ops::addItem(Box::$items);
echo Box::$number, ",", count(Box::$items), "\n";
"#,
    );
    assert_eq!(out, "2,2\n");
}

/// A bare `array &$items` parameter accepts associative storage and forwards it to another
/// by-reference declaration without requiring a packed array contract.
#[test]
fn test_array_reference_parameters_forward_associative_storage() {
    let out = compile_and_run(
        r#"<?php
class Store {
    public static function inner(array &$items): void { $items["k"] = 1; }
}
function forward(array &$items): void { Store::inner($items); }
$items = ["k" => 0, "other" => 2];
forward($items);
echo $items["k"], "|", $items["other"], "\n";
"#,
    );
    assert_eq!(out, "1|2\n");
}

/// By-reference variadics accept scalar, string, mixed, object, static, union, and nullable
/// property places through the same hidden write-back.
#[test]
fn test_variadic_by_ref_property_arguments() {
    let out = compile_and_run(
        r#"<?php
class Value { public function __construct(public int $number) {} }
class Box {
    public int $integer = 1;
    public string $label = "a";
    public mixed $mixed = 0;
    public Value $value;
    public int|string $union = 1;
    public ?int $nullable = 1;
    public static int $static = 1;
}
function collect(&...$refs): void {
    $refs[0] = 9;
    $refs[1] = "b";
    $refs[2] = "x";
    $refs[3] = new Value(7);
    $refs[4] = "u";
    $refs[5] = 5;
    $refs[6] = 6;
}
$box = new Box();
$box->value = new Value(1);
collect(
    $box->integer,
    $box->label,
    $box->mixed,
    $box->value,
    $box->union,
    $box->nullable,
    Box::$static,
);
var_dump($box->integer, $box->label, $box->mixed, $box->value->number, $box->union, $box->nullable, Box::$static);
"#,
    );
    assert_eq!(
        out,
        "int(9)\nstring(1) \"b\"\nstring(1) \"x\"\nint(7)\nstring(1) \"u\"\nint(5)\nint(6)\n"
    );
}

/// Rejects a variadic by-reference write that violates the target property's declared type.
///
/// The callee receives boxed Mixed ref cells, so the write-back must apply php-src's typed
/// property check before unboxing; otherwise an int assigned through a `Value` property is
/// stored as a raw object pointer.
#[test]
fn test_by_reference_variadic_property_writeback_rejects_mismatched_types() {
    let out = compile_and_run(
        r#"<?php
class Value { public function __construct(public int $number) {} }
class Box { public Value $v; public int $n = 0; function __construct() { $this->v = new Value(0); } }
function setIdx(&...$refs): void { $refs[0] = 7; }
function setStr(&...$refs): void { $refs[0] = "abc"; }
function setVal(&...$refs): void { $refs[0] = new Value(5); }
function setInt(&...$refs): void { $refs[0] = 7; }
$b = new Box();
try { setIdx($b->v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$d = new Box();
try { setStr($d->n); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
setVal($b->v); echo $b->v->number, "\n";
setInt($d->n); echo $d->n, "\n";
"#,
    );
    assert_eq!(
        out,
        "Cannot assign int to reference held by property Box::$v of type Value\n\
Cannot assign string to reference held by property Box::$n of type int\n\
5\n\
7\n"
    );
}

/// Writes back through property receivers nested below another property or an array element.
#[test]
fn test_by_reference_nested_property_receivers_write_back() {
    let out = compile_and_run(
        r#"<?php
class Box { public int $n = 1; }
class Outer { public Box $box; function __construct() { $this->box = new Box(); } }
function inc(int &$x): void { $x++; }
$o = new Outer(); inc($o->box->n); echo $o->box->n, "\n";
$arr = [new Box()]; inc($arr[0]->n); echo $arr[0]->n, "\n";
"#,
    );
    assert_eq!(out, "2\n2\n");
}

/// Verifies property references bind at their source position and honor later property writes.
#[test]
fn test_by_reference_property_source_order_and_callee_mutation() {
    let out = compile_and_run(
        r#"<?php
class Box { public int $n = 1; }
$holder = null;
function noise(): int { global $holder; $holder->n = 50; return 2; }
function g(int $a, int &$b): void { $b = $b + 1; }
$box = new Box(); $holder = $box;
g(noise(), $box->n);
echo $box->n, "\n";

class Bump { public int $n = 1; public function bump(int &$v): void { $v = 9; $this->n = 7; } }
$bump = new Bump(); $bump->bump($bump->n);
echo $bump->n, "\n";

class Grab { public int $v = 5; }
function &grab(int &$x): int { return $x; }
$grab = new Grab(); $r = &grab($grab->v); $r = 99;
echo $grab->v, "\n";
"#,
    );
    assert_eq!(out, "51\n7\n99\n");
}

/// Verifies a numeric string outside the i64 range is rejected by a typed property reference.
#[test]
fn test_by_reference_property_writeback_rejects_out_of_range_numeric_strings() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; }
$payload = null;
function set(&...$refs): void { global $payload; $refs[0] = $payload; }
$c = new C();
foreach (["42", "999999999999999999999999", "9223372036854775807", "-9223372036854775809", 1e30] as $v) {
    $payload = $v;
    try { set($c->n); echo "ok ", $c->n, "\n"; }
    catch (Throwable $e) { echo "err ", $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        "ok 42\n\
err Cannot assign string to reference held by property C::$n of type int\n\
ok 9223372036854775807\n\
ok -9223372036854775808\n\
err Cannot assign float to reference held by property C::$n of type int\n"
    );
}

/// A declared property passed to a `mixed` by-reference parameter is validated against its
/// declared type after the call: an incompatible write raises PHP's reference-held `TypeError`
/// and leaves the property unchanged, while a compatible write is stored back.
#[test]
fn test_by_reference_typed_property_write_is_validated() {
    let out = compile_and_run(
        r#"<?php
class TypedPropertyReference { public string $value = "old"; }
function write_array(mixed &$slot): void { $slot = ["new"]; }
function write_string(mixed &$slot): void { $slot = "new"; }
$object = new TypedPropertyReference();
try {
    write_array($object->value);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
echo $object->value, "\n";
write_string($object->value);
echo $object->value, "\n";
"#,
    );
    assert_eq!(
        out,
        "Cannot assign array to reference held by property TypedPropertyReference::$value of type string\nold\nnew\n"
    );
}

/// A by-reference array element of a declared property still binds the property's reference
/// cell: the callee replaces the element in place.
#[test]
fn test_by_reference_property_array_element_writes_through() {
    let out = compile_and_run(
        r#"<?php
class ReferenceArrayBox { public array $items = [1]; }
function replace_element(mixed &$slot): void { $slot = 99; }
$box = new ReferenceArrayBox();
replace_element($box->items[0]);
var_dump($box->items);
"#,
    );
    assert_eq!(out, "array(1) {\n  [0]=>\n  int(99)\n}\n");
}

/// Nested and nullable property receivers resolve to a single declared property, so the
/// boxed-temporary write-back reaches them instead of dropping the callee's write.
#[test]
fn test_by_reference_nested_and_nullable_property_write_back() {
    let out = compile_and_run(
        r#"<?php
class ReferenceInner { public string $value = "inner"; }
class ReferenceOuter { public ReferenceInner $inner; public function __construct() { $this->inner = new ReferenceInner(); } }
function replace_text(mixed &$slot): void { $slot = "changed"; }
$outer = new ReferenceOuter();
replace_text($outer->inner->value);
echo $outer->inner->value, "\n";
function replace_nullable(?ReferenceInner $inner): void {
    replace_text($inner->value);
    echo $inner->value, "\n";
}
replace_nullable(new ReferenceInner());
"#,
    );
    assert_eq!(out, "changed\nchanged\n");
}

/// The reference-held diagnostic names the class that DECLARES the property, not the
/// receiver's subclass.
#[test]
fn test_by_reference_typed_property_names_declaring_class() {
    let out = compile_and_run(
        r#"<?php
class ReferenceBase { public string $value = "base"; }
class ReferenceSubclass extends ReferenceBase {}
function replace_with_array(mixed &$slot): void { $slot = []; }
$value = new ReferenceSubclass();
try {
    replace_with_array($value->value);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
echo $value->value, "\n";
"#,
    );
    assert_eq!(
        out,
        "Cannot assign array to reference held by property ReferenceBase::$value of type string\nbase\n"
    );
}

/// Verifies a by-reference parameter rooted in a concretely typed property writes back to the
/// declared property slot, preserving the property's int, string, and array types.
#[test]
fn test_by_reference_concretely_typed_property_parameter_write_back() {
    let out = compile_and_run(
        r#"<?php
class TypedReferenceBox { public int $number = 1; public string $text = "a"; public array $items = [1]; }
function increment_reference(int &$number): void { $number++; }
function extend_reference(string &$text): void { $text .= "!"; }
function append_reference(array &$items): void { $items[] = 2; }
$box = new TypedReferenceBox();
increment_reference($box->number);
extend_reference($box->text);
append_reference($box->items);
var_dump($box->number, $box->text, $box->items);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(2)\n",
            "string(2) \"a!\"\n",
            "array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n",
        )
    );
}

/// An untyped property is widened to boxed Mixed storage when passed by reference: a user
/// function and a re-typing builtin both write through the temporary back into the slot.
#[test]
fn test_by_reference_untyped_property_widens_storage() {
    let out = compile_and_run(
        r#"<?php
class UntypedReference { public $text = "x"; public $missing; }
function set_text(mixed &$slot): void { $slot = "42"; }
$box = new UntypedReference();
set_text($box->text);
var_dump($box->text);
settype($box->text, "int");
var_dump($box->text);
set_text($box->missing);
var_dump($box->missing);
"#,
    );
    assert_eq!(out, "string(2) \"42\"\nint(42)\nstring(2) \"42\"\n");
}

/// An untyped property's array element can also be passed by reference: the property is
/// widened and promoted so the element cell is published back into the property array.
#[test]
fn test_by_reference_untyped_property_array_element_write_back() {
    let out = compile_and_run(
        r#"<?php
class UntypedArrayReference { public $items = [1, 2]; public $missing; }
function bump_element(mixed &$element): void { $element = 99; }
$box = new UntypedArrayReference();
bump_element($box->items[0]);
var_dump($box->items);
$box->missing = [7];
bump_element($box->missing[0]);
var_dump($box->missing);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "array(2) {\n  [0]=>\n  int(99)\n  [1]=>\n  int(2)\n}\n",
            "array(1) {\n  [0]=>\n  int(99)\n}\n",
        )
    );
}

/// A property passed to an untyped by-reference parameter shares its live cell during the call,
/// so another view of the same object observes the callee's write immediately.
#[test]
fn test_property_reference_argument_is_live_during_the_call() {
    let out = compile_and_run_capture(
        r#"<?php
class RefLiveOwner { public $value = 1; }
function ref_live_bump(&$slot, RefLiveOwner $same): void {
    $slot = 3;
    echo "inside=", $same->value, "\n";
}
$owner = new RefLiveOwner();
ref_live_bump($owner->value, $owner);
echo "after=", $owner->value, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "inside=3\nafter=3\n", "{}", out.stderr);
    assert!(out.stderr.is_empty(), "{}", out.stderr);
}

/// A typed property whose storage cannot satisfy a declared by-reference parameter raises PHP's
/// call-site `TypeError` at runtime; the property keeps its previous value and no compile error
/// is reported for the call.
#[test]
fn test_property_reference_argument_type_error_is_raised_at_call_entry() {
    let out = compile_and_run_capture(
        r#"<?php
class RefTypedMismatch { public string $text = "x"; }
function ref_typed_int(int &$slot): void { $slot = 1; echo "not reached\n"; }
$owner = new RefTypedMismatch();
try {
    ref_typed_int($owner->text);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
var_dump($owner->text);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "ref_typed_int(): Argument #1 ($slot) must be of type int, string given\nstring(1) \"x\"\n",
        "{}",
        out.stderr
    );
}

/// A callee that writes through an untyped property reference and then throws publishes the
/// write. Typed slots instead use the typed-reference cell path, whose guarded write-back runs
/// on normal return.
#[test]
fn test_property_reference_argument_write_survives_a_throw() {
    let out = compile_and_run_capture(
        r#"<?php
class RefThrowUntyped { public $value = 1; }
function ref_throw_untyped(&$slot): void {
    $slot = 5;
    throw new Exception("untyped");
}
$untyped = new RefThrowUntyped();
try { ref_throw_untyped($untyped->value); } catch (Exception $error) { echo $error->getMessage(), "\n"; }
echo "untyped=", $untyped->value, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "untyped\nuntyped=5\n", "{}", out.stderr);
}

/// Method receivers and by-reference variadics share the same live property cell as direct
/// function calls.
#[test]
fn test_property_reference_arguments_stay_live_through_methods_and_variadics() {
    let out = compile_and_run_capture(
        r#"<?php
class RefLiveTarget { public $value = 1; }
class RefLiveMethods {
    public function bump(&$slot): void { $slot = 11; }
    public function bumpAll(&...$slots): void { $slots[0] = 13; }
}
$owner = new RefLiveTarget();
$methods = new RefLiveMethods();
$methods->bump($owner->value);
echo "method=", $owner->value, "\n";
$methods->bumpAll($owner->value);
echo "variadic=", $owner->value, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "method=11\nvariadic=13\n",
        "{}",
        out.stderr
    );
}

/// A union-typed property is checked by its CURRENT value at the by-reference call boundary:
/// a compatible member reaches the callee, while an incompatible member raises PHP's argument
/// `TypeError` with the runtime type and leaves the property unchanged.
#[test]
fn test_union_property_reference_argument_checks_the_current_value() {
    let out = compile_and_run_capture(
        r#"<?php
class RefUnionIntString { public int|string $value = 1; }
class RefUnionIntFloat { public int|float $value = 1; }
class RefStaticMismatch {
    public array $items = [];
    public static function set(int &$slot): void {}
}
function ref_union_inc(int &$slot): void { $slot++; }
$ints = new RefUnionIntString();
ref_union_inc($ints->value);
echo "int-string=", $ints->value, "\n";
$ints->value = "x";
try { ref_union_inc($ints->value); } catch (TypeError $error) { echo $error->getMessage(), "\n"; }
echo "int-string-after=", $ints->value, "\n";
$floats = new RefUnionIntFloat();
ref_union_inc($floats->value);
echo "int-float=", $floats->value, "\n";
$floats->value = 1.5;
try { ref_union_inc($floats->value); } catch (TypeError $error) { echo $error->getMessage(), "\n"; }
echo "int-float-after=", $floats->value, "\n";
$static = new RefStaticMismatch();
try { RefStaticMismatch::set($static->items); } catch (TypeError $error) { echo $error->getMessage(), "\n"; }
echo "static-after=", count($static->items), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "int-string=2\nref_union_inc(): Argument #1 ($slot) must be of type int, string given\nint-string-after=x\nint-float=2\nref_union_inc(): Argument #1 ($slot) must be of type int, float given\nint-float-after=1.5\n\
RefStaticMismatch::set(): Argument #1 ($slot) must be of type int, array given\n\
static-after=0\n",
        "{}",
        out.stderr
    );
}

/// An UNTYPED property is PHP's ordinary writable zval: a weak call coerces its current value
/// to the declared by-reference parameter and the callee's result is written back. A value the
/// weak predicate refuses raises the call-site `TypeError` without changing the property.
/// A declared `mixed` property is different and keeps its strict current-value check.
#[test]
fn test_untyped_property_reference_argument_weakly_coerces_the_current_value() {
    let out = compile_and_run_capture(
        r#"<?php
class RefUntypedScalar { public $value; }
class RefUntypedInitialized { public $value = "7"; }
function ref_untyped_inc(int &$slot): void { $slot++; }
function ref_untyped_append(string &$slot): void { $slot .= "x"; }
$item = new RefUntypedScalar();
$item->value = "42";
ref_untyped_inc($item->value);
echo "int=", $item->value, "\n";
$item->value = "abc";
try { ref_untyped_inc($item->value); } catch (TypeError $error) { echo $error->getMessage(), "\n"; }
echo "after=", $item->value, "\n";
$item->value = 42;
ref_untyped_append($item->value);
echo "string=", $item->value, "\n";
$initialized = new RefUntypedInitialized();
ref_untyped_inc($initialized->value);
echo "initialized=", $initialized->value, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "int=43\nref_untyped_inc(): Argument #1 ($slot) must be of type int, string given\nafter=abc\nstring=42x\ninitialized=8\n",
        "{}",
        out.stderr
    );
}

/// Verifies a property by-reference `TypeError` is raised at the call boundary: every later
/// argument still runs (and its output is visible) before the callee entry check fires.
/// The property keeps its previous value in both the concrete-disjoint and untyped cases.
#[test]
fn test_property_reference_type_error_waits_for_later_arguments() {
    let out = compile_and_run_capture(
        r#"<?php
class RefDeferredBox { public string $text = "old"; }
class RefDeferredUntyped { public $value; }
function ref_deferred_take(int &$slot, int $other): void { echo "body|"; }
function ref_deferred_later(): int { echo "later|"; return 2; }
$box = new RefDeferredBox();
try { ref_deferred_take($box->text, ref_deferred_later()); } catch (TypeError $error) { echo $error->getMessage(), "|"; }
echo $box->text, "\n";
$untyped = new RefDeferredUntyped();
$untyped->value = "abc";
try { ref_deferred_take($untyped->value, ref_deferred_later()); } catch (TypeError $error) { echo $error->getMessage(), "|"; }
echo $untyped->value, "\n";
$untyped->value = "42";
ref_deferred_take($untyped->value, ref_deferred_later());
echo $untyped->value, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "later|ref_deferred_take(): Argument #1 ($slot) must be of type int, string given|old\nlater|ref_deferred_take(): Argument #1 ($slot) must be of type int, string given|abc\nlater|body|42\n",
        "{}",
        out.stderr
    );
}

/// Verifies a typed by-reference property argument accepts the current value when the
/// parameter is a union that contains it, and when a related class is involved in either
/// direction. PHP checks the live value at the call boundary; a representation difference
/// alone must not refuse the call.
#[test]
fn test_reference_property_related_and_union_parameters_use_the_current_value() {
    let out = compile_and_run(
        r#"<?php
class RefRelatedBase { }
class RefRelatedChild extends RefRelatedBase { }
class RefRelatedHolder {
    public int|string $union = 3;
    public RefRelatedChild $child;
    public RefRelatedBase $base;
    function __construct() { $this->child = new RefRelatedChild; $this->base = new RefRelatedChild; }
}
function ref_related_union(int|string &$slot) { $slot = 9; }
function ref_related_base(RefRelatedBase &$slot) { echo "base|"; }
function ref_related_child(RefRelatedChild &$slot) { echo "child|"; }
$holder = new RefRelatedHolder;
ref_related_union($holder->union);
echo $holder->union, "\n";
ref_related_base($holder->child);
ref_related_child($holder->base);
echo "\n";
"#,
    );
    assert_eq!(out, "9\nbase|child|\n");
}

/// Verifies a declared `mixed` or union property holding an int does not bind to `float &`:
/// PHP disables the int-to-float widening for typed references, while an untyped slot still
/// weakly coerces its current value.
#[test]
fn test_reference_float_parameter_rejects_int_in_typed_slots() {
    let out = compile_and_run(
        r#"<?php
class RefFloatMixed { public mixed $value = 3; }
class RefFloatUnion { public int|float $value = 3; }
class RefFloatUntyped { public $value = 3; }
function ref_float_take(float &$slot) { $slot = 3.5; }
$mixed = new RefFloatMixed;
try { ref_float_take($mixed->value); echo "ran|"; } catch (TypeError $error) { echo "typed|"; }
var_dump($mixed->value);
$union = new RefFloatUnion;
try { ref_float_take($union->value); echo "ran|"; } catch (TypeError $error) { echo "typed|"; }
var_dump($union->value);
$untyped = new RefFloatUntyped;
ref_float_take($untyped->value);
var_dump($untyped->value);
"#,
    );
    assert_eq!(
        out,
        "typed|int(3)\ntyped|int(3)\nfloat(3.5)\n"
    );
}

/// Verifies weak coercion of an untyped property into a `bool &` parameter uses PHP truthiness
/// rather than the merge-temp integer cast: `"x"` is true and `"0.0"` is false.
#[test]
fn test_reference_bool_parameter_coerces_untyped_property_truthiness() {
    let out = compile_and_run(
        r#"<?php
class RefBoolBox { public $value; }
function ref_bool_take(bool &$slot) { var_dump($slot); }
foreach (["x", "0.0", "a", " ", "", "0"] as $value) {
    $box = new RefBoolBox;
    $box->value = $value;
    ref_bool_take($box->value);
}
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\nbool(false)\n");
}

/// Verifies the deferred check re-reads the property at the call boundary, so a later
/// argument that rewrites the same property decides both the TypeError and the callee value.
#[test]
fn test_reference_property_guard_observes_later_argument_writes() {
    let out = compile_and_run(
        r#"<?php
class RefGuardBox { public $value; }
function ref_guard_one(int &$slot, int $other) { echo $slot, ":", $other, "\n"; }
function ref_guard_two(int &$slot, $other) { echo gettype($slot), ":"; var_dump($slot); }
$first = new RefGuardBox;
$first->value = "bad";
try { ref_guard_one($first->value, $first->value = 5); } catch (TypeError $error) { echo "bad|"; }
var_dump($first->value);
$second = new RefGuardBox;
$second->value = 5;
try { ref_guard_two($second->value, $second->value = "bad"); } catch (TypeError $error) { echo "bad|"; }
var_dump($second->value);
"#,
    );
    assert_eq!(out, "5:5\nint(5)\nbad|string(3) \"bad\"\n");
}

/// Verifies a trait body's by-reference argument guard is resolved for each using class,
/// even though the body's source spans are shared by every class that uses the trait.
#[test]
fn test_reference_trait_body_uses_each_using_class_property() {
    let out = compile_and_run(
        r#"<?php
function ref_trait_take(int &$slot) { $slot++; }
trait RefTraitBody { function run() { ref_trait_take($this->value); var_dump($this->value); } }
class RefTraitInt { use RefTraitBody; public int $value = 1; }
class RefTraitString { use RefTraitBody; public string $value = "s"; }
class RefTraitMixed { use RefTraitBody; public mixed $value = 5; }
(new RefTraitInt)->run();
try { (new RefTraitString)->run(); } catch (TypeError $error) { echo "typed|"; }
(new RefTraitMixed)->run();
"#,
    );
    assert_eq!(out, "int(2)\ntyped|int(6)\n");
}

/// Verifies widening an untyped property for a by-reference argument covers subclasses that
/// redeclare it, so inherited methods and later accesses see one consistent slot.
#[test]
fn test_reference_untyped_property_widening_covers_redeclaring_subclass() {
    let out = compile_and_run(
        r#"<?php
function ref_widen_take(int &$slot) { $slot++; }
function ref_widen_mixed(mixed &$slot) { $slot .= "!"; }
class RefWidenBase { public $value = "5"; function show() { var_dump($this->value); } function append() { $this->value .= "z"; } }
class RefWidenChild extends RefWidenBase { public $value = "abcdefgh"; }
$child = new RefWidenChild;
$child->show();
$child->append();
var_dump($child->value);
$base = new RefWidenBase;
ref_widen_take($base->value);
var_dump($base->value);
ref_widen_mixed($base->value);
var_dump($base->value);
$child = new RefWidenChild;
$child->value = "7";
ref_widen_take($child->value);
var_dump($child->value);
"#,
    );
    assert_eq!(
        out,
        "string(8) \"abcdefgh\"\nstring(9) \"abcdefghz\"\nint(6)\nstring(2) \"6!\"\nint(8)\n"
    );
}

/// Verifies taking a nested property by reference when an intermediate hop is null raises
/// PHP's modification Error before the callee, instead of warning and running the callee.
#[test]
fn test_reference_nested_null_receiver_raises_modify_error() {
    let out = compile_and_run(
        r#"<?php
class RefNullNode { public ?RefNullNode $next = null; public int $value = 0; }
function ref_null_take(&$slot) { echo "callee|"; }
$node = new RefNullNode;
try { ref_null_take($node->next->value); } catch (Error $error) { echo $error->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "Attempt to modify property \"value\" on null\n");
}

/// Verifies a rejected by-reference property argument raises the argument TypeError without
/// converting the refreshed value first, so an array/object never emits a conversion warning
/// or runs `__toString()` before the throw.
#[test]
fn test_reference_rejected_refreshed_value_is_not_converted() {
    let out = compile_and_run(
        r#"<?php
class RefConvertBox { public mixed $value = "start"; }
class RefConvertStringable { public function __toString(): string { echo "tostring|"; return "x"; } }
function ref_convert_later(RefConvertBox $box): int { $box->value = new RefConvertStringable; return 1; }
function ref_convert_take(string &$slot, int $ignored): void { echo "body|"; }
$box = new RefConvertBox;
try { ref_convert_take($box->value, ref_convert_later($box)); }
catch (TypeError $error) { echo $error->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "ref_convert_take(): Argument #1 ($slot) must be of type string, RefConvertStringable given\n"
    );
}

/// Verifies a later argument that reassigns the receiver variable does not retarget the
/// by-reference binding, the call-boundary guard, or the write-back: PHP keeps the original
/// object, even when the replacement holds a different current type.
#[test]
fn test_reference_property_binding_keeps_the_original_receiver() {
    let out = compile_and_run(
        r#"<?php
class RefReceiverBox { public mixed $value; function __construct($value) { $this->value = $value; } }
function ref_receiver_take(int &$slot, $other) { $slot = 7; }
$box = new RefReceiverBox(1);
$original = $box;
$replacement = new RefReceiverBox("bad");
ref_receiver_take($box->value, $box = $replacement);
var_dump($original->value, $box->value);
"#,
    );
    assert_eq!(out, "int(7)\nstring(3) \"bad\"\n");
}

/// Verifies a by-reference property argument that needs a runtime guard evaluates its
/// receiver expression once, and uses that same object for both the guard and write-back.
#[test]
fn test_reference_property_guard_evaluates_the_receiver_once() {
    let out = compile_and_run(
        r#"<?php
class RefOnceBox {
    public static array $created = [];
    public mixed $value;
    public function __construct($value) { $this->value = $value; self::$created[] = $this; }
}
function ref_once_make(): RefOnceBox { echo "make|"; return new RefOnceBox(count(RefOnceBox::$created) + 1); }
function ref_once_take(int &$slot, $other) { $slot = 7; }
ref_once_take(ref_once_make()->value, ref_once_make());
echo RefOnceBox::$created[0]->value, "|", RefOnceBox::$created[1]->value, "\n";
"#,
    );
    assert_eq!(out, "make|make|7|2\n");
}

/// Verifies a named argument still receives the object-union runtime guard and unbox.
#[test]
fn test_named_object_union_argument_throws_and_unboxes() {
    let out = compile_and_run(
        r#"<?php
class Marker {}
function take(Marker $m): string { return get_class($m); }
function id(Marker|false $v): Marker|false { return $v; }
$v = id(false);
try { take(m: $v); } catch (TypeError $e) {
    $message = $e->getMessage();
    echo str_starts_with($message, 'take(): Argument #1 ($m) must be of type Marker, false given, called in ') ? "prefix-ok" : $message;
    echo str_contains($message, " on line ") ? ":line-ok\n" : ":no-line\n";
}
$ok = id(new Marker());
echo take(m: $ok), "\n";
"#,
    );
    assert_eq!(out, "prefix-ok:line-ok\nMarker\n");
}

/// Verifies a by-reference variadic binds and mutates an array property.
#[test]
fn test_variadic_by_ref_array_property_binds_by_reference() {
    let out = compile_and_run(
        r#"<?php
class Box { public array $items = [1]; }
function f(&...$refs): void { $refs[0][0] = 9; }
$box = new Box();
f($box->items);
var_export($box->items);
"#,
    );
    assert_eq!(out, "array (\n  0 => 9,\n)");
}

/// Verifies the plain typed-property reference path rejects a mismatched callee write.
#[test]
fn test_by_reference_typed_property_writeback_rejects_a_mismatched_callee_write() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; }
function w(int &$x, mixed $v): void { $x = $v; }
$c = new C();
try { w($c->n, "abc"); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump($c->n);
$d = new C();
w($d->n, "42");
var_dump($d->n);
"#,
    );
    assert_eq!(
        out,
        "TypeError: Cannot assign string to reference held by property C::$n of type int\nint(0)\nint(42)\n"
    );
}

/// Verifies the typed-property reference guard classifies numeric strings by value: PHP's six
/// leading-whitespace bytes, float forms, and the asymmetric `i64` overflow boundary where
/// `-9223372036854775809` rounds to `-2^63` but positive `2^63` is rejected.
#[test]
fn test_by_reference_typed_property_numeric_string_range_and_whitespace() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; }
class F { public float $f = 0.0; }
function w(int &$x, mixed $v): void { $x = $v; }
function wf(float &$x, mixed $v): void { $x = $v; }
$cases = [
    "999999999999999999999999",
    "9223372036854775808",
    "9223372036854775807",
    "-9223372036854775808",
    "-9223372036854775809",
    "1e2",
    "1e18",
    "1e19",
    "\t42",
    "\n42\t",
];
foreach ($cases as $i => $text) {
    $c = new C();
    try {
        w($c->n, $text);
        echo $i, "=", $c->n, "\n";
    } catch (TypeError $e) {
        echo $i, "=TypeError\n";
    }
}
$f = new F();
wf($f->f, "1e30");
echo $f->f > 1e29 ? "float-big\n" : "float-small\n";
"#,
    );
    assert_eq!(
        out,
        "0=TypeError\n1=TypeError\n2=9223372036854775807\n3=-9223372036854775808\n\
         4=-9223372036854775808\n5=100\n6=1000000000000000000\n7=TypeError\n\
         8=42\n9=42\nfloat-big\n"
    );
}

/// Verifies a raw scalar reference cell converts between PHP's int and float representations
/// instead of publishing the source register that belongs to the other type.
#[test]
fn test_typed_reference_numeric_representation_conversion() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; public float $f = 0.0; }
function w(int &$x, float &$y): void { $x = 2.5; $y = 3; }
$c = new C();
w($c->n, $c->f);
var_dump($c->n, $c->f);
$n = 0;
$f = 0.0;
w($n, $f);
var_dump($n, $f);
"#,
    );
    assert_eq!(out, "int(2)\nfloat(3)\nint(2)\nfloat(3)\n");
}

/// Verifies the string, bool, false, and float typed-property reference guards accept PHP's
/// weak scalar conversions and reject container/null sources with the reference-form message.
#[test]
fn test_typed_property_reference_scalar_guard_matrix() {
    let out = compile_and_run(
        r#"<?php
class S { public string $s = "x"; }
class B { public bool $b = false; }
class Fal { public false $flag = false; }
class F { public float $f = 0.0; }
class Str { public function __toString(): string { return "ok"; } }
function ws(string &$x, mixed $v): void { $x = $v; }
function wb(bool &$x, mixed $v): void { $x = $v; }
function wf(false &$x, mixed $v): void { $x = $v; }
function wl(float &$x, mixed $v): void { $x = $v; }
$s = new S();
ws($s->s, 42); echo $s->s, ":";
ws($s->s, true); echo $s->s, ":";
ws($s->s, new Str()); echo $s->s, ":";
try { ws($s->s, []); } catch (TypeError $e) { echo $e->getMessage(), ":"; }
try { ws($s->s, null); } catch (TypeError $e) { echo $e->getMessage(), ":"; }
$b = new B();
wb($b->b, 2); var_dump($b->b);
wb($b->b, ""); var_dump($b->b);
try { wb($b->b, []); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$fal = new Fal();
wf($fal->flag, false); var_dump($fal->flag);
try { wf($fal->flag, true); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$f = new F();
wl($f->f, 3); var_dump($f->f);
wl($f->f, "2.5"); var_dump($f->f);
try { wl($f->f, "abc"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "42:1:ok:\
Cannot assign array to reference held by property S::$s of type string:\
Cannot assign null to reference held by property S::$s of type string:\
bool(true)\n\
bool(false)\n\
Cannot assign array to reference held by property B::$b of type bool\n\
bool(false)\n\
Cannot assign true to reference held by property Fal::$flag of type false\n\
float(3)\n\
float(2.5)\n\
Cannot assign string to reference held by property F::$f of type float\n"
    );
}

/// Verifies `settype()` on a typed by-reference parameter with the matching native payload is
/// accepted: the cell already has the requested representation, so the write goes through it
/// instead of failing as an unsupported retype.
#[test]
fn test_settype_matching_typed_reference_payload_writes_through() {
    let out = compile_and_run(
        r#"<?php
function keep_int(int &$x): void { var_dump(settype($x, 'int')); var_dump($x); }
function keep_float(float &$f): void { settype($f, 'float'); var_dump($f); }
function keep_string(string &$s): void { settype($s, 'string'); var_dump($s); }
function keep_bool(bool &$b): void { settype($b, 'bool'); var_dump($b); }
$n = 7; keep_int($n); var_dump($n);
$f = 1.5; keep_float($f); var_dump($f);
$s = 'x'; keep_string($s); var_dump($s);
$b = true; keep_bool($b); var_dump($b);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nint(7)\nint(7)\nfloat(1.5)\nfloat(1.5)\nstring(1) \"x\"\nstring(1) \"x\"\nbool(true)\nbool(true)\n"
    );
}

/// Verifies `settype(..., "string")` through a `mixed` reference publishes persisted storage:
/// scalar-to-string conversions may start in `_concat_buf`, which later string work reuses.
#[test]
fn test_settype_string_reference_persists_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
function ref_string(mixed &$slot): void { var_dump(settype($slot, 'string')); }
$int = 42;
ref_string($int);
for ($i = 0; $i < 4000; $i++) { $scratch = (string) $i; }
var_dump($int);
$float = 1.5;
ref_string($float);
$scratch = str_repeat("z", 100) . "tail";
var_dump($float);
$bool = true;
ref_string($bool);
$scratch = "a" . "b" . "c";
var_dump($bool);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nstring(2) \"42\"\nbool(true)\nstring(3) \"1.5\"\nbool(true)\nstring(1) \"1\"\n"
    );
}

/// Verifies a declared `mixed` property passed to a scalar union by reference keeps the
/// call-boundary check: both sides use Mixed storage, but the union admits fewer values than
/// the property. The array must raise before the callee runs and leave the property unchanged.
#[test]
fn test_mixed_property_to_scalar_union_reference_checks_before_the_call() {
    let out = compile_and_run(
        r#"<?php
class RefUnionLiveBox { public mixed $value = []; }
function ref_union_live(int|string &$slot): void { echo "entered|"; }
$box = new RefUnionLiveBox();
try { ref_union_live($box->value); } catch (TypeError $error) { echo "TypeError|"; }
var_dump($box->value);
$box->value = "ok";
ref_union_live($box->value);
var_dump($box->value);
"#,
    );
    assert_eq!(
        out,
        "TypeError|array(0) {\n}\nentered|string(2) \"ok\"\n"
    );
}

/// Verifies reference-property widening walks through a parent that only inherits the slot:
/// `A` declares it, `B` inherits it, `C` redeclares it, and inherited methods in both `A` and
/// `B` must read the widened `C` slot instead of a stale narrow representation.
#[test]
fn test_reference_property_widening_passes_through_inheriting_parent() {
    let out = compile_and_run(
        r#"<?php
class WidenChainA {
    public $value = "a";
    public function showA(): void { var_dump($this->value); }
}
class WidenChainB extends WidenChainA {
    public function showB(): void { var_dump($this->value); }
}
class WidenChainC extends WidenChainB { public $value = "c"; }
function widen_chain_bump(int &$slot): void { $slot++; }
$c = new WidenChainC();
$c->value = "7";
widen_chain_bump($c->value);
$c->showA();
$c->showB();
$b = new WidenChainB();
$b->value = "9";
widen_chain_bump($b->value);
$b->showA();
$b->showB();
"#,
    );
    assert_eq!(out, "int(8)\nint(8)\nint(10)\nint(10)\n");
}

/// Verifies reference-property widening does not cross a private declaration: `A`'s private
/// `$p` and `B`'s public `$p` are separate slots, so widening `B`'s slot leaves `A::show()`
/// reading its own private string.
#[test]
fn test_reference_property_widening_stops_at_private_declarations() {
    let out = compile_and_run(
        r#"<?php
class WidenPrivateA { private $p = "old"; public function show(): void { var_dump($this->p); } }
class WidenPrivateB extends WidenPrivateA { public $p = 1; }
function widen_private_bump(int &$slot): void { $slot++; }
$b = new WidenPrivateB();
$b->p = "7";
widen_private_bump($b->p);
var_dump($b->p);
$b->show();
"#,
    );
    assert_eq!(out, "int(8)\nstring(3) \"old\"\n");
}

/// Verifies `Class::$property =& $local` shares one reference cell in both directions.
#[test]
fn static_property_reference_assignment_shares_the_local_cell() {
    let out = compile_and_run(
        r#"<?php
class Box { public static array $value; }
$array = ["a", "b"];
Box::$value = &$array;
$array[] = "c";
echo count(Box::$value), ":", Box::$value[2], "\n";
Box::$value[] = "d";
echo count($array), ":", $array[3], "\n";
"#,
    );
    assert_eq!(out, "3:c\n4:d\n");
}

/// Verifies an object with a reference property marks the property value, not the object.
#[test]
fn object_reference_property_var_dump_marks_the_property() {
    let out = compile_and_run(
        r#"<?php
class RefDumpBox { public string $value = "a"; }
$box = new RefDumpBox;
$alias =& $box->value;
$alias = "4";
var_dump($box);
"#,
    );
    assert_eq!(
        out,
        "object(RefDumpBox)#1 (1) {\n  [\"value\"]=>\n  &string(1) \"4\"\n}\n"
    );
}

/// Verifies `$object->property =& $local` shares one reference cell in both directions.
#[test]
fn instance_property_reference_assignment_shares_the_local_cell() {
    let out = compile_and_run(
        r#"<?php
class PropRefBox { public mixed $value; }
$value = [1, 2];
$box = new PropRefBox;
$box->value =& $value;
$value[] = 3;
var_dump($box->value);
$box->value[] = 4;
var_dump($value);
"#,
    );
    assert_eq!(
        out,
        "array(3) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n  [2]=>\n  int(3)\n}\n\
array(4) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n  [2]=>\n  int(3)\n  [3]=>\n  int(4)\n}\n"
    );
}

/// Verifies `$object->property =& $local` replaces the property's existing cell instead of
/// writing through it, and reuses a source local that is already a reference.
#[test]
fn instance_property_reference_assignment_detaches_existing_alias() {
    let out = compile_and_run(
        r#"<?php
class PropRefDetach { public mixed $value = 1; }
$box = new PropRefDetach;
$alias =& $box->value;
$local = 5;
$box->value =& $local;
$alias = 9;
var_dump($box->value, $local, $alias);
"#,
    );
    assert_eq!(out, "int(5)\nint(5)\nint(9)\n");
}

/// Verifies a property reference keeps the object that owned the slot when the receiver
/// variable is reassigned before a by-reference write-back.
#[test]
fn property_reference_alias_keeps_original_receiver() {
    let out = compile_and_run(
        r#"<?php
class AliasCell { public mixed $p = 1; }
function bump_alias(&$x) { $x = 9; }
$first = new AliasCell();
$second = new AliasCell();
$second->p = 2;
$alias =& $first->p;
$first = $second;
bump_alias($alias);
var_dump($second->p, $alias);
"#,
    );
    assert_eq!(out, "int(2)\nint(9)\n");
}

/// Two string writebacks in one call must emit distinct persistence labels.
#[test]
fn two_string_reference_writebacks_use_distinct_labels() {
    let out = compile_and_run(
        r#"<?php
class StringWritebackTarget {
    public string $first = "a";
    public string $second = "b";
}
function fill_two(mixed &$first, mixed &$second): void {
    $first = 1;
    $second = 2;
}
$target = new StringWritebackTarget();
$first =& $target->first;
$second =& $target->second;
fill_two($first, $second);
var_dump($target);
"#,
    );
    assert_eq!(
        out,
        "object(StringWritebackTarget)#1 (2) {\n  [\"first\"]=>\n  &string(1) \"1\"\n  [\"second\"]=>\n  &string(1) \"2\"\n}\n"
    );
}

/// A readonly property reference bind must throw without clearing the old value.
#[test]
fn readonly_property_reference_bind_keeps_the_old_value() {
    let out = compile_and_run(
        r#"<?php
class R { public readonly int $p; function __construct(){ $this->p = 1; } }
$r = new R;
$y = 9;
try { $r->p =& $y; } catch (Error $e) { echo $e->getMessage(), "\n"; }
var_dump($r->p);
"#,
    );
    assert_eq!(out, "Cannot indirectly modify readonly property R::$p\nint(1)\n");
}

/// A `mixed &$x` parameter binds an ordinary concrete local: PHP checks the parameter's
/// declared type at the call boundary and shares the variable's storage from then on, so the
/// callee reads the caller's value and its write is visible through the caller's name.
#[test]
fn test_concrete_local_binds_mixed_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
function bump_mixed(mixed &$x): void {
    var_dump($x);
    $x = $x + 1;
    var_dump($x);
}
$n = 10;
bump_mixed($n);
var_dump($n);
"#,
    );
    assert_eq!(out, "int(10)\nint(11)\nint(11)\n");
}

/// A `?int &$v` parameter binds a concrete int local by widening the caller's slot to the
/// parameter's inline tagged cell. The callee reads the incoming value, may write either
/// admitted member back (an int or null), and every later caller read sees the write.
#[test]
fn test_concrete_int_local_binds_nullable_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
function set_nullable(?int &$v): void {
    var_dump($v);
    $v = 2;
    var_dump($v);
}
function clear_nullable(?int &$v): void { $v = null; }
$a = 5;
set_nullable($a);
var_dump($a);
$a = 9;
set_nullable($a);
var_dump($a + 1);
clear_nullable($a);
var_dump($a);
$a ??= 4;
var_dump($a);
set_nullable($a);
var_dump($a);
$a += 1;
var_dump($a);
$a = "text";
var_dump($a);
"#,
    );
    assert_eq!(
        out,
        "int(5)\nint(2)\nint(2)\nint(9)\nint(2)\nint(3)\nNULL\nint(4)\nint(4)\nint(2)\nint(2)\nint(3)\nstring(4) \"text\"\n"
    );
}

/// The promoted tagged cell stays live while the callee runs: a write followed by a throw is
/// visible to the caller (PHP binds the reference before the body runs).
#[test]
fn test_nullable_int_reference_binding_stays_live_through_a_throw() {
    let out = compile_and_run(
        r#"<?php
function write_then_throw(?int &$v): void { $v = 7; throw new RuntimeException("stop"); }
$a = 1;
try { write_then_throw($a); } catch (RuntimeException $error) { echo $error->getMessage(), "\n"; }
var_dump($a);
"#,
    );
    assert_eq!(out, "stop\nint(7)\n");
}

/// A loop may still bind the concrete local when the variable is only read AFTER the call in
/// each iteration: those reads are lowered with the post-call `?int` type and observe the callee's
/// write-back (null included) correctly.
#[test]
fn test_nullable_int_reference_in_loop_read_after_call_only() {
    let out = compile_and_run(
        r#"<?php
function clear_nullable(?int &$v): void { $v = null; }
function set_nullable(?int &$v): void { $v = 2; }
$x = 1;
for ($i = 0; $i < 2; $i++) {
    set_nullable($x);
    var_dump($x);
    clear_nullable($x);
    var_dump($x);
}
"#,
    );
    assert_eq!(out, "int(2)\nNULL\nint(2)\nNULL\n");
}

/// A write through a plain local reference alias reaches the source name at runtime and in its
/// static type: `$r = &$c; $r = 1;` must make `var_dump($c)` print int(1), and an object store
/// through the alias must let the source read the object (#2700).
#[test]
fn test_local_reference_alias_write_updates_source_value_and_type() {
    let out = compile_and_run(
        r#"<?php
class AliasObject { public int $n = 1; }

$c = null;
$r = &$c;
$r = 1;
var_dump($c);

$o = null;
$p = &$o;
$p = new AliasObject();
var_dump($o instanceof AliasObject, $o->n);

$a = 1;
$b = &$a;
$transitive = &$a;
$transitive = 2;
echo $a, $b, $transitive, "\n";
"#,
    );
    assert_eq!(out, "int(1)\nbool(true)\nint(1)\n222\n");
}

/// A fresh `$target =& $source` rebinds only the target: the target's previous cell and the
/// names still bound to it keep their value (#2700 review).
#[test]
fn test_reference_alias_rebinding_leaves_previous_cell_untouched() {
    let out = compile_and_run(
        r#"<?php
$a = null;
$b = null;
$r = &$a;
$r = &$b;
$r = 1;
var_dump($a, $b);

$left = "left";
$right = "right";
$alias = &$left;
$alias = &$right;
$alias = "changed";
var_dump($left, $right);
"#,
    );
    assert_eq!(
        out,
        "NULL\nint(1)\nstring(4) \"left\"\nstring(7) \"changed\"\n"
    );
}

/// `unset($alias)` detaches that name only; the remaining name keeps the shared cell (#2700
/// review).
#[test]
fn test_reference_alias_unset_detaches_only_the_unset_name() {
    let out = compile_and_run(
        r#"<?php
$c = null;
$r = &$c;
unset($r);
$r = 1;
var_dump($c, $r);
"#,
    );
    assert_eq!(out, "NULL\nint(1)\n");
}

/// An alias store inside a branch or loop is visible through the other name after the merge, and
/// a store on a path that does not run is not (#2700 review).
#[test]
fn test_reference_alias_store_inside_control_flow_is_visible_after_merge() {
    let out = compile_and_run(
        r#"<?php
$c = null;
$r = &$c;
if ($argc > 0) {
    $r = 1;
}
var_dump($c);

$d = null;
$s = &$d;
if ($argc > 100) {
    $s = "unreachable";
}
var_dump($d);

$e = null;
$t = &$e;
for ($i = 0; $i < $argc; $i++) {
    $t = 3;
}
var_dump($e);

$f = null;
$u = &$f;
if ($argc > 0) {
    $u = "ran";
}
var_dump($f);
"#,
    );
    assert_eq!(out, "int(1)\nNULL\nint(3)\nstring(3) \"ran\"\n");
}

/// A null source retyped to a string through the alias stores and reads a real string payload;
/// the old typed-cell path copied uninitialized registers and crashed (#2700 review).
#[test]
fn test_reference_alias_null_source_accepts_string_payload() {
    let out = compile_and_run(
        r#"<?php
$d = null;
$s = &$d;
$s = "x";
var_dump($d, $s);
"#,
    );
    assert_eq!(out, "string(1) \"x\"\nstring(1) \"x\"\n");
}

/// `$b = &$b` is a no-op on an existing alias; the group must survive and keep publishing to
/// the other name (#2700 review).
#[test]
fn test_reference_alias_self_binding_keeps_the_group() {
    let out = compile_and_run(
        r#"<?php
$a = null;
$b = &$a;
$b = &$b;
$b = 1;
var_dump($a);
"#,
    );
    assert_eq!(out, "int(1)\n");
}

/// Conditional writes through an unconditionally formed alias keep one physical layout on every
/// path. Conditional alias formation itself stays on the legacy path (#2953); `branchInside`
/// guards that path's existing behavior. The expected values are PHP 8.5 outputs; the local return
/// also proves that an accepted `Mixed` return keeps PHP's runtime `TypeError` instead of
/// converting null to an empty string (#2700 review).
#[test]
fn test_reference_alias_conditional_layout_and_return_guard_match_php() {
    let out = compile_and_run(
        r#"<?php
function branchInside(bool $take): void {
    $c = "s";
    $r = 1.5;
    if ($take) { $r =& $c; } else { $c = "t"; }
    var_dump($r, $c);
}
function branchBefore(bool $take): void {
    $c = "s";
    $r =& $c;
    if ($take) { $r = 1.5; } else { $c = "t"; }
    var_dump($r, $c);
}
function localReturn(bool $flag): string {
    $x = "ok";
    $alias =& $x;
    if ($flag) { $alias = null; }
    return $x;
}
branchInside(false);
branchInside(true);
branchBefore(false);
branchBefore(true);
var_dump(localReturn(false));
try { localReturn(true); } catch (TypeError $error) { echo "return rejected\n"; }
"#,
    );
    assert_eq!(
        out,
        "float(1.5)\nstring(1) \"t\"\nstring(1) \"s\"\nstring(1) \"s\"\nstring(1) \"t\"\nstring(1) \"t\"\nfloat(1.5)\nfloat(1.5)\nstring(2) \"ok\"\nreturn rejected\n",
    );
}

/// A straight-line by-ref call keeps the publication behavior already present in this PR: the
/// source reads the value written through the alias. Static object publication after such a call
/// remains a separate pre-existing limitation tracked in #2954 rather than in this fixture.
#[test]
fn test_reference_alias_by_ref_call_publishes_scalar_to_source() {
    let out = compile_and_run(
        r#"<?php
function clobberAlias(mixed &$value): void { $value = 42; }
$c = null;
$r =& $c;
clobberAlias($r);
var_dump($c);
"#,
    );
    assert_eq!(out, "int(42)\n");
}

/// Divergent writes on the two arms use one boxed layout and match PHP on both paths (#2700).
#[test]
fn test_reference_alias_divergent_conditional_writes_match_php() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
$a = 0;
$r =& $a;
if ($argc > 1) { $a = 1; } else { $a = "x"; }
var_dump($a, $r);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        [
            "string(1) \"x\"\nstring(1) \"x\"\n",
            "int(1)\nint(1)\n",
        ]
    );
}

/// Stores through the SOURCE name publish to every other member just like target-name stores,
/// including the existing straight-line by-ref output path (#2700 review).
#[test]
fn test_reference_alias_source_writes_update_every_member() {
    let out = compile_and_run(
        r#"<?php
$x = null;
$y = &$x;
$x = "s";
var_dump($x, $y);

$a = 1;
$b = &$a;
$a = 2;
var_dump($a, $b);

function clobberSource(mixed &$value): void { $value = 42; }
$c = null;
$r = &$c;
clobberSource($c);
var_dump($c, $r);
"#,
    );
    assert_eq!(
        out,
        "string(1) \"s\"\nstring(1) \"s\"\nint(2)\nint(2)\nint(42)\nint(42)\n"
    );
}

/// Generic monomorphizations keep the template's source span but have distinct body scopes.
/// The ambiguity tally must count each scope separately instead of refusing valid instantiations
/// as duplicate alias decisions (#2700 review).
#[test]
fn test_reference_alias_generic_instantiations_keep_distinct_decision_scopes() {
    let out = compile_and_run(
        r#"<?php
function aliasValue<T>(T $value): void {
    $c = null;
    $r = &$c;
    $r = $value;
    var_dump($c, $r);
}
aliasValue(1);
aliasValue("s");
"#,
    );
    assert_eq!(
        out,
        "int(1)\nint(1)\nstring(1) \"s\"\nstring(1) \"s\"\n"
    );
}

/// Every statement-level control-flow wrapper widens alias views after its own merge, not just
/// `if`/`for`: switch, try/catch/finally, while/do-while/foreach and break/continue all match PHP
/// on both runtime paths (#2700 review).
#[test]
fn test_reference_alias_control_flow_variants_match_php() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function switchAlias(bool $flag): void {
    $c = null;
    $r = &$c;
    switch ($flag) {
        case true:
            $r = "switch";
            break;
        default:
            $c = "default";
    }
    var_dump($c, $r);
}
function tryAlias(bool $flag): void {
    $c = null;
    $r = &$c;
    try {
        if ($flag) { throw new Exception("x"); }
        $r = "try";
    } catch (Exception $e) {
        $c = "catch";
        if ($e->getMessage() !== "x") { $c = "wrong"; }
    } finally {
        if (!$flag) { $r = "finally"; }
    }
    var_dump($c, $r);
}
function whileAlias(bool $flag): void {
    $c = null;
    $r = &$c;
    $i = 0;
    while ($i < 2) {
        $i++;
        if ($flag) { $r = "while"; continue; }
        $c = "while-default";
        break;
    }
    var_dump($c, $r);
}
function doWhileAlias(bool $flag): void {
    $c = null;
    $r = &$c;
    $i = 0;
    do {
        $i++;
        if ($flag) { $r = "do-while"; } else { $c = "do-default"; }
    } while ($i < 1);
    var_dump($c, $r);
}
function foreachAlias(bool $flag): void {
    $c = null;
    $r = &$c;
    foreach ([1] as $value) {
        if ($flag) { $r = "foreach"; } else { $c = "foreach-default"; }
        if ($value !== 1) { $r = "wrong"; }
    }
    var_dump($c, $r);
}
$flag = $argc > 1;
switchAlias($flag);
tryAlias($flag);
whileAlias($flag);
doWhileAlias($flag);
foreachAlias($flag);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        [
            "string(7) \"default\"\nstring(7) \"default\"\nstring(7) \"finally\"\nstring(7) \"finally\"\nstring(13) \"while-default\"\nstring(13) \"while-default\"\nstring(10) \"do-default\"\nstring(10) \"do-default\"\nstring(15) \"foreach-default\"\nstring(15) \"foreach-default\"\n",
            "string(6) \"switch\"\nstring(6) \"switch\"\nstring(5) \"catch\"\nstring(5) \"catch\"\nstring(5) \"while\"\nstring(5) \"while\"\nstring(8) \"do-while\"\nstring(8) \"do-while\"\nstring(7) \"foreach\"\nstring(7) \"foreach\"\n",
        ]
    );
}

/// Closure scope names use line/column, so two included files can spell the same closure scope.
/// Span source identity must still keep their alias decisions and ambiguity tallies distinct.
#[test]
fn test_reference_alias_closures_in_distinct_sources_keep_distinct_decisions() {
    let closure = r#"<?php
$f = function(): void {
    $c = null;
    $r = &$c;
    $r = 1;
    var_dump($c, $r);
};
$f();
"#;
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire __DIR__ . '/a.php';\nrequire __DIR__ . '/b.php';\n",
            ),
            ("a.php", closure),
            ("b.php", closure),
        ],
        "main.php",
    );
    assert_eq!(out, "int(1)\nint(1)\nint(1)\nint(1)\n");
}

/// Two generic instantiations share template spans but must not share conditional-store
/// retirement or ambiguity tallies. Both flag paths run in both instantiations (#2700 review).
#[test]
fn test_reference_alias_generic_conditional_instantiations_run_both_paths() {
    let out = compile_and_run(
        r#"<?php
function genericConditionalAlias<T>(T $value, bool $flag): void {
    $c = null;
    $r =& $c;
    if ($flag) { $r = 1; }
    var_dump($c, $r);
}
genericConditionalAlias(1, true);
genericConditionalAlias("s", false);
genericConditionalAlias(1, false);
genericConditionalAlias("s", true);
"#,
    );
    assert_eq!(
        out,
        "int(1)\nint(1)\nNULL\nNULL\nNULL\nNULL\nint(1)\nint(1)\n"
    );
}

/// Each rebind moves only the target to a new alias generation. Legacy and Publish decisions
/// alternate without leaking a later store into the target's former cell (#2700 review).
/// The publishToPublish arm deliberately carries no increment: a `$r++` disqualifies the
/// target (PostIncrement sets alias_storage_external), which used to turn both of its
/// generations Legacy and silently un-exercise the Publish-to-Publish alternation the arm
/// exists to pin (review R13 GLM F-2). Increment-through-alias behavior stays pinned by
/// test_reference_alias_compound_and_incdec_writes_read_php_exact.
#[test]
fn test_reference_alias_rebinding_generation_matrix_matches_php() {
    let out = compile_and_run(
        r#"<?php
function legacyToPublish($p): void {
    $c = null;
    $r =& $p;
    $r =& $c;
    $r = 1;
    var_dump($c, $r, $p);
}
function publishToPublish(): void {
    $a = 1;
    $b = 10;
    $r =& $a;
    $r = 2;
    $r =& $b;
    $r = 20;
    $a = 30;
    var_dump($a, $b, $r);
}
function publishToLegacy($p): void {
    $a = 1;
    $r =& $a;
    $r = 2;
    $r =& $p;
    $r = 3;
    var_dump($a, $r, $p);
}
function legacyToLegacy($p, $q): void {
    $r =& $p;
    $r =& $q;
    $r = 3;
    var_dump($p, $q, $r);
}
legacyToPublish("p");
publishToPublish();
publishToLegacy(1);
legacyToLegacy(1, 2);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(1)\nint(1)\nstring(1) \"p\"\n",
            "int(30)\nint(20)\nint(20)\n",
            "int(2)\nint(3)\nint(3)\n",
            "int(1)\nint(3)\nint(3)\n",
        )
    );
}

/// Conditional writes after rebinding update only the cell selected at runtime. Departed
/// members, the rebound target, and a generation whose former source was a parameter all match
/// PHP on both paths (#2700 review).
#[test]
fn test_reference_alias_conditional_write_after_rebinding_keeps_departed_cell() {
    let out = compile_and_run(
        r#"<?php
function departedMember(bool $flag): void {
    $a = null;
    $b = null;
    $r =& $a;
    $s =& $r;
    $r =& $b;
    if ($flag) { $s = 1; }
    var_dump($a, $s, $r, $b);
}
function reboundTarget(bool $flag): void {
    $a = null;
    $c = null;
    $r =& $a;
    $r =& $c;
    if ($flag) { $r = 1; }
    var_dump($a, $c, $r);
}
function externalGeneration($p, bool $flag): void {
    $c = null;
    $r =& $p;
    $r =& $c;
    if ($flag) { $r = 1; }
    var_dump($p, $c, $r);
}
departedMember(false);
departedMember(true);
reboundTarget(false);
reboundTarget(true);
externalGeneration("p", false);
externalGeneration("p", true);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "NULL\nNULL\nNULL\nNULL\nint(1)\nint(1)\nNULL\nNULL\n",
            "NULL\nNULL\nNULL\nNULL\nint(1)\nint(1)\n",
            "string(1) \"p\"\nNULL\nNULL\nstring(1) \"p\"\nint(1)\nint(1)\n",
        )
    );
}

/// A conditional by-ref call intentionally keeps the existing scalar reference-output path;
/// both the skipped and executed paths match PHP (#2700 review).
#[test]
fn test_reference_alias_conditional_byref_call_matches_php() {
    let out = compile_and_run(
        r#"<?php
function clobberConditionalAlias(mixed &$value): int { $value = 42; return $value; }
function conditionalByrefAlias(bool $flag): void {
    $c = null;
    $r =& $c;
    if ($flag) { clobberConditionalAlias($r); }
    var_dump($c, $r);
}
conditionalByrefAlias(false);
conditionalByrefAlias(true);
"#,
    );
    assert_eq!(out, "NULL\nNULL\nint(42)\nint(42)\n");
}

/// An include-once guard is a real conditional write boundary and a real runtime guard. The
/// alias is formed unconditionally before it; the included store runs once and publishes to both
/// names, while the second include produces neither output nor a second store (#2700 review).
#[test]
fn test_reference_alias_include_once_guard_lowers_and_runs() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
$c = null;
$r =& $c;
include_once 'write.php';
include_once 'write.php';
var_dump($c, $r);
"#,
            ),
            ("write.php", "<?php\necho \"ran\\n\";\n$r = 1;\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "ran\nint(1)\nint(1)\n");
}

/// Rebinding onto a concretely typed parameter cell keeps the payload metadata of the cell the
/// name now aliases: a compatible store through the rebound name writes the raw cell instead of
/// emitting the boxed path against stale metadata (#2700 review; measured segfault before the
/// rebind retyped the slot payload metadata). Both the straight-line and the conditional-write
/// generation match PHP on every path.
#[test]
fn test_reference_alias_rebind_onto_typed_cell_keeps_the_new_cell_representation() {
    let out = compile_and_run(
        r#"<?php
function straightRebind(int $p): void {
    $c = null;
    $r =& $c;
    $r = 1;
    $r =& $p;
    $r = 5;
    var_dump($p, $c);
}
function conditionalRebind(int $p, $flag): void {
    $c = null;
    $r =& $c;
    if ($flag) { $r = 1; }
    $r =& $p;
    $r = 5;
    var_dump($p, $c);
}
straightRebind(10);
conditionalRebind(10, true);
conditionalRebind(10, false);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(5)\nint(1)\n",
            "int(5)\nint(1)\n",
            "int(5)\nNULL\n",
        )
    );
}

/// A member joining an alias group after a publication store must be declared with the shared
/// cell's physical payload, not the published logical type: the cell stays boxed while the
/// logical view widened, and declaring the joiner with the logical type made its next store
/// compile the raw path into a boxed cell (#2700 review F1; measured segfault before the
/// alias declaration derived slot and owner metadata from the physical payload).
#[test]
fn test_reference_alias_join_after_publication_uses_the_physical_cell_payload() {
    let out = compile_and_run(
        r#"<?php
$c = null;
$r =& $c;
$r = 1;
$s =& $c;
$s = 2;
var_dump($c, $s);
"#,
    );
    assert_eq!(out, "int(2)\nint(2)\n");
}

/// A conditional-depth rebind makes the cell identity path-dependent while slot metadata is
/// whole-frame: every path must agree on a boxed representation, hoisted to function entry for
/// parameters and to the first store for locals (#2700 review F2; measured segfault — boxed
/// store prologue dereferencing a raw int cell's payload word — and silent corruption on clean
/// main before the conditional-rebind participants were force-boxed whole-frame).
#[test]
fn test_reference_alias_conditional_rebind_boxes_every_path() {
    let out = compile_and_run(
        r#"<?php
function paramCell(int $p, bool $flag): void {
    $c = null;
    $r =& $c;
    if ($flag) { $r =& $p; }
    $r = 5;
    var_dump($p, $c);
}
function localCell(bool $flag): void {
    $c = null;
    $d = 10;
    $r =& $c;
    if ($flag) { $r =& $d; }
    $r = 5;
    var_dump($d, $c);
}
function stringCell(bool $flag): void {
    $c = null;
    $d = "hello";
    $r =& $c;
    if ($flag) { $r =& $d; }
    $r = "world";
    var_dump($d, $c);
}
paramCell(10, false);
paramCell(10, true);
localCell(false);
localCell(true);
stringCell(false);
stringCell(true);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(10)\nint(5)\n",
            "int(5)\nNULL\n",
            "int(10)\nint(5)\n",
            "int(5)\nNULL\n",
            "string(5) \"hello\"\nstring(5) \"world\"\n",
            "string(5) \"world\"\nNULL\n",
        )
    );
}

/// A conditional rebind between two differently-typed BY-VALUE parameters with no ordinary
/// assignments must keep the LegacyConditional boxing path. Parameters have no `assigns`
/// entries, so without the `local_binding_depth` check in `component_has_visible_assigns`
/// the scan sees no type evidence and decides Legacy (no boxing) — then `$r` reads raw
/// int/float bits through a Mixed-typed alias (Greptile P1/P2, SHA e65c20c370/b25b96b698;
/// measured wrong output where PHP prints int(42)/float(3.14)).
#[test]
fn test_reference_alias_conditional_rebind_between_typed_params_without_assigns() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function f(int $a, float $b, bool $flag): void {
    $r =& $a;
    if ($flag) { $r =& $b; }
    var_dump($r);
}
f(42, 3.14, $argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        [
            "int(42)\n",
            "float(3.14)\n",
        ]
    );
}

/// An unrelated same-named method declaring a pointer parameter must not suppress the
/// typed by-ref mark a legitimate call needs (Greptile P1, SHA 25ff042b1a: "Unrelated
/// methods break reference calls"). The scan collects every class declaring the method
/// name as candidates, so B::m(?ptr<u8> $n) sat alongside A::m(int &$n); the global
/// any_pointer gate then skipped the passed_by_ref_rejects_null mark, the conditional
/// component stayed in the force-box set, the entry hoist boxed $a, and A::m read the
/// box pointer as the payload (measured int(4474472624) where PHP prints int(1)).
/// The mark is now computed per candidate, independent of the pointer gate; the
/// pointer candidate keeps its natural-storage protection via disqualify_root.
#[test]
fn test_reference_alias_unrelated_pointer_method_does_not_mask_typed_byref_call() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
class A { function m(int &$n): int { return $n; } }
class B { function m(?ptr<u8> $n): int { return 0; } }
$a = 1;
$d = 2;
$r =& $a;
$flag = $argc > 1;
if ($flag) { $r =& $d; }
$obj = new A();
var_dump($obj->m($a), $a, $d, $r);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        [
            "int(1)\nint(1)\nint(2)\nint(1)\n",
            "int(1)\nint(1)\nint(2)\nint(2)\n",
        ]
    );
}

/// An in-place by-ref builtin argument read through a published alias must load the tagged box
/// when the shared cell is boxed, not the published logical type (#2700 review F3; measured
/// segfault — raw array load from a boxed Mixed cell — before ref-bound loads derived their
/// representation from the physical payload for explicit group members).
#[test]
fn test_reference_alias_in_place_byref_builtin_reads_the_boxed_cell() {
    let out = compile_and_run(
        r#"<?php
$c = null;
$r =& $c;
$r = [3, 1, 2];
sort($r);
var_dump($c);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "array(3) {\n",
            "  [0]=>\n  int(1)\n",
            "  [1]=>\n  int(2)\n",
            "  [2]=>\n  int(3)\n",
            "}\n",
        )
    );
}

/// A conditional rebind onto a by-reference parameter's cell cannot box the frame-owned
/// members of the alias component: that cell belongs to the caller and keeps the
/// representation the caller compiled, so the component keeps the legacy lowering
/// (#2700 review R4.1; measured segfault on the candidate — boxed store prologue
/// dereferencing the caller's raw int cell — before caller-owned components were excluded
/// from every boxing path).
#[test]
fn test_reference_alias_conditional_rebind_onto_byref_param_keeps_caller_cell_raw() {
    let out = compile_and_run(
        r#"<?php
function byrefRebind(int &$p, bool $flag): void {
    $c = null;
    $r =& $c;
    if ($flag) { $r =& $p; }
    $r = 5;
    var_dump($p, $c);
}
$a = 10;
byrefRebind($a, true);
"#,
    );
    assert_eq!(out, "int(5)\nNULL\n");
}

/// Same hazard through a by-reference capture: the capture's cell is the enclosing
/// frame's storage. This two-capture fixture (`use (&$c, &$p)`) prints `int(5) NULL` on
/// clean main as well (verified: exit 0 on all three builds), so it pins the candidate's
/// behavior rather than guarding a main crash; the shape clean main actually segfaults on
/// is the single-capture variant pinned by the next test (review R8 GLM F-1: the earlier
/// docblock overstated the base behavior for this fixture; #2700 review R4.1).
#[test]
fn test_reference_alias_rebind_onto_byref_capture_keeps_caller_cell_raw() {
    let out = compile_and_run(
        r#"<?php
$c = null;
$p = 10;
$f = function () use (&$c, &$p): void {
    $r =& $c;
    $r =& $p;
    $r = 5;
    var_dump($p, $c);
};
$f();
"#,
    );
    assert_eq!(out, "int(5)\nNULL\n");
}

/// The single-capture variant (`use (&$p)` only): the rebind target's cell is the
/// enclosing frame's storage and clean main SEGFAULTS on this shape (verified: exit 139),
/// where the candidate prints PHP's output. This is the fixture the R4.1 caller-owned gate
/// actually guards (review R8 GLM F-1; #2700 review R4.1).
#[test]
fn test_reference_alias_rebind_onto_single_byref_capture_keeps_caller_cell_raw() {
    let out = compile_and_run(
        r#"<?php
$c = null;
$p = 10;
$f = function () use (&$p): void {
    $r =& $c;
    $r =& $p;
    $r = 5;
    var_dump($p, $c);
};
$f();
"#,
    );
    assert_eq!(out, "int(5)\nNULL\n");
}

/// Heap-clean pin for stores published through alias cells: publication retypes slot and
/// owner payload metadata, which drives frame cleanup, so the object/string/rebind shapes
/// must release every replaced occupant (review R8 GLM F-3). Clean main refuses the object
/// shapes at compile time ("Property access requires an object or typed pointer"); the
/// candidate runs them PHP-exact with a clean leak summary (verified with --heap-debug on
/// the exact head).
#[test]
fn test_reference_alias_published_stores_are_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class N { public $x = 1; }
$c = null;
$r = &$c;
$r = new N();
$r = new N();
var_dump($c->x);
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "int(1)\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );

    let out = compile_and_run_with_heap_debug(
        r#"<?php
$c = null;
$r = &$c;
$r = str_repeat("ab", 100);
$r = str_repeat("cd", 100);
var_dump(strlen($c));
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "int(200)\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );

    let out = compile_and_run_with_heap_debug(
        r#"<?php
class N { public $x = 1; }
$c = null;
$r = &$c;
$r = new N();
$d = 5;
$r = &$d;
$r = 6;
var_dump($d, $c->x);
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "int(6)\nint(1)\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Heap-clean pin for a conditional rebind onto a by-value container parameter: the
/// function-entry hoist already promotes such a parameter to an owned boxed cell, and the
/// by-value shadow machinery must not privatize it a second time — doing so cloned the
/// payload into a second cell the frame cleanup never released (measured: 3 live blocks
/// per call on the taken path — payload, tag and cell — for string, array and object
/// payloads where clean main is heap-clean and the untaken path stays clean; review R9
/// GLM F-1, fixed by skipping the shadow for parameters that already own a ref-cell).
/// Both arms run per argument vector (`$argc > 1` keeps the branch runtime-conditional
/// through the post-typecheck optimizer).
#[test]
fn test_reference_alias_conditional_rebind_onto_container_param_is_heap_clean() {
    let runs = compile_and_run_with_heap_debug_per_argv(
        r#"<?php
class N { public function __construct(public int $x) {} }
function ob(?N $p, bool $f): void { $c = null; $r =& $c; if ($f) { $r =& $p; } var_dump($p?->x, $c?->x); }
ob(new N(1), $argc > 1);
"#,
        &[&[], &["x"]],
    );
    for out in &runs {
        assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, "int(1)\nNULL\n");
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{}",
            out.stderr
        );
    }

    let runs = compile_and_run_with_heap_debug_per_argv(
        r#"<?php
function ob(?string $p, bool $f): void { $c = null; $r =& $c; if ($f) { $r =& $p; } var_dump($p, $c); }
ob("hello", $argc > 1);
"#,
        &[&[], &["x"]],
    );
    for out in &runs {
        assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, "string(5) \"hello\"\nNULL\n");
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{}",
            out.stderr
        );
    }

    let runs = compile_and_run_with_heap_debug_per_argv(
        r#"<?php
function ob(?array $p, bool $f): void { $c = null; $r =& $c; if ($f) { $r =& $p; } var_dump($p, $c); }
ob([1, 2], $argc > 1);
"#,
        &[&[], &["x"]],
    );
    for out in &runs {
        assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
        assert_eq!(
            out.stdout,
            "array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\nNULL\n"
        );
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{}",
            out.stderr
        );
    }
}

/// A typed by-reference callee on a local that a conditional rebind participates in must
/// read the local's real payload, not a box pointer: the checker types such names
/// concretely (it refuses to box names passed by reference), so lowering must not
/// force-box them either. Before R10 the lowering's force-box set ignored the
/// passed-by-reference fact and boxed the local anyway — measured int(4517970904)
/// where PHP and clean main print int(1) (#2700 review R10 GLM F-1, reproduced on the
/// exact head; fixed by plumbing the scan's passed_by_ref set into the lowering's
/// force-box filter, including the null-rejecting by-ref positions such as `int &$x`).
/// Both arms run per argument vector ($argc > 1 keeps the branch runtime-conditional
/// through the post-typecheck optimizer).
#[test]
fn test_reference_alias_typed_byref_callee_on_conditional_rebind_local_reads_php() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function inner(int &$x): int { return $x; }
function q(bool $f): void { $c = null; $r =& $c; $d = 1;
    if ($f) { $r =& $d; } else { $r =& $c; }
    var_dump(inner($d), $d, $c, $r); }
q($argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        [
            "int(1)\nint(1)\nNULL\nNULL\n",
            "int(1)\nint(1)\nNULL\nint(1)\n",
        ]
    );
}

/// The writing variant: a typed by-reference callee that WRITES through the parameter of
/// a conditionally-rebound parameter must not segfault — before R10 the force-boxed
/// parameter made the callee write through the box pointer (measured exit 139 where PHP
/// and clean main print int(42); #2700 review R10 GLM F-1, fixed by the same
/// passed-by-reference filter).
#[test]
fn test_reference_alias_typed_byref_callee_write_on_conditional_rebind_param() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function setv(int &$n, int $v): void { $n = $v; }
function q(int $p, bool $f): void { $c = null; $r =& $c; if ($f) { $r =& $p; } setv($p, 42); var_dump($p, $c); }
q(1, $argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(outputs, ["int(42)\nNULL\n", "int(42)\nNULL\n"]);
}

/// Nullable by-ref parameter variant of the caller-owned component gate
/// (#2700 review R4.1 fixtures).
#[test]
fn test_reference_alias_conditional_rebind_onto_nullable_byref_param() {
    let out = compile_and_run(
        r#"<?php
function nullableByrefRebind(?int &$p, bool $flag): void {
    $c = null;
    $r =& $c;
    if ($flag) { $r =& $p; }
    $r = 5;
    var_dump($p, $c);
}
$a = 10;
nullableByrefRebind($a, true);
"#,
    );
    assert_eq!(out, "int(5)\nNULL\n");
}

/// A store through an explicit alias whose value representation differs from the cell's
/// (Int vs Float) boxes the generation whole-frame, like a conditional write, so the
/// publication that follows the store stays truthful (#2700 review R4.2; measured
/// float(1.0E-323) where PHP prints float(2.5) on an int cell, and the mirror
/// int(4611686018427387904) on a float cell, before numeric-span generations were boxed).
#[test]
fn test_reference_alias_numeric_span_store_boxes_the_generation() {
    let out = compile_and_run(
        r#"<?php
$a = 1;
$r =& $a;
$r = 2.5;
var_dump($a);
$b = 1.5;
$s =& $b;
$s = 2;
var_dump($b);
"#,
    );
    assert_eq!(out, "float(2.5)\nint(2)\n");
}

/// Closure scope keys carry the span's source identity next to line and column: two
/// included files spelling the same closure at the same coordinates get distinct scopes,
/// so the second file's pre-scan cannot retire the first file's derived-store decisions
/// (#2700 review R4.3; measured wrong output then segfault on the candidate, and a compile
/// refusal on clean main, before source identity joined the scope key).
#[test]
fn test_reference_alias_closure_scopes_keep_source_identity() {
    let closure = r#"<?php
$f = function () use ($flag): void {
    $c = "hello";
    $r =& $c;
    if ($flag) { $r = 1; } else { $r = "x"; }
    var_dump($c, $r);
};
$f();
"#;
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\n$flag = true;\nrequire __DIR__ . '/a.php';\nrequire __DIR__ . '/b.php';\n",
            ),
            ("a.php", closure),
            ("b.php", closure),
        ],
        "main.php",
    );
    assert_eq!(out, "int(1)\nint(1)\nint(1)\nint(1)\n");
}

/// A store through an alias that changes the cell's representation class must not publish
/// onto a concrete cell: the planner now routes such generations to the legacy lowering
/// (the markable predicate refuses inexact members), which is what clean main runs.
/// Before R6 the candidate published the string store onto the int cell and printed
/// pointer garbage where PHP and clean main both print `3,3:4` (#2700 review R6 F-1,
/// verified against a clean main build: main compiled and ran this program correctly).
#[test]
fn test_reference_alias_store_class_change_keeps_legacy_lowering() {
    let out = compile_and_run(
        r#"<?php
function render(int $base, string $label): string {
    $value = 0; $ref =& $value;
    $ref = $base; $ref = $value + 1; $ref = $label; $ref = 3;
    return implode(",", [$value, $ref]) . ":" . ($value + 1);
}
echo render(5, "name"), "\n";
"#,
    );
    assert_eq!(out, "3,3:4\n");
}

/// Same class on an object store: before R6 the candidate failed with an internal
/// "local load from PHP type Object as Int" backend error where PHP and clean main both
/// print `3` (#2700 review R6 F-2, verified against a clean main build).
#[test]
fn test_reference_alias_object_store_on_int_cell_keeps_legacy_lowering() {
    let out = compile_and_run(
        r#"<?php
class Tag { public $n = 1; }
function t05(): int {
    $value = 0; $ref =& $value;
    $ref = $value + 1; $ref = new Tag(); $ref = 3;
    return $value;
}
echo t05(), "\n";
"#,
    );
    assert_eq!(out, "3\n");
}

/// An all-exact store mix (int literal then string literal) boxes the generation
/// whole-frame (PublishConditional) instead of publishing onto the concrete cell: PHP
/// prints the string on both names, where clean main refuses the program outright
/// ("cannot reassign $r from int to string") — verified on both binaries at R6.
#[test]
fn test_reference_alias_exact_store_class_mix_boxes_the_generation() {
    let out = compile_and_run(
        r#"<?php
$a = 1; $r =& $a; $r = 2; $r = "s"; var_dump($a, $r);
"#,
    );
    assert_eq!(out, "string(1) \"s\"\nstring(1) \"s\"\n");
}

/// A PublishConditional (boxed) alias member read inside a numeric expression must not be
/// treated as a numeric-region local: `numeric_expression` excludes `ref_alias_boxed_locals`
/// members from the Mixed-numeric path (numeric_regions.rs), and the read must observe the
/// boxed cell's runtime value. PHP prints 42 then 43; clean main prints 1 then 1 (legacy
/// stale view), and the candidate matches PHP in default mode (#2700 review R6 F-4; the
/// typed-scalar and null-coalesce consumers of the same set are unreachable because declared
/// typed locals and `??=` shapes force the legacy lowering and never enter the set).
#[test]
fn test_reference_alias_boxed_member_in_numeric_expression_reads_the_cell() {
    let out = compile_and_run(
        r#"<?php
function g(bool $flag): void {
    $c = null; $r =& $c;
    if ($flag) { $r = 41; } else { $r = 42; }
    echo $c + 1, "\n";
}
g(true); g(false);
"#,
    );
    assert_eq!(out, "42\n43\n");
}

/// A straight-line `null` store through an alias whose cell was concrete before the alias
/// must not publish `Void` into the payload metadata: doing so retypes the slot and owner,
/// so the next store writes no payload and the reads reinterpret the old bits. The planner
/// now routes such a generation (Void store + concrete exact store, no null-initialized
/// member) through the boxed-layout decision, and each store carries its own representation.
/// Before R7 the candidate printed `string(1) "` then exited 255 where PHP and clean main
/// print `string(1) "b"` on a string cell, and float(5.0E-324) where both print float(2.5)
/// on a float cell (#2700 review R7 F-1, verified against a clean main build).
#[test]
fn test_reference_alias_null_store_on_concrete_cell_boxes_the_generation() {
    let out = compile_and_run(
        r#"<?php
$s = "a";
$r = &$s;
$r = null;
$r = "b";
var_dump($s);
"#,
    );
    assert_eq!(out, "string(1) \"b\"\n");

    let out = compile_and_run(
        r#"<?php
$s = 1.5;
$r = &$s;
$r = null;
$r = 2.5;
var_dump($s);
"#,
    );
    assert_eq!(out, "float(2.5)\n");
}

/// The boxed null store writes through the alias like PHP: the read between the two stores
/// observes the null. Clean main keeps the pre-alias view there (it prints `ab` where PHP
/// prints `b` — tracked in #3044); the candidate matches PHP (#2700 review R7 F-1).
#[test]
fn test_reference_alias_null_store_propagates_through_the_boxed_alias() {
    let out = compile_and_run(
        r#"<?php
$s = "a";
$r = &$s;
$r = null;
echo $s;
$r = "b";
echo $s;
"#,
    );
    assert_eq!(out, "b");
}

/// Control for the R7 void-on-concrete rule: a generation whose only concrete evidence is a
/// null-initialized member keeps publishing, because the null-initialized promotion re-boxes
/// the cell to Mixed at the alias site, which already carries every store's own
/// representation. PHP prints `string(1) "b"`; clean main prints NULL (tracked in #3032).
#[test]
fn test_reference_alias_null_store_on_null_initialized_cell_keeps_publishing() {
    let out = compile_and_run(
        r#"<?php
$s = null;
$r = &$s;
$r = null;
$r = "b";
var_dump($s);
"#,
    );
    assert_eq!(out, "string(1) \"b\"\n");
}

/// Membership windows are compared by walk-order ordinal, not by `(source_id, line, col)`:
/// included files are spliced into the flat program in execution order, so a main-file store
/// after a `require` sorts AFTER the included rebind. Before R7 the span ordering treated the
/// post-include store as inside the window, authorized a boxed store through the abandoned
/// cell and printed silent wrong output (`int(0) int(1) int(0)`) where PHP prints
/// `string(5) "hello" int(1) string(5) "hello"`. The candidate now refuses the program with
/// the same diagnostic as clean main; the refusal itself is a pre-existing main deviation
/// from PHP tracked in #3045 (#2700 review R7 P1, verified against a clean main build).
#[test]
fn test_reference_alias_include_rebind_then_store_refuses_like_main() {
    let message = check_files_error_message(
        &[
            (
                "p.php",
                "<?php\nclass Holder { public $n = 7; }\nfunction t(Holder $h): void {\n    $c = null;\n    $r = &$c;\n    $r = 1;\n    require __DIR__ . '/incq.php';\n    $r = \"hello\";\n    var_dump($h->n, $c, $r);\n}\nt(new Holder());\n",
            ),
            ("incq.php", "<?php\n$q = &$h->n;\n$r = &$q;\n"),
        ],
        "p.php",
    );
    assert!(
        message.contains("cannot reassign $r from int to string"),
        "unexpected diagnostic: {}",
        message
    );
}

/// Disqualifying write shapes on an alias member keep the legacy lowering, and the legacy
/// lowering is PHP-exact for these forms: compound assignment and increment read back the
/// written value through the source name on every build (clean main included). Pins the
/// disqualify path so a future planner change cannot silently route these forms into
/// publication (#2700 review R7 F-2).
#[test]
fn test_reference_alias_compound_and_incdec_writes_read_php_exact() {
    let out = compile_and_run(
        r#"<?php
$s = "a";
$r = &$s;
$r .= "b";
var_dump($s);
"#,
    );
    assert_eq!(out, "string(2) \"ab\"\n");

    let out = compile_and_run(
        r#"<?php
$i = 1;
$r = &$i;
$r++;
var_dump($i);
"#,
    );
    assert_eq!(out, "int(2)\n");
}

/// Same pin for the unpack write forms: list assignment, foreach by value and foreach by
/// reference over a named array all read PHP-exact on clean main and on the candidate
/// (#2700 review R7 F-2; the by-reference foreach rebinds the member to the array elements,
/// which detaches it from the aliased cell exactly like PHP).
#[test]
fn test_reference_alias_list_and_foreach_writes_read_php_exact() {
    let out = compile_and_run(
        r#"<?php
$s = "a";
$r = &$s;
[$r] = ["b"];
var_dump($s);
"#,
    );
    assert_eq!(out, "string(1) \"b\"\n");

    let out = compile_and_run(
        r#"<?php
$s = "a";
$r = &$s;
foreach (["x", "y"] as $r) { }
var_dump($s);
"#,
    );
    assert_eq!(out, "string(1) \"y\"\n");

    let out = compile_and_run(
        r#"<?php
$s = "a";
$r = &$s;
$arr = ["x", "y"];
foreach ($arr as &$r) { }
var_dump($s);
"#,
    );
    assert_eq!(out, "string(1) \"a\"\n");
}

/// End-to-end pin for the conditional-site inventory's lowering consumer: a conditional
/// rebind onto a NON-variable source (array element) files a conditional site, and lowering
/// skips the whole-frame payload-metadata retype inside the arm. The condition is runtime
/// (`$argc > 1`, run per argument vector) so the branch survives the post-typecheck optimizer
/// down to lowering — a literal flag is constant-folded and never exercises the gate (review
/// R8 deepseek F-1: the previous literal-flag fixture was vacuous). On the taken path the
/// alias forms at runtime and the following store writes through to the array element; on the
/// untaken path the store stays a plain local store. Both arms read PHP-exact on clean main
/// and on the candidate (verified on all three builds; #2700 review R7 F-3; the inventory
/// itself is pinned by the lib test
/// `conditional_non_variable_rebind_files_the_conditional_site_inventory`).
#[test]
fn test_reference_alias_conditional_array_element_rebind_runs_php_exact_on_both_paths() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
$arr = [0];
$r = 1;
if ($argc > 1) { $r = &$arr[0]; }
$r = 5;
var_dump($r, $arr[0]);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(outputs, ["int(5)\nint(0)\n", "int(5)\nint(5)\n"]);
}

/// Rebinding onto a NON-variable source (array element) keeps the legacy lowering:
/// the previous source local is untouched and no publication group forms — the
/// detach branches on those paths are defensive no-ops (review R10 deepseek F-1:
/// the docs over-sold the detach). PHP, clean main and the candidate all print the
/// same output on this shape (verified on the exact head); the write through the
/// new alias still reaches the array element through the legacy path.
#[test]
fn test_reference_alias_non_variable_rebind_keeps_previous_source_untouched() {
    let out = compile_and_run(
        r#"<?php
$c = "c";
$r =& $c;
$arr = [0];
$r =& $arr[0];
$r = 5;
var_dump($c, $r, $arr[0]);
"#,
    );
    assert_eq!(out, "string(1) \"c\"\nint(5)\nint(5)\n");
}

/// A typed by-reference callee on a conditionally-rebound parameter, followed by a store
/// through the rebound target after the merge: the whole alias component keeps the legacy
/// lowering (review R10b GLM F-1). Before the component-Legacy planner rule, the R10
/// force-box filter removed the component from the boxed set while the straight-line
/// generation still published — the null-initialized source was promoted into a Mixed cell
/// and the shared name carried whole-frame Mixed metadata, so the post-merge store compiled
/// a boxed store into the by-ref parameter's raw int cell on the taken path (measured
/// segfault exit 139 where PHP and clean main print int(5)). The taken arm is PHP-exact;
/// the untaken arm is main-identical (clean main prints int(42)/NULL/NULL where PHP
/// propagates the store — the pre-existing #3032/#3044 stale family, not expanded here).
#[test]
fn test_reference_alias_typed_byref_callee_store_through_rebound_target_runs_main_identical() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function setv(int &$n, int $v): void { $n = $v; }
function q(int $p, bool $f): void { $c = null; $r =& $c; if ($f) { $r =& $p; } setv($p, 42); $r = 5; var_dump($p, $r, $c); }
q(10, $argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(outputs, ["int(42)\nNULL\nNULL\n", "int(5)\nint(5)\nNULL\n"]);
}

/// A by-value argument of a callee that declares a by-reference parameter is NOT marked
/// passed_by_ref (review R10b GLM F-2 / deepseek F-1): only a genuine by-reference
/// position may exclude an alias component from force-boxing. The blanket mark removed
/// the force-box from the by-value name, left the straight-line generation publishing,
/// and segfaulted the post-merge store through the rebound target (measured exit 139
/// where PHP and clean main print int(5)). Both arms are PHP-exact after the tri-state
/// fix — on the untaken arm better than clean main, which keeps the stale NULL view.
#[test]
fn test_reference_alias_byvalue_argument_of_byref_callee_keeps_php_exact() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function takes2(int &$n, int $v): int { return $v; }
function q(int $p, bool $f): void { $c = null; $r =& $c; if ($f) { $r =& $p; } $t = 0; takes2($t, $p); $r = 5; var_dump($p, $r, $c, $t); }
q(10, $argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        ["int(10)\nint(5)\nint(5)\nint(0)\n", "int(5)\nint(5)\nNULL\nint(0)\n"]
    );
}

/// The documented candidate-only refusal (#3050): a store published onto a null-initialized
/// generation makes a later type-changing store fail the ordinary merge. Clean main compiles
/// the program with a stale view (measured on the exact head); the candidate refuses with
/// the ordinary merge diagnostic. Pins the documented behavior so a planner change cannot
/// silently accept or silently miscompile the shape (review R10b GLM F-3: the refusal was
/// documented in types.md but had no fixture).
#[test]
fn test_reference_alias_null_init_generation_type_change_store_refuses_as_documented() {
    let message = check_files_error_message(
        &[(
            "main.php",
            "<?php\n$c = null;\n$r = &$c;\n$r = 1;\n$c = $argv[0];\nvar_dump($c, $r);\n",
        )],
        "main.php",
    );
    assert!(
        message.contains("cannot reassign $c from int to string"),
        "unexpected diagnostic: {}",
        message
    );
}

/// `--strict-locals` disables publication: a publication-only program keeps the legacy
/// stale-view behavior there, main-identical (measured on the exact head: clean main prints
/// NULL/NULL in both modes; the default-mode candidate publishes and prints int(5)/int(5),
/// PHP-exact). Pins the documented mode carve-out (review R10b GLM F-4).
#[test]
fn test_reference_alias_strict_locals_keeps_publication_only_programs_main_identical() {
    let source = r#"<?php
$c = null;
$r =& $c;
$r = 5;
var_dump($c, $r);
"#;
    assert_eq!(compile_and_run(source), "int(5)\nint(5)\n");
    assert_eq!(
        compile_cli_file_and_run_with_flags(source, &["--strict-locals"]),
        "NULL\nNULL\n"
    );
}

/// A conditional rebind still force-boxes under `--strict-locals` (the LegacyConditional
/// decision precedes the strict-locals clause), so the candidate stays PHP-exact on both
/// arms where clean main keeps the stale view on the untaken arm (measured on the exact
/// head: clean main --strict-locals prints int(10)/NULL/NULL untaken). Pins the mode nuance
/// review R10b flagged (GLM F-4 / deepseek secondary): "identical to a build without this
/// feature" holds for publication-only programs, not for conditional-rebind force-box
/// shapes.
#[test]
fn test_reference_alias_strict_locals_conditional_rebind_force_box_stays_php_exact() {
    let outputs = compile_cli_file_and_run_with_flags_per_argv(
        r#"<?php
function q(int $p, bool $f): void { $c = null; $r =& $c; if ($f) { $r =& $p; } $r = 5; var_dump($p, $r, $c); }
q(10, $argc > 1);
"#,
        &["--strict-locals"],
        &[&[], &["x"]],
    );
    assert_eq!(outputs, ["int(10)\nint(5)\nint(5)\n", "int(5)\nint(5)\nNULL\n"]);
}

/// A NAMED argument to a typed by-reference position that rejects null carries the same
/// passed_by_ref marks as the positional form (review R12 deepseek F-1): the scan unwraps
/// NamedArg/ErrorSuppress before classifying, exactly like disqualify_root does. Before the
/// unwrap the marks were lost, the component stayed in the force-box set and the typed
/// callee read the box pointer as the payload — measured segfault exit 139 on both arms
/// where PHP and clean main print int(42). Both arms are PHP-exact after the fix.
#[test]
fn test_reference_alias_named_argument_typed_byref_callee_reads_php_exact() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function setv(int &$n, int $v): void { $n = $v; }
function q(int $p, bool $f): void { $c = null; $r =& $c; if ($f) { $r =& $p; } setv(n: $p, v: 42); var_dump($p, $r, $c); }
q(10, $argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(outputs, ["int(42)\nNULL\nNULL\n", "int(42)\nint(42)\nNULL\n"]);
}

/// The read-only named-argument variant: `inner(x: $d)` on a conditionally-rebound local.
/// Pre-fix the lost marks force-boxed the local and the callee printed the box pointer as
/// the payload (measured int(4450649048) where PHP and clean main print int(1)); after the
/// unwrap both arms are PHP-exact (review R12 deepseek F-1).
#[test]
fn test_reference_alias_named_argument_byref_read_on_rebound_local_reads_php_exact() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function inner(int &$x): int { return $x; }
function q(bool $f): void { $c = null; $r =& $c; $d = 1; if ($f) { $r =& $d; } else { $r =& $c; } var_dump(inner(x: $d), $d, $c, $r); }
q($argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        ["int(1)\nint(1)\nNULL\nNULL\n", "int(1)\nint(1)\nNULL\nint(1)\n"]
    );
}

/// A STATIC local inside a conditional rebind keeps the whole alias component on the legacy
/// lowering (review R12 GLM F-1): the static's slot outlives the call and keeps its declared
/// representation, so force-boxing or publishing would stamp Mixed metadata on names whose
/// cell is the static's raw slot on the taken path — measured segfault exit 139 where PHP
/// and clean main exit 0. The taken arm is PHP-exact: the promotion reads the static's
/// payload from its `.comm` symbol, where clean main read the uninitialized frame word —
/// garbage that happened to equal argc on macOS (int(2)) and pointer garbage on linux.
/// Write-through visibility back into the static's symbol remains the tracked static-alias
/// stale-read family, not expanded here.
#[test]
fn test_reference_alias_static_local_in_conditional_rebind_reads_php_exact() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function f(bool $x): void { static $s = 1; $c = null; $r =& $c; if ($x) { $r =& $s; } var_dump($s, $c, $r); }
f($argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(outputs, ["int(1)\nNULL\nNULL\n", "int(1)\nNULL\nint(1)\n"]);
}

/// The store variant of the static shape: a post-merge store through the rebound target.
/// Pre-fix the taken arm segfaulted (exit 139) and the untaken arm published PHP-exact;
/// the component-Legacy rule makes BOTH arms main-identical (clean main prints
/// int(1)/NULL/NULL untaken and int(1)/NULL/int(5) taken) — the sound whole-frame choice,
/// since the shared name's cell is the static's raw slot on the taken path (review R12
/// GLM F-1).
#[test]
fn test_reference_alias_static_local_rebind_store_runs_main_identical() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function f(bool $x): void { static $s = 1; $c = null; $r =& $c; if ($x) { $r =& $s; } $r = 5; var_dump($s, $c, $r); }
f($argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(outputs, ["int(1)\nNULL\nNULL\n", "int(1)\nNULL\nint(5)\n"]);
}

/// A null-initialized source that rebinds away at a later STRAIGHT-LINE site keeps the whole
/// component on the legacy lowering (review R13 GLM F-1): publication would promote the
/// null-init source into a Mixed box, and the straight-line rebind site releases that cell's
/// owner while the remaining member still points at it — measured segfault exit 139 where
/// PHP prints int(5)/int(1)/int(5) and clean main exits 0 with int(5)/NULL/int(5). After the
/// component-Legacy rule the candidate is main-identical (the remaining member's stale NULL
/// read is clean main's pre-existing store-through-alias family, tracked in #3044's family).
#[test]
fn test_reference_alias_null_init_source_rebind_straight_line_runs_main_identical() {
    let out = compile_and_run(
        r#"<?php
$c = null; $r =& $c; $other = 5; $c =& $other; $r = 1; var_dump($c, $r, $other);
"#,
    );
    assert_eq!(out, "int(5)\nNULL\nint(5)\n");
}

/// The read-only variant of the null-init source rebind: pre-fix the remaining member read
/// the tagged-null sentinel as an integer (measured bool(false) + int(9223372036854775806)
/// where PHP and clean main print bool(true) + NULL); after the component-Legacy rule the
/// candidate is PHP-exact and main-identical on this shape (review R13 GLM F-1).
#[test]
fn test_reference_alias_null_init_source_rebind_read_is_php_exact() {
    let out = compile_and_run(
        r#"<?php
$c = null; $r =& $c; $other = 5; $c =& $other; $x = $r; var_dump($x === null, $c, $r, $other);
"#,
    );
    assert_eq!(out, "bool(true)\nint(5)\nNULL\nint(5)\n");
}

/// A variable-callee call (`$fn($d)` parses as ClosureCall, not ExprCall) on an alias-component
/// member carries both passed_by_ref marks (review R13): the runtime callee may bind the
/// argument by reference, so the component keeps the legacy lowering instead of force-boxing
/// the local — pre-fix the first-store hoist boxed `$d` and the runtime-resolved typed by-ref
/// callee read the box pointer as the payload (measured int(4451069496) where PHP and clean
/// main print int(1)). Both arms are main-identical after the fix (clean main prints the same
/// stale NULL for the rebound target on the taken arm).
#[test]
fn test_reference_alias_dynamic_callee_call_on_component_member_runs_main_identical() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function inner(int &$x): int { return $x; }
function q(bool $f): void { $c = null; $r =& $c; $d = 1; $fn = 'inner'; if ($f) { $r =& $d; } var_dump($fn($d), $d, $c, $r); }
q($argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        ["int(1)\nint(1)\nNULL\nNULL\n", "int(1)\nint(1)\nNULL\nNULL\n"]
    );
}

/// A by-value `?int` (tagged-ABI) parameter inside a conditional-rebind component stays
/// PHP-exact on both arms (review R13 deepseek F-2 adjacent-fixture gap; measured on the
/// exact head: clean main keeps the stale NULL view on the untaken arm, the candidate
/// publishes PHP-exact). Pins the tagged-parameter class the R9 heap-clean fixture covers
/// for object/string/array payloads.
#[test]
fn test_reference_alias_tagged_nullable_param_in_conditional_rebind_reads_php_exact() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function q(?int $p, bool $f): void { $c = null; $r =& $c; if ($f) { $r =& $p; } $r = 5; var_dump($p, $r, $c); }
q(10, $argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(outputs, ["int(10)\nint(5)\nint(5)\n", "int(5)\nint(5)\nNULL\n"]);
}

/// Rebinding onto a property source keeps the previous source local untouched and writes
/// through the new alias (review R13 deepseek F-2 adjacent-fixture gap, generalizing the
/// array-element rebind fixture; measured on the exact head: the candidate prints
/// string(1) "keep"/int(5)/int(5), PHP-exact — clean main SIGSEGVs on this shape, tracked
/// in #3061's family).
#[test]
fn test_reference_alias_property_source_rebind_keeps_previous_source_untouched() {
    let out = compile_and_run(
        r#"<?php
class P { public $v = 9; }
$o = new P();
$s = "keep";
$r =& $s;
$r =& $o->v;
$r = 5;
var_dump($s, $r, $o->v);
"#,
    );
    assert_eq!(out, "string(4) \"keep\"\nint(5)\nint(5)\n");
}

/// A conditional rebind onto a by-ref closure capture, called multiple times with different
/// flag values, keeps the whole component on the legacy lowering (review R13 deepseek F-1):
/// the capture's cell belongs to the enclosing frame and keeps its representation, so
/// publication would stamp whole-frame metadata on names whose cell is the capture's raw
/// cell on the taken path — measured segfault exit 139 on the third call where PHP prints
/// int(5)/NULL/int(5) and clean main exits 0 with the main-identical stale view. The scan
/// exports `active_ref_params` (which includes by-ref captures via `closure_ref_params`)
/// because `by_ref_captured_locals` is taken by `enter_local_binding_scope` before the scan
/// runs; the planner routes every generation of a component holding a caller-owned name
/// Legacy, and the lowering's `caller_owned_ref_locals` unions the same export.
#[test]
fn test_reference_alias_conditional_rebind_onto_byref_capture_multi_call_runs_main_identical() {
    let out = compile_and_run(
        r#"<?php
function run(bool $flag): void {
    $p = 10;
    $f = function () use (&$p, $flag): void {
        $c = null; $r =& $c;
        if ($flag) { $r =& $p; }
        $r = 5;
        var_dump($p, $c, $r);
    };
    $f();
}
run(true);
run(false);
run(true);
"#,
    );
    assert_eq!(out, "int(5)\nNULL\nNULL\nint(10)\nNULL\nNULL\nint(5)\nNULL\nNULL\n");
}

/// A conditional rebind onto a foreign cell (property source) followed by a store through
/// the target keeps the whole component on the legacy lowering (review R13 GLM F-1): the
/// property cell belongs to the object and keeps its raw representation, so publication
/// would compile a boxed store into it — measured segfault exit 139 on the second call
/// where PHP prints int(5)/int(5)/int(9) and clean main exits 0 with the main-identical
/// stale view. The scan records `foreign_cell_bound` at the non-variable RefAssign arm and
/// exports it; the planner routes every generation of a component holding such a name
/// Legacy, and the lowering's mark set excludes the same components.
#[test]
fn test_reference_alias_conditional_rebind_onto_property_cell_multi_call_runs_main_identical() {
    let out = compile_and_run(
        r#"<?php
class P { public $v = 9; }
function run(bool $flag): void {
    $c = null; $r =& $c; $o = new P(); $p =& $o->v;
    if ($flag) { $r =& $p; }
    $r = 5;
    var_dump($c, $r, $o->v);
}
run(false);
run(true);
"#,
    );
    assert_eq!(out, "NULL\nNULL\nint(9)\nNULL\nint(5)\nint(5)\n");
}

/// A constructor argument that a typed by-ref `__construct` parameter receives carries both
/// passed_by_ref marks (review R14 GLM F-1): the scan runs before the typed walk resolves the
/// constructor signature, so without the marks the component stays in the force-box set, the
/// entry hoist boxes the local, and the constructor reads the box pointer as the payload —
/// measured segfault exit 139 where PHP and clean main print int(42). The `NewScopedObject` /
/// `NewObject` / `NewGeneric` arm now calls `mark_dynamic_call_args_passed_by_ref` like the
/// `ClosureCall` and `ExprCall` arms.
#[test]
fn test_reference_alias_constructor_byref_param_on_component_member_runs_php_exact() {
    let out = compile_and_run(
        r#"<?php
class K { public function __construct(int &$n) { $n = 42; } }
function run(bool $flag): void {
    $c = null; $r =& $c; $p = 1;
    if ($flag) { $r =& $p; }
    $k = new K($p);
    var_dump($p, $c, $r);
}
run(false);
run(true);
"#,
    );
    assert_eq!(out, "int(42)\nNULL\nNULL\nint(42)\nNULL\nint(42)\n");
}

/// A null-initialized local JOINING a concrete cell does not get the null-init carve-out
/// (review R15 GLM F-1): the carve-out applies only when the cell the generation formed on
/// — the source of its first formation site — is itself null-initialized. Here `$r = null`
/// joins `$a`'s concrete int cell via `$r =& $a`, so the int/str class mix boxes the
/// generation and every store writes through the shared cell — PHP-exact on every platform.
///
/// The stores must stay exactly typed by the syntactic pre-scan: an inexact store
/// (arithmetic on a local, array fetch, call return) disqualifies the generation from
/// boxing and keeps the legacy lowering, which miscompiles the type-mismatched store on
/// every platform — clean main included (its macOS `int(1) int(1)` came from the backend
/// storing the state-flag register, linux stored the raw string pointer). That family is
/// tracked in issue #3131, not expanded here.
#[test]
fn test_reference_alias_null_init_joiner_on_concrete_cell_boxes_and_writes_through() {
    let out = compile_and_run(
        r#"<?php
$r = null; $a = 1; $r =& $a; $r = 2; $r = "hello"; var_dump($a, $r);
"#,
    );
    assert_eq!(out, "string(5) \"hello\"\nstring(5) \"hello\"\n");
}

/// A builtin in-place by-ref argument (sort($a)) followed by a conditional alias rebind
/// onto the mutated array and a post-merge store keeps the component boxable and
/// publishing (review R16 deepseek P1): builtin by-ref storage is compiler-managed and
/// boxable, so sort() takes the boxed cell. The old broader passed_by_ref_locals export
/// (every passed_by_ref, not just rejects_null) desynchronized the lowering filter from
/// the planner — the component was published but excluded from the force-box set, so the
/// post-merge store wrote a box pointer into the raw array cell (measured
/// array(4){0,0,0,0} where PHP prints array(1){9}). The export is now narrowed to
/// rejects-null positions only, matching the planner's component_passed_by_ref predicate.
#[test]
fn test_reference_alias_builtin_byref_then_conditional_rebind_store_reads_php_exact() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function f(bool $flag): void {
  $a = [3, 1, 2];
  sort($a);
  $c = null; $r = &$c;
  if ($flag) { $r = &$a; }
  $r = [9];
  var_dump($a, $c, $r);
}
f($argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        [
            "array(3) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n  [2]=>\n  int(3)\n}\narray(1) {\n  [0]=>\n  int(9)\n}\narray(1) {\n  [0]=>\n  int(9)\n}\n",
            "array(1) {\n  [0]=>\n  int(9)\n}\nNULL\narray(1) {\n  [0]=>\n  int(9)\n}\n",
        ]
    );
}

/// A named method call with a typed by-ref parameter that rejects null carries both
/// passed_by_ref marks (review R18 sub-agent planner P1): disqualify_named_method_arguments
/// previously set only passed_by_ref (via disqualify_call_arguments), never
/// passed_by_ref_rejects_null — unlike the function-call path (declared_by_ref_null_promotion)
/// which classifies each position. The planner's component_passed_by_ref did not fire and the
/// lowering export missed the name, desynchronizing the two sides: the component stayed in the
/// force-box set, the entry hoist boxed the local, and the typed by-ref method callee read the
/// box pointer as the payload (measured segfault exit 139 on both argv paths where PHP and
/// clean main exit 0; control with a plain function m(int &$n) passes, isolating the method
/// path). The fix sets passed_by_ref_rejects_null when any candidate signature has a by-ref
/// non-pointer param whose type rejects null, unwrapping NamedArg/ErrorSuppress like the
/// function path.
#[test]
fn test_reference_alias_named_method_typed_byref_rejects_null_runs_php_exact() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
class C { public function m(int &$n): void { $n = 42; } }
function f(bool $flag): void {
    $x = 1; $z = 2;
    $y =& $x;
    if ($flag) { $y =& $z; }
    $c = new C();
    $c->m($x);
    var_dump($x, $y, $z);
}
f($argc > 1);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        [
            "int(42)\nint(42)\nint(2)\n",
            "int(42)\nint(2)\nint(2)\n",
        ]
    );
}

/// A nullable scalar by-ref parameter (`?int &$n`) expects inline tagged-scalar storage,
/// not boxed Mixed (Greptile PR #2706 issue 1, P1): the old `Promotable` classification
/// treated any null-admitting type as boxed-Mixed-compatible, so a conditional rebind
/// force-boxed the caller's local and the callee read the box pointer as the tagged
/// scalar payload (measured int(4519097048) where PHP prints int(1)). The `Promotable`
/// classification is now reserved for types that genuinely use boxed Mixed storage
/// (`mixed`, standalone `null`); nullable scalars and typed non-scalars are
/// `ByRefRejectsNull` and keep the legacy lowering.
#[test]
fn test_reference_alias_nullable_scalar_byref_call_reads_php_exact() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function inner(?int &$n): ?int { return $n; }
$c = null; $r =& $c; $d = 1;
var_dump(inner($d));
$flag = $argc > 1;
if ($flag) { $r =& $d; }
var_dump($d, $c, $r);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        [
            "int(1)\nint(1)\nNULL\nNULL\n",
            "int(1)\nint(1)\nNULL\nint(1)\n",
        ]
    );
}

/// A named argument to a typed by-ref method parameter must receive both
/// passed_by_ref marks (Greptile PR #2706 R20+P2 review, P1): the old
/// disqualify_named_method_arguments early-returned for any NamedArg/Spread
/// with a blanket disqualify_call_arguments that set passed_by_ref but NOT
/// passed_by_ref_rejects_null. A local used in a conditional rebind could
/// still be force-boxed, and the typed by-ref method callee would read the
/// box pointer as the payload. The fix resolves named arguments to their
/// parameter index by name and applies the same per-argument classification
/// as positional arguments.
#[test]
fn test_reference_alias_named_method_arg_typed_byref_rejects_null_runs_php_exact() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
class K { public function inner(int &$n): int { $n = 42; return $n; } }
$c = null; $r =& $c; $d = 1;
$flag = $argc > 1;
if ($flag) { $r =& $d; }
$o = new K();
var_dump($o->inner(n: $d));
var_dump($d, $c, $r);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        [
            "int(42)\nint(42)\nNULL\nNULL\n",
            "int(42)\nint(42)\nNULL\nint(42)\n",
        ]
    );
}

/// Rebinding a name onto another cell must not damage the values earlier aliases of the
/// abandoned cell still hold (Greptile P1, SHA 3d84dc5ef6: "Rebinding damages earlier alias
/// values"). The whole-frame payload retype this review flagged narrowed the target slot's
/// metadata Str->Int at the rebind, so the pre-rebind `store_local`/"promote_local_ref_cell"
/// lowered against the retyped metadata: measured backend error `local load from PHP type Int
/// as Str` on the head, and a silent string(0) "" miscompile when only the load proof was
/// fixed. The fix records rebinds in an era-sequential binding proof table
/// (`ref_cell_bindings`) instead of retyping whole-frame metadata, so every era keeps the
/// monotonic widening its own lowering reads.
#[test]
fn test_reference_alias_rebind_keeps_earlier_alias_value() {
    let out = compile_and_run(
        r#"<?php
function f(int $p): void { $r = "keep"; $s =& $r; $r =& $p; var_dump($s); }
f(42);
"#,
    );
    assert_eq!(out, "string(4) \"keep\"\n");
}

/// Same rebind damage through a typed-property source: the earlier alias must keep the
/// abandoned cell's string while the rebound name reads the property's int (measured backend
/// error InstId(29) on the retyped head; PHP prints string(4) "keep"/int(9)/int(9)).
#[test]
fn test_reference_alias_rebind_onto_typed_property_keeps_earlier_alias() {
    let out = compile_and_run(
        r#"<?php
class P { public int $v = 9; }
function f(): void { $o = new P(); $r = "keep"; $s =& $r; $r =& $o->v; var_dump($s, $r, $o->v); }
f();
"#,
    );
    assert_eq!(out, "string(4) \"keep\"\nint(9)\nint(9)\n");
}

/// A write through the rebound name after the rebind must land in the NEW cell (the int
/// parameter's) while the earlier alias keeps the abandoned cell's string (clean main
/// SIGSEGVs on this shape; the retyped head printed it correctly only because the whole-frame
/// retype poisoned the earlier era's metadata).
#[test]
fn test_reference_alias_rebind_then_write_lands_in_new_cell() {
    let out = compile_and_run(
        r#"<?php
function f(int $p): void { $r = "keep"; $s =& $r; $r =& $p; $r = 7; var_dump($s, $r, $p); }
f(42);
"#,
    );
    assert_eq!(out, "string(4) \"keep\"\nint(7)\nint(7)\n");
}

/// A write through the EARLIER alias after the rebind must land in the abandoned cell, which
/// the rebind's whole-frame widening re-shaped to a boxed cell: the store must compile the
/// boxed path. Measured string(0) "" on clean main AND on the first era-sequential candidate
/// (the alias's binding proof kept the pre-widening Str payload while the cell had been
/// re-shaped whole-frame); the governing-slot propagation in `set_local_type_impl` widens
/// every binding derived from a re-shaped slot, and PHP prints string(7) "changed".
#[test]
fn test_reference_alias_write_through_old_alias_after_rebind_uses_reshaped_cell() {
    let out = compile_and_run(
        r#"<?php
function f(int $p): void { $r = "keep"; $s =& $r; $r =& $p; $s = "changed"; var_dump($s, $r, $p); }
f(42);
"#,
    );
    assert_eq!(out, "string(7) \"changed\"\nint(42)\nint(42)\n");
}

/// Two successive rebinds move the name across three cells; the first alias must keep the
/// original cell's value and each write domain must stay isolated (measured on the era-
/// sequential candidate: string(1) "a"/int(2)/int(1)/int(2), PHP-exact).
#[test]
fn test_reference_alias_double_rebind_keeps_first_alias_value() {
    let out = compile_and_run(
        r#"<?php
function f(int $p1, int $p2): void { $r = "a"; $s =& $r; $r =& $p1; $r =& $p2; var_dump($s, $r, $p1, $p2); }
f(1, 2);
"#,
    );
    assert_eq!(out, "string(1) \"a\"\nint(2)\nint(1)\nint(2)\n");
}

/// A conditional rebind followed by a write must work on BOTH paths: the not-taken path
/// writes through the original shared cell (both aliases see int(7)), the taken path writes
/// into the parameter's cell (the earlier alias keeps string(4) "keep"). Measured PHP-exact
/// on the era-sequential candidate for both argv shapes.
#[test]
fn test_reference_alias_conditional_rebind_then_write_both_paths() {
    let outputs = compile_and_run_per_argv(
        r#"<?php
function f(int $p): void { $r = "keep"; $s =& $r; if ($GLOBALS['flag']) { $r =& $p; } $r = 7; var_dump($s, $r, $p); }
$GLOBALS['flag'] = $argc > 1;
f(42);
"#,
        &[&[], &["x"]],
    );
    assert_eq!(
        outputs,
        [
            "int(7)\nint(7)\nint(42)\n",
            "string(4) \"keep\"\nint(7)\nint(7)\n",
        ]
    );
}
