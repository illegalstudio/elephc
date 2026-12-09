//! Purpose:
//! Regression tests for mutating array builtins whose by-reference argument is a *place*
//! other than a plain local: an object property, a static property, or a container element.
//! Every one of these used to compile to a silent no-op — the runtime separated a
//! copy-on-write copy that nothing stored back — so the assertions here are the guard against
//! that class of silent wrong answer returning.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is real `LC_ALL=C php` (8.4) output for the same fixture.
//! - The copy-on-write cases are the important ones: PHP separates the array before mutating
//!   it, so an alias taken before the call must still observe the original element order.
//! - `array_unshift` fixtures double as coverage for the payload growth the runtime helper
//!   needs; without it a full array wrote one slot past its allocation.

use crate::support::*;

/// The original silent miscompilation: `usort()` on an instance property left the property
/// untouched with no diagnostic. Verifies the sorted order now reaches the property.
#[test]
fn test_usort_on_instance_property_sorts_in_place() {
    let out = compile_and_run(
        r#"<?php
class B { public $items = [3,1,2]; }
$b = new B();
usort($b->items, fn($x, $y) => $x <=> $y);
echo implode(",", $b->items);
"#,
    );
    assert_eq!(out, "1,2,3");
}

/// The same regression for a string-element array, so the fix is not specific to the
/// integer sort helper.
#[test]
fn test_usort_on_instance_property_sorts_strings_in_place() {
    let out = compile_and_run(
        r#"<?php
class B { public $items = ["pear","apple","fig"]; }
$b = new B();
usort($b->items, fn($x, $y) => strcmp($x, $y));
echo implode(",", $b->items);
"#,
    );
    assert_eq!(out, "apple,fig,pear");
}

/// `sort()` and `rsort()` both mutate an instance property, confirming the rewrite is driven
/// by the by-reference parameter rather than by one builtin's lowering.
#[test]
fn test_sort_and_rsort_on_instance_property() {
    let out = compile_and_run(
        r#"<?php
class B { public $items = [3,1,2]; }
$b = new B();
sort($b->items);
echo implode(",", $b->items), "|";
rsort($b->items);
echo implode(",", $b->items);
"#,
    );
    assert_eq!(out, "1,2,3|3,2,1");
}

/// A hash handed to a `mixed` by-reference parameter comes back as a packed list when the
/// callee reassigns it one -- the gradual `sort()` does exactly that -- and the caller's hash
/// storage must receive a hash. The payload used to be stored as it was, so the next hash walk
/// read an indexed array as a hash: `rsort()` after `sort()` faulted (SIGBUS) on a string-keyed
/// local and on an untyped property alike.
#[test]
fn test_hash_passed_to_mixed_ref_parameter_is_written_back_as_a_hash() {
    let out = compile_and_run(
        r#"<?php
function relist(mixed &$x): void { $x = array_values($x); }
$m = ['x' => 3, 'y' => 'b', 'z' => 1.5];
sort($m);
echo implode(",", $m), "|";
rsort($m);
echo implode(",", $m), "\n";
class B { public $items = ['b' => 2, 'a' => 1]; }
$b = new B();
sort($b->items);
rsort($b->items);
echo implode(",", $b->items), "\n";
$h = ['k' => 1, 'j' => 2];
relist($h);
relist($h);
var_dump($h);
"#,
    );
    assert_eq!(
        out,
        "1.5,3,b|b,3,1.5\n2,1\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n"
    );
}

/// The whole structural-mutator family on one instance property: push, pop, shift, unshift,
/// and splice each have to observe and update the same property storage in sequence.
#[test]
fn test_structural_mutators_on_instance_property() {
    let out = compile_and_run(
        r#"<?php
class B { public $items = [3,1,2]; }
$b = new B();
array_push($b->items, 9);
echo implode(",", $b->items), "|";
echo array_pop($b->items), "|";
echo array_shift($b->items), "|";
array_unshift($b->items, 7);
echo implode(",", $b->items), "|";
array_splice($b->items, 1, 1);
echo implode(",", $b->items);
"#,
    );
    assert_eq!(out, "3,1,2,9|9|3|7,1,2|7,2");
}

/// A static property receiver: `sort()` mutated it only while it was unaliased, and
/// `array_push()`/`usort()` on it were silent no-ops once a copy existed.
#[test]
fn test_sort_family_on_static_property() {
    let out = compile_and_run(
        r#"<?php
class B { public static $items = [3,1,2]; }
sort(B::$items);
echo implode(",", B::$items), "|";
array_push(B::$items, 0);
usort(B::$items, fn($x, $y) => $y <=> $x);
echo implode(",", B::$items);
"#,
    );
    assert_eq!(out, "1,2,3|3,2,1,0");
}

/// A hash element holding a nested array: `sort($m["k"])` used to sort a discarded copy.
#[test]
fn test_sort_on_string_keyed_array_element() {
    let out = compile_and_run(
        r#"<?php
$m = ["k" => [3,1,2], "j" => [5,4]];
sort($m["k"]);
rsort($m["j"]);
echo implode(",", $m["k"]), "|", implode(",", $m["j"]);
"#,
    );
    assert_eq!(out, "1,2,3|5,4");
}

/// An indexed element holding a nested array. This shape previously failed EIR validation
/// because the element-address by-reference path only models scalar element cells.
#[test]
fn test_sort_on_indexed_array_element() {
    let out = compile_and_run(
        r#"<?php
$a = [[3,1,2],[9,8]];
usort($a[0], fn($x, $y) => $x <=> $y);
array_push($a[1], 7);
echo implode(",", $a[0]), "|", implode(",", $a[1]);
"#,
    );
    assert_eq!(out, "1,2,3|9,8,7");
}

/// Copy-on-write on a property receiver: PHP separates the array before sorting, so the
/// alias taken before the call keeps the original element order.
#[test]
fn test_sort_on_instance_property_respects_copy_on_write() {
    let out = compile_and_run(
        r#"<?php
class B { public $items = [3,1,2]; }
$b = new B();
$copy = $b->items;
usort($b->items, fn($x, $y) => $x <=> $y);
echo implode(",", $b->items), "|", implode(",", $copy);
"#,
    );
    assert_eq!(out, "1,2,3|3,1,2");
}

/// Copy-on-write on a static-property receiver. A static-property load carries no reference
/// of its own, so an implementation that moved the borrowed pointer into a temporary would
/// free the array the alias still holds when the write-back released the previous occupant.
#[test]
fn test_sort_on_static_property_respects_copy_on_write() {
    let out = compile_and_run(
        r#"<?php
class B { public static $items = [3,1,2]; }
$copy = B::$items;
sort(B::$items);
echo implode(",", B::$items), "|", implode(",", $copy);
"#,
    );
    assert_eq!(out, "1,2,3|3,1,2");
}

/// Copy-on-write on a container-element receiver.
#[test]
fn test_sort_on_array_element_respects_copy_on_write() {
    let out = compile_and_run(
        r#"<?php
$m = ["k" => [3,1,2]];
$copy = $m["k"];
sort($m["k"]);
echo implode(",", $m["k"]), "|", implode(",", $copy);
"#,
    );
    assert_eq!(out, "1,2,3|3,1,2");
}

/// A `$this->prop` receiver inside a method body.
#[test]
fn test_usort_on_this_property_inside_method() {
    let out = compile_and_run(
        r#"<?php
class B {
    public $items = [3,1,2];
    public function sortItems(): void { usort($this->items, fn($x, $y) => $x <=> $y); }
}
$b = new B();
$b->sortItems();
echo implode(",", $b->items);
"#,
    );
    assert_eq!(out, "1,2,3");
}

/// A sort through an untyped (Mixed) middle link of a property chain writes the sorted array
/// back to a declared `array` property, instead of sorting a copy and dropping it.
#[test]
fn test_sort_through_mixed_link_of_typed_property_chain() {
    let out = compile_and_run(
        r#"<?php
class TypedSortInner { public array $items = [3, 1, 2]; }
class TypedSortOuter { public $inner; public function __construct() { $this->inner = new TypedSortInner(); } }
$o = new TypedSortOuter();
sort($o->inner->items);
echo implode(",", $o->inner->items), "|";
rsort($o->inner->items);
echo implode(",", $o->inner->items);
"#,
    );
    assert_eq!(out, "1,2,3|3,2,1");
}

/// A top-level variable that a function declares `global` lives in program-global storage, and
/// a by-reference `mixed` parameter receives that storage, not a copy: `sort()` (lowered through
/// a by-reference prelude helper) and a user function both write through.
#[test]
fn test_by_ref_mixed_argument_writes_through_global_storage() {
    let out = compile_and_run(
        r#"<?php
function append_nine(mixed &$x): void { $x[] = 9; }
$reader = function () { global $a; return $a; };
$a = [3, 1, 2];
sort($a);
echo implode(",", $a), "|";
append_nine($a);
echo implode(",", $reader()), "|", (int) in_array(9, $a);
"#,
    );
    assert_eq!(out, "1,2,3|1,2,3,9|1");
}

/// A two-link property chain (`$outer->inner->items`), so the receiver resolution walks more
/// than one property hop before it finds the array storage.
#[test]
fn test_sort_on_nested_property_chain() {
    let out = compile_and_run(
        r#"<?php
class Inner { public $items = [3,1,2]; }
class Outer { public $inner; public function __construct() { $this->inner = new Inner(); } }
$o = new Outer();
sort($o->inner->items);
echo implode(",", $o->inner->items);
"#,
    );
    assert_eq!(out, "1,2,3");
}

/// The element index of a by-reference place is evaluated exactly once, even though the place
/// is read before the call and written after it.
#[test]
fn test_by_ref_element_index_is_evaluated_once() {
    let out = compile_and_run(
        r#"<?php
$m = [[3,1,2],[5,4]];
$calls = 0;
function pick(&$calls) { $calls = $calls + 1; return 0; }
sort($m[pick($calls)]);
echo implode(",", $m[0]), "|", $calls;
"#,
    );
    assert_eq!(out, "1,2,3|1");
}

/// A by-reference place passed as a *named* argument binds to the same parameter and takes the
/// same rewrite, including when the named arguments are written out of parameter order.
#[test]
fn test_named_by_ref_argument_on_property_mutates_property() {
    let out = compile_and_run(
        r#"<?php
class B { public $items = [3,1,2]; }
$b = new B();
$copy = $b->items;
sort(array: $b->items);
echo implode(",", $b->items), "|", implode(",", $copy), "|";
$c = new B();
usort(callback: fn($x, $y) => $y <=> $x, array: $c->items);
echo implode(",", $c->items);
"#,
    );
    assert_eq!(out, "1,2,3|3,1,2|3,2,1");
}

/// `shuffle()` on a property permutes the property's own storage. The permutation is random,
/// so the assertion checks the multiset and length rather than an order.
#[test]
fn test_shuffle_on_instance_property_permutes_property_storage() {
    let out = compile_and_run(
        r#"<?php
class B { public $items = [5,3,1,4,2]; }
$b = new B();
shuffle($b->items);
$c = $b->items;
sort($c);
echo implode(",", $c), "|", count($b->items);
"#,
    );
    assert_eq!(out, "1,2,3,4,5|5");
}

/// `array_unshift()` on a full array must grow the payload before shifting. Without the
/// growth it wrote one element past the allocation and left `length > capacity`, so the next
/// copy-on-write split produced an over-long copy whose tail read adjacent heap header words.
#[test]
fn test_array_unshift_grows_before_prepending() {
    let out = compile_and_run(
        r#"<?php
$p = [1,2,3,0];
array_unshift($p, 7);
$q = $p;
rsort($q);
echo implode(",", $q), "|", implode(",", $p);
"#,
    );
    assert_eq!(out, "7,3,2,1,0|7,1,2,3,0");
}

/// Verifies the by-reference REFUSAL guard still accepts every place that has storage.
///
/// A builtin reaches its by-reference argument through the storage itself, so every form
/// below compiles and runs — and all of them would have stopped compiling had the guard that
/// refuses `array_push([1], 2)` reused the USER-function predicate. That one accepts only
/// variables and array elements, because a user call writes its result back to a local SLOT
/// and a property has none. The property and static-property cases are what pin the two
/// predicates apart; the refusals themselves live in the error tests.
#[test]
fn test_by_ref_builtin_parameter_accepts_every_place_with_storage() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public array $items = [3, 1];
    public static array $shared = [2];
    public function push(): void { array_push($this->items, 9); }
}
$b = new Box();
$b->push();
array_push(Box::$shared, 7);
$local = [1];
array_push($local, 4);
$nested = [[1]];
array_push($nested[0], 5);
echo count($b->items), count(Box::$shared), count($local), count($nested[0]);
"#,
    );
    assert_eq!(out, "3222");
}

/// The same growth requirement reached through a property receiver.
#[test]
fn test_array_unshift_on_instance_property_grows_before_prepending() {
    let out = compile_and_run(
        r#"<?php
class B { public $items = [1,2,3,0]; }
$b = new B();
array_unshift($b->items, 7);
rsort($b->items);
echo implode(",", $b->items);
"#,
    );
    assert_eq!(out, "7,3,2,1,0");
}

/// Verifies a gradual by-reference local receiver is normalized and mutated.
#[test]
fn test_array_unshift_mutates_mixed_receiver_places() {
    let out = compile_and_run(
        r#"<?php
function prepend(mixed &$values): int {
    return array_unshift($values, 'first', 'second');
}
$local = ['tail'];
echo prepend($local), ':', implode(',', $local);
"#,
    );
    assert_eq!(out, "3:first,second,tail");
}

/// Verifies a gradual receiver backed by associative storage preserves string keys and
/// renumbers existing integer keys after prepending.
#[test]
fn test_array_unshift_mutates_mixed_assoc_receiver() {
    let out = compile_and_run(
        r#"<?php
function prependAssoc(mixed &$values): int {
    return array_unshift($values, 'first');
}
$local = ['name' => 'tail', 2 => 'two'];
echo prependAssoc($local), ':';
foreach ($local as $key => $value) {
    echo $key, '=', $value, ';';
}
"#,
    );
    assert_eq!(out, "3:0=first;name=tail;1=two;");
}

/// Verifies an array-valued element reached through a declared property is adapted through a
/// writable temporary and published back after a by-reference mutation.
#[test]
fn test_array_unshift_mutates_gradual_property_element_place() {
    let out = compile_and_run(
        r#"<?php
class GroupBox {
    public array $groups = [];
}

function prependGroup(GroupBox $box, string $name): int {
    return array_unshift($box->groups[$name], 'first');
}

$box = new GroupBox();
$box->groups['main'] = ['tail'];
echo prependGroup($box, 'main'), ':', implode(',', $box->groups['main']);
"#,
    );
    assert_eq!(out, "2:first,tail");
}

/// Verifies a variadic spread after a by-reference property does not suppress place write-back.
#[test]
fn test_array_unshift_property_with_variadic_spread() {
    let out = compile_and_run(
        r#"<?php
class SpreadArrayBox {
    public array $values = ['tail'];
}
function prependSpread(SpreadArrayBox $box, array $extra): int {
    return array_unshift($box->values, 'first', ...$extra);
}
$box = new SpreadArrayBox();
echo prependSpread($box, ['second', 'third']), ':', implode(',', $box->values);
"#,
    );
    assert_eq!(out, "4:first,second,third,tail");
}

/// `[&$value]` stores a hash entry that aliases the variable's storage in both directions.
#[test]
fn test_array_literal_reference_aliases_variable() {
    let output = compile_and_run_capture(
        r#"<?php
$value = [1, 2];
$refs = [&$value];
$refs[0] = 9;
var_dump($value, $refs);
$value = [3];
echo $refs[0][0];
"#,
    );
    assert_eq!(
        output.stdout,
        "int(9)\narray(1) {\n  [0]=>\n  &int(9)\n}\n3"
    );
}

/// A keyed reference element aliases the source variable as well.
#[test]
fn test_keyed_array_literal_reference_aliases_variable() {
    let out = compile_and_run(
        r#"<?php
$value = "x";
$refs = ["k" => &$value];
echo $refs["k"];
$refs["k"] = "y";
echo $value;
"#,
    );
    assert_eq!(out, "xy");
}

/// Rebinding an element that already holds a reference detaches the old cell instead of
/// writing through it, so the variable it used to alias keeps its value.
#[test]
fn test_array_element_reference_rebinding_detaches_the_old_cell() {
    let out = compile_and_run(
        r#"<?php
$x = 1;
$y = 2;
$a = [&$y];
$a[0] = &$x;
echo $x, "|", $y, "|", $a[0], "\n";
$x = 3;
echo $x, "|", $y, "|", $a[0], "\n";
"#,
    );
    assert_eq!(out, "1|2|1
3|2|3
");
}

/// A first reference write into an undefined array publishes the auto-vivified hash, and the
/// returned array keeps the reference cell that write created.
#[test]
fn test_first_array_element_reference_write_publishes_the_array() {
    let out = compile_and_run(
        r#"<?php
function build(mixed $x): array { $a["k"] = &$x; $x = 2; return $a; }
$v = 1;
$a = build($v);
echo $a["k"], "|", $v, "|", implode(",", array_keys($a)), "\n";
"#,
    );
    assert_eq!(out, "2|1|k\n");
}

/// Rebinding a packed array's element promotes the container to hash storage without moving
/// the element's insertion position.
#[test]
fn test_packed_array_element_reference_rebinding_preserves_key_order() {
    let out = compile_and_run(
        r#"<?php
$x = 1;
$y = 2;
$a = [10, 20];
$a[0] = &$y;
$a[0] = &$x;
echo $x, "|", $y, "|", $a[0], "|", implode(",", array_keys($a)), "\n";
"#,
    );
    assert_eq!(out, "1|2|1|0,1\n");
}

/// Binding an element to a variable that already owns a reference cell reuses that cell, so
/// every earlier member of the set observes later writes.
#[test]
fn test_array_element_reference_binding_reuses_the_source_cell() {
    let out = compile_and_run(
        r#"<?php
$x = 1;
$a = [&$x];
$b = ["k" => 0];
$b["k"] = &$x;
$x = 2;
echo $a[0], "|", $b["k"], "\n";
"#,
    );
    assert_eq!(out, "2|2\n");
}

/// Repeating `&$value` in later literals reuses the variable's existing cell, so every
/// earlier element observes the later write instead of keeping a stale copy.
#[test]
fn test_repeated_array_literal_references_share_one_cell() {
    let out = compile_and_run(
        r#"<?php
$value = 1;
$a = [&$value];
$b = [&$value];
$c = ["k" => &$value];
$value = 2;
echo $a[0], $b[0], $c["k"], $value;
"#,
    );
    assert_eq!(out, "2222");
}

/// The legacy `array(&$value)` spelling takes the same reference path.
#[test]
fn test_legacy_array_literal_reference_aliases_variable() {
    let out = compile_and_run(
        r#"<?php
$value = 1;
$refs = array(&$value);
$refs[0] = 2;
echo $value;
"#,
    );
    assert_eq!(out, "2");
}

/// A reference literal is still a list: the boxed reference cells use sequential keys.
#[test]
fn test_reference_array_literal_is_a_list() {
    let out = compile_and_run(
        r#"<?php
$value = 1;
$refs = [&$value];
echo array_is_list($refs) ? "list" : "map", "|";
$value = 2;
echo $refs[0];
"#,
    );
    assert_eq!(out, "list|2");
}

/// `$array[$key] = &$value` aliases both the slot and the source variable.
#[test]
fn test_array_element_reference_assignment_aliases_variable() {
    let out = compile_and_run(
        r#"<?php
$value = "1";
$data = ["a" => 1, "b" => 2];
$data["a"] = &$value;
$data["a"] = "5";
echo $value, "|";
$value = "7";
echo $data["a"], "|", implode(",", array_keys($data));
"#,
    );
    assert_eq!(out, "5|7|a,b");
}

/// A typed by-reference parameter bound into an int-keyed hash leaves every value readable.
///
/// Joining the entry's cell boxes the hash's values, so the local reads as a `mixed` hash.
/// With its old `int` value type, `array_values()` and a copied array printed cell pointers.
#[test]
fn test_typed_reference_parameter_bound_into_an_int_hash_keeps_values() {
    let out = compile_and_run(
        r#"<?php
function poke(int &$src) {
    $a = [1 => 10, 2 => 20, 0 => 30];
    $a[0] =& $src;
    echo implode(",", array_values($a)), "|";
    $b = $a;
    echo implode(",", $b), "|", json_encode($a), "|", array_sum($a);
}
$y = 4;
poke($y);
"#,
    );
    assert_eq!(out, r#"10,20,4|10,20,4|{"1":10,"2":20,"0":4}|34"#);
}

/// An int-keyed hash holding a reference entry unpacks its values into a variadic.
///
/// Lowering boxes the hash's values once an entry is bound by reference, while its checked
/// value type stays `int`. An untyped variadic therefore collects `mixed` values, and a later
/// call keeps the boxed `iterable` tail, instead of slicing boxed cells as integers.
#[test]
fn test_int_hash_with_a_reference_entry_unpacks_into_a_variadic() {
    let out = compile_and_run(
        r#"<?php
function listed(...$values) { $s = ""; foreach ($values as $v) { $s .= $v . ","; } return $s; }
function typed(int ...$values) { $s = ""; foreach ($values as $v) { $s .= $v . ","; } return $s; }
function split(int $p, int ...$rest) { $s = $p . ":"; foreach ($rest as $v) { $s .= $v . ","; } return $s; }
function poke(int &$src) {
    $a = [2 => 30, 0 => 10, 1 => 20];
    $a[0] =& $src;
    echo listed(...$a), "|";
}
$x = 5;
$b = [2 => 30, 0 => 10, 1 => 20];
$b[0] =& $x;
echo listed(...$b), "|", typed(...$b), "|", split(...$b), "|";
$y = 4;
poke($y);
"#,
    );
    assert_eq!(out, "30,5,20,|30,5,20,|30:5,20,|30,4,20,|");
}

/// A hash with a reference entry unpacks its values through a copy, an alias, a capture, or a
/// literal.
///
/// Each name holds boxed entries the checker still types `int`, so a spread into `int ...`
/// converts every entry by its runtime tag instead of reading the boxed cell as an integer.
#[test]
fn test_reference_entry_hash_unpacks_through_copies_aliases_and_closures() {
    let out = compile_and_run(
        r#"<?php
function typed(int ...$values) { $s = ""; foreach ($values as $v) { $s .= $v . ","; } return $s; }
function listed(...$values) { $s = ""; foreach ($values as $v) { $s .= $v . ","; } return $s; }
$x = 5;
$b = [2 => 30, 0 => 10, 1 => 20];
$b[0] =& $x;
$c = $b;
echo typed(...$c), "|", listed(...$c), "|";
$d = [2 => 30, 0 => 10, 1 => 20];
$e =& $d;
$e[0] =& $x;
echo typed(...$d), "|", typed(...$e), "|";
$byValue = function () use ($b) { return typed(...$b); };
$byRef = function () use (&$b) { return typed(...$b); };
$arrow = fn() => typed(...$b);
echo $byValue(), "|", $byRef(), "|", $arrow(), "|";
$lit = [2 => 30, 0 => &$x, 1 => 20];
echo listed(...$lit), "|", typed(...$lit);
"#,
    );
    assert_eq!(
        out,
        "30,5,20,|30,5,20,|30,5,20,|30,5,20,|30,5,20,|30,5,20,|30,5,20,|30,5,20,|30,5,20,"
    );
}

/// A returned hash with a reference entry unpacks its values and keeps the caller's reference.
///
/// The return keeps the function's checked `int` values while its entries are boxed cells, so
/// a spread of the call or of the local it is stored in converts each entry by its tag.
#[test]
fn test_returned_reference_entry_hash_unpacks_into_a_typed_variadic() {
    let out = compile_and_run(
        r#"<?php
function typed(int ...$values) { $s = ""; foreach ($values as $v) { $s .= $v . ","; } return $s; }
function bound() { $x = 5; $b = [2 => 30, 0 => 10, 1 => 20]; $b[0] =& $x; return $b; }
function declared(): array<int, int> {
    $x = 5;
    $b = [2 => 30, 0 => 10, 1 => 20];
    $b[0] =& $x;
    return $b;
}
function attach(&$y) { $b = [0 => 10, 1 => 20]; $b[0] =& $y; return $b; }
function split(int $p, int ...$rest): string { return $p . ":" . implode(",", $rest); }
echo typed(...bound()), "|", split(...bound()), "|";
$r = bound();
echo typed(...$r), "|", $r[0], ",", $r[2], "|", typed(...declared()), "|";
$y = 5;
$a = attach($y);
$a[0] = 7;
echo $y;
"#,
    );
    assert_eq!(out, "30,5,20,|30:5,20|30,5,20,|5,30|30,5,20,|7");
}

/// A values copy converts boxed entries into every scalar variadic type.
///
/// Strings are persisted and floats, bools, and ints are cast from the boxed cell a reference
/// bind leaves behind, including a value rewritten through the reference. A sorted mixed list,
/// whose values the checker does not prove to be `int`, keeps the boxed `iterable` tail.
#[test]
fn test_hash_values_copy_converts_boxed_entries_to_each_scalar() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function typed(int ...$values) { $s = ""; foreach ($values as $v) { $s .= $v . ","; } return $s; }
function strs(string ...$v) { return implode("-", $v); }
function flo(float ...$v) { return implode("-", $v); }
function bo(bool ...$v) { $s = ""; foreach ($v as $b) { $s .= $b ? "T" : "F"; } return $s; }
$x = "z"; $s = [2 => "c", 0 => "a", 1 => "b"]; $s[0] =& $x; $sc = $s; echo strs(...$sc), "|";
$f = 2.5; $g = [1 => 1.5, 0 => 0.5]; $g[0] =& $f; $gc = $g; echo flo(...$gc), "|";
$t = true; $h = [1 => true, 0 => true]; $h[0] =& $t; $t = false; $hc = $h; echo bo(...$hc), "|";
$m = [2 => "7", 0 => 3, 1 => 4]; asort($m); echo typed(...$m), "|";
for ($i = 0; $i < 3; $i++) { $y = $i; $q = [1 => 9, 0 => 8]; $q[0] =& $y; $qc = $q; echo typed(...$qc); }
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "c-z-b|1.5-2.5|TF|3,4,7,|9,0,9,1,9,2,");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A by-reference capture unpacks the values it holds, not the type it had when checked.
///
/// The closure is checked once, with the capture typed `array<int, int>`, and a loop then
/// stores strings into it. Its spread keeps the boxed variadic tail and boxes each entry by its
/// runtime tag, so the strings arrive intact. A sorted list captured by reference still
/// unpacks in iteration order, into a variadic and into a required parameter.
#[test]
fn test_by_reference_capture_unpacks_the_values_it_holds() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function listed(...$values) { foreach ($values as $v) { echo var_export($v, true), ","; } echo "|"; }
function typed(int ...$values) { foreach ($values as $v) { echo $v, ","; } echo "|"; }
function split(int $p, int ...$rest) { echo $p, ":"; foreach ($rest as $v) { echo $v, ","; } echo "|"; }
$a = [0 => 10, 1 => 20];
$f = function () use (&$a) { listed(...$a); };
for ($i = 0; $i < 2; $i++) {
    $f();
    $a = [0 => "ab", 1 => "cd"];
}
$i = 0;
while ($i < 2) { $f(); $a = [1 => "x", 0 => "y"]; $i++; }
$s = [30, 10, 20];
asort($s);
$g = function () use (&$s) { typed(...$s); split(...$s); };
$g();
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "10,20,|'ab','cd',|'ab','cd',|'x','y',|10,20,30,|10:20,30,|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Binding an entry by reference keeps the hash's declared element type at a typed return.
///
/// The checked value type stays the source's, so a return declared `array<int, int>` still
/// accepts the hash, whether the bind ran or was skipped.
#[test]
fn test_reference_entry_keeps_a_declared_hash_return() {
    let out = compile_and_run(
        r#"<?php
function bound(): array<int, int> {
    $x = 5;
    $b = [0 => 10, 1 => 20];
    $b[0] =& $x;
    return $b;
}
function maybe(bool $c): array<int, int> {
    $x = 5;
    $b = [0 => 10, 1 => 20];
    if ($c) { $b[0] =& $x; }
    return $b;
}
$r = bound();
echo $r[0], ",", $r[1], "|";
echo maybe(false)[0], ",", maybe(false)[1], "|", maybe(true)[0];
"#,
    );
    assert_eq!(out, "5,20|10,20|5");
}

/// A list element bound to a scalar reference encodes, copies and serializes like php's (it used
/// to read the reference marker as a box).
#[test]
fn test_list_element_bound_to_scalar_references_encodes_and_copies() {
    let out = compile_and_run(
        r#"<?php
$int = 5;
$l = [1, 2, 3];
$l[1] =& $int;
$m = $l;
$int = 7;
echo json_encode($m), json_encode($l), "\n";
$h = ['k' => 1, 'j' => 2];
$h['j'] =& $int;
echo json_encode($h), "\n";
$s = "str";
$l[0] =& $s;
$f = 1.5;
$l[2] =& $f;
echo json_encode($l), "\n";
echo serialize($l), "\n";
echo implode(",", $l), "\n";
"#,
    );
    assert_eq!(
        out,
        "[1,7,3][1,7,3]\n{\"k\":1,\"j\":7}\n[\"str\",7,1.5]\na:3:{i:0;s:3:\"str\";i:1;i:7;i:2;d:1.5;}\nstr,7,1.5\n"
    );
}

/// `var_dump` prints PHP's `&` only while the reference cell has another owner.
#[test]
fn test_var_dump_marks_shared_references_only() {
    let output = compile_and_run_capture(
        r#"<?php
$value = 1;
$refs = [&$value];
var_dump($refs);
unset($value);
var_dump($refs);
"#,
    );
    assert_eq!(
        output.stdout,
        "array(1) {\n  [0]=>\n  &int(1)\n}\narray(1) {\n  [0]=>\n  int(1)\n}\n"
    );
}

/// A typed array or scalar property bound to a by-reference parameter the callee KEEPS shares the
/// property's own cell: a temporary written back after the call let the callee's later writes
/// miss the property (constructor, method and static-slot forms; php 8.5 output).
#[test]
fn test_typed_property_bound_to_a_kept_reference_parameter_shares_its_cell() {
    let out = compile_and_run(
        r#"<?php
class H1 { private array $d; public function __construct(array &$p) { $this->d = &$p; } public function push($v) { $this->d[] = $v; } }
class H2 { public function __construct(private array &$d) {} public function push($v) { $this->d[] = $v; } }
class HI { private int $n; public function __construct(int &$p) { $this->n = &$p; } public function inc() { $this->n++; } }
class Meth { private array $ref; public function keep(array &$p) { $this->ref = &$p; } public function push($v) { $this->ref[] = $v; } }
function keepStatic(array &$p, $v = null) { static $keep; if ($v === null) { $keep = &$p; } else { $keep[] = $v; } }
class O { public array $items = [1]; public array $other = [7]; public int $n = 5; }
$o = new O; $h = new H1($o->items); $h->push(2); echo json_encode($o->items), "\n";
$o = new O; $h = new H2($o->other); $h->push(3); echo json_encode($o->other), "\n";
$o = new O; $i = new HI($o->n); $i->inc(); $i->inc(); echo $o->n, "\n";
$o = new O; $m = new Meth; $m->keep($o->items); $m->push(4); echo json_encode($o->items), "\n";
$o = new O; keepStatic($o->other); keepStatic($o->other, 5); echo json_encode($o->other), "\n";
function plain(array &$a) { $a[] = 9; }
$o = new O; plain($o->items); echo json_encode($o->items), "\n";
"#,
    );
    assert_eq!(out, "[1,2]\n[7,3]\n7\n[1,4]\n[7]\n[1,9]\n");
}
