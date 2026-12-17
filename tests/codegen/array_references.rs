//! Purpose:
//! Regression tests for PHP references stored in array elements: write-through, copy sharing and
//! unwrapping, traversal, rebinding, elements bound as reference sources, literal references, and
//! the by-reference `foreach` that shares its elements.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output is `php -n` 8.5's own output for the same fixture.
//! - An element that is a reference holds a marker box `{13, cell, 7}` over a refcounted cell; the
//!   heap is asserted clean wherever the fixture leaves nothing behind.

use crate::support::*;

/// An undeclared (dynamic) stdClass property passed by reference: `inc($p->n)` printed 0 because
/// the staged `$p->n ?? null` read folded to null (the class declares no `n`), `gather($p->n)` of a
/// by-reference variadic never wrote back, and `array_multisort()` over two dynamic properties took
/// the native sorter that has no slot for them. `php -n` prints the text asserted here.
#[test]
fn test_by_reference_passing_of_dynamic_stdclass_properties() {
    let out = compile_and_run(
        r#"<?php
function inc(&$x) { $x = $x * 2; }
function gather(&...$refs) { foreach ($refs as &$r) { $r = $r * 2; } }
$p = new stdClass; $p->n = 4;
echo $p->n ?? "d", "\n";
inc($p->n);
echo $p->n, "\n";
gather($p->n);
echo $p->n, "\n";
$o = new stdClass; $o->a = [3, 1]; $o->b = ["y", "x"];
sort($o->a);
array_multisort($o->b, $o->a);
echo json_encode($o), "\n";
"#,
    );
    assert_eq!(out, "4\n8\n16\n{\"a\":[3,1],\"b\":[\"x\",\"y\"]}\n");
}

/// A plain write to an element that is a reference changes the referenced variable, and the
/// variable's writes show in the element. The array used to be cast back to `int` elements, so 
/// the reference was never stored.
#[test]
fn test_an_indexed_element_bound_to_a_local_is_written_through() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $x = 1; $a = [0, 0]; $a[1] = &$x; $a[1] = 2; echo $x, "\n"; $x = 3; echo $a[1], "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"2
3
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Binding each by-reference `foreach` element into another array read a null cell: the loop
/// rebinds its variable every iteration and clears the hidden owner slot, which the entry bind read.
/// `php -n` prints `{"a":9,"b":2} {"a":1,"b":2}` for the hash and `1,20,3 1,20,3` for the list,
/// where a write through the collected references reaches the iterated list (the function's by-value
/// copy of the hash stays unchanged).
#[test]
fn test_foreach_by_reference_elements_bound_into_another_array() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function collect(array $input) {
    $refs = [];
    foreach ($input as $key => &$item) { $refs[$key] = &$item; }
    return $refs;
}
$data = ["a" => 1, "b" => 2];
$r = collect($data);
$r["a"] = 9;
echo json_encode($r), " ", json_encode($data), "\n";
$list = [1, 2, 3];
$z = [];
foreach ($list as $i => &$it) { $z[$i] = &$it; }
unset($it);
$z[1] = 20;
echo implode(",", $z), " ", implode(",", $list), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "{\"a\":9,\"b\":2} {\"a\":1,\"b\":2}\n1,20,3 1,20,3\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same through a hash of strings: the write used to replace the reference with the plain
/// value.
#[test]
fn test_a_hash_element_bound_to_a_string_is_written_through() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $x = "a"; $a = ["k" => "z"]; $a["k"] = &$x; $a["k"] = "b"; echo $x, "\n"; $x = "c"; echo $a["k"], "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"b
c
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A write under a key only known at run time reaches the referenced variable too.
#[test]
fn test_a_runtime_keyed_write_goes_through_a_reference_element() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $x = 1; $a = ["p" => 0]; $a["p"] = &$x; foreach (["p"] as $k) { $a[$k] = 5; } echo $x, "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"5
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// `$a["k"][] = 2` appends to the array the element references.
#[test]
fn test_a_nested_write_goes_through_a_reference_element() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $x = [1]; $a = []; $a["k"] = &$x; $a["k"][] = 2; echo count($x), "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"2
"#
    );
}

/// Repeated appends and a doubly nested append through a string-keyed reference element reach
/// the referenced variable and leave the heap clean (php -n: `41|[[1,2]]`).
#[test]
fn test_repeated_nested_appends_through_a_string_keyed_reference_element() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() {
    $x = [1]; $a = []; $a["k"] = &$x;
    for ($i = 0; $i < 40; $i++) { $a["k"][] = $i; }
    echo count($x), "|";
    $y = [[1]]; $b = []; $b["k"] = &$y; $b["k"][0][] = 2;
    echo json_encode($y), "\n";
}
f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "41|[[1,2]]\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Copying an array keeps a reference element shared between both copies, as PHP does.
#[test]
fn test_a_copy_shares_the_reference() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $x = 1; $a = [0]; $a[0] = &$x; $b = $a; $x = 9; echo $b[0], "\n"; $b[0] = 8; echo $x, "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"9
8
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// DeepClone detects a reference by writing through a copy and reading the original back.
#[test]
fn test_the_copy_detection_trick_sees_a_shared_reference() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $x = 1; $v = ["a" => 5]; $v["r"] = &$x; $refs = $v; $s = new stdClass; foreach ($v as $k => $_) { $refs[$k] = $s; echo $k, ":", $v[$k] === $s ? "ref" : "val", "\n"; } } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"a:val
r:ref
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A reference whose only holder is the array is copied by VALUE (`zend_array_dup`), so a write 
/// to the copy leaves the original alone.
#[test]
fn test_a_copy_unwraps_a_reference_nobody_else_holds() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $a = [1]; $x = &$a[0]; unset($x); $b = $a; $b[0] = 2; echo $a[0], "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"1
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// implode, json_encode, print_r, var_dump, foreach, in_array and array_values all see the value, 
/// never the internal marker (they printed empty strings and NULL).
#[test]
fn test_traversals_read_the_referenced_value_of_a_list() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $x = "r"; $a = ["p"]; $a[1] = &$x; echo implode(",", $a), " ", json_encode($a), "\n"; print_r($a); var_dump($a); foreach ($a as $v) { echo $v; } echo "\n", in_array("r", $a) ? "y" : "n", " ", count($a), " ", array_values($a)[1], "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"p,r ["p","r"]
Array
(
    [0] => p
    [1] => r
)
array(2) {
  [0]=>
  string(1) "p"
  [1]=>
  &string(1) "r"
}
pr
y 2 r
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same for a hash.
#[test]
fn test_traversals_read_the_referenced_value_of_a_hash() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $x = "r"; $a = ["p" => "q"]; $a["s"] = &$x; echo implode(",", $a), " ", json_encode($a), "\n"; print_r($a); foreach ($a as $k => $v) { echo $k, $v; } echo "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"q,r {"p":"q","s":"r"}
Array
(
    [p] => q
    [s] => r
)
pqsr
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// `$a[0] = &$y` after `$a[0] = &$x` rebinds the element; the next write reaches `$y` only.
#[test]
fn test_rebinding_an_element_moves_it_to_the_new_variable() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $x = 1; $y = 2; $a = [0]; $a[0] = &$x; $a[0] = &$y; $a[0] = 7; echo $x, $y, "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"17
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// `unset($a[0])` drops the element's share only; a later write to the key creates a new element.
#[test]
fn test_unsetting_a_reference_element_frees_the_variable() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $x = 1; $a = [0]; $a[0] = &$x; unset($a[0]); $a[0] = 5; echo $x, "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"1
"#
    );
}

/// `$r = &$a[0]` makes the element itself the reference: growing the array no longer strands `$r` 
/// on the old storage, and a copy of the array shares it.
#[test]
fn test_a_local_bound_to_an_element_survives_growth_and_copies() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $a = [1, 2]; $r = &$a[0]; $r = 10; for ($i = 0; $i < 40; $i++) { $a[] = $i; } $r = 11; $b = $a; $r = 12; echo $a[0], " ", $b[0], " ", count($a), "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"12 12 42
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The bound local owns a share of the reference, so it keeps the value after the hash is gone.
#[test]
fn test_a_local_bound_to_a_hash_element_outlives_the_hash() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $h = ["k" => "v"]; $x = &$h["k"]; unset($h); echo $x, "\n"; $x = "w"; echo $x, "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"v
w
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// `$v["a"] = &$refs[1]` makes both elements one reference (it did not compile).
#[test]
fn test_an_element_can_be_bound_to_another_element() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $refs = [1 => "one", 2 => "two"]; $v = ["a" => 0, "b" => 0]; $v["a"] = &$refs[1]; $refs[1] = "ONE"; $v["b"] = &$refs[2]; $v["b"] = "TWO"; var_dump($v, $refs); } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"array(2) {
  ["a"]=>
  &string(3) "ONE"
  ["b"]=>
  &string(3) "TWO"
}
array(2) {
  [1]=>
  &string(3) "ONE"
  [2]=>
  &string(3) "TWO"
}
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// `[&$refs["a"], $v, &$v]` stores two references and one value (only superglobals compiled).
#[test]
fn test_array_literals_hold_references() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $refs = ["a" => 1, "b" => 2]; $v = 10; $pool = [&$refs["a"], $v, &$v]; $pool[0] = 99; $pool[2] = 77; var_dump($refs, $v, $pool); } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"array(2) {
  ["a"]=>
  &int(99)
  ["b"]=>
  int(2)
}
int(77)
array(3) {
  [0]=>
  &int(99)
  [1]=>
  int(10)
  [2]=>
  &int(77)
}
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The DeepClone `prepare()` shape: a literal of references appended inside a loop.
#[test]
fn test_literal_references_built_in_a_loop() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $refs = [1, 2]; $pool = []; foreach ([0, 1] as $k) { $value = $k * 10; $pool[] = [&$refs[$k], $value, &$value]; } $pool[0][0] = "x"; $pool[1][2] = "y"; var_dump($refs, $pool); } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"array(2) {
  [0]=>
  &string(1) "x"
  [1]=>
  &int(2)
}
array(2) {
  [0]=>
  array(3) {
    [0]=>
    &string(1) "x"
    [1]=>
    int(0)
    [2]=>
    &string(1) "y"
  }
  [1]=>
  array(3) {
    [0]=>
    &int(2)
    [1]=>
    int(10)
    [2]=>
    &string(1) "y"
  }
}
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A literal reference to a local owns its share of the cell, so it outlives the frame.
#[test]
fn test_a_literal_reference_escapes_its_function() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function make() { $x = 5; return [&$x]; } function f() { $a = make(); $b = $a; $b[0] = 6; echo $a[0], "\n"; } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"5
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// DeepClone's `$values[$k] = &$value; unset($value);` leaves each element holding its own value.
#[test]
fn test_the_break_hard_reference_loop() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $values = [1, 2, 3]; foreach ($values as $k => $value) { $values[$k] = &$value; unset($value); } $values[0] = "z"; var_dump($values); } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"array(3) {
  [0]=>
  string(1) "z"
  [1]=>
  int(2)
  [2]=>
  int(3)
}
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// DeepClone's scope builder: `foreach ($vars as $name => &$value) { $scoped[..][$name] = 
/// &$value; }` makes each element of `$vars` a reference shared with `$scoped`.
#[test]
fn test_a_by_reference_foreach_shares_its_elements() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f() { $scoped = []; $vars = ["x" => 1, "y" => 2]; foreach ($vars as $name => &$value) { $scoped["S"][$name] = &$value; } unset($value); $scoped["S"]["x"] = 100; var_dump($vars, $scoped); } f();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"array(2) {
  ["x"]=>
  &int(100)
  ["y"]=>
  &int(2)
}
array(1) {
  ["S"]=>
  array(2) {
    ["x"]=>
    &int(100)
    ["y"]=>
    &int(2)
  }
}
"#
    );
}


/// `$r = &$obj->prop[$k]` binds a reference to an element of a declared array property, both
/// inside the class (Symfony `Translator::trans`: `null === $g = &$this->globalTranslatedParameters
/// [$locale]`) and from outside it. The checker never promoted the property, so the lowering's
/// `load_prop_ref_cell` was refused and the whole class was left to the runtime autoloader.
#[test]
fn test_reference_to_declared_array_property_element() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class RefPropCache {
    public array $items = [1, 2, 3];
    private array $cache = [];
    private array $base = ['a' => 1];
    public function get(string $k): array {
        if (null === $g = &$this->cache[$k]) {
            $g = $this->base;
            $g['k'] = $k;
        }
        return $g;
    }
    public function stmt(string $k): array {
        $h = &$this->cache[$k . '2'];
        if ($h === null) { $h = ['s' => $k]; }
        return $h;
    }
    public function dump(): string { return json_encode($this->cache); }
}
$t = new RefPropCache;
for ($i = 0; $i < 3; $i++) {
    $r = $t->get('x') + $t->get('y');
    $s = $t->stmt('z');
    $e = &$t->items[1];
    $e = $e + 1;
    unset($e);
}
echo json_encode($r), json_encode($s), $t->dump(), json_encode($t->items), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "{\"a\":1,\"k\":\"x\"}{\"s\":\"z\"}{\"x\":{\"a\":1,\"k\":\"x\"},\"y\":{\"a\":1,\"k\":\"y\"},\"z2\":{\"s\":\"z\"}}[1,5,3]\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A reference into a nested, auto-vivified array element: the container starts as an empty
/// literal (or an empty property), so the reference's static type, the vivified intermediate
/// level and the per-iteration rebind of the hidden element aliases all have to hold. Each shape
/// used to fatal ("Unsupported operand types"), be refused at compile time, trip the heap
/// validator, or leave a block behind per loop.
#[test]
fn test_reference_into_nested_vivified_array_element() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Store {
    private array $nested = [];
    public function nest(string $a, string $b, int $v): void {
        $cell = &$this->nested[$a][$b];
        $cell = ($cell ?? 0) + $v;
    }
    public function nested(): string { return json_encode($this->nested); }
}
function viaLocal(int $n): array {
    $nested = [];
    for ($i = 0; $i < $n; $i++) {
        $cell = &$nested['x']['y'];
        $cell = ($cell ?? 0) + 2;
        unset($cell);
    }
    return $nested;
}
function flat(int $n): array {
    $nested = [];
    for ($i = 0; $i < $n; $i++) {
        $cell = &$nested['y'];
        $cell = ($cell ?? 0) + 2;
        unset($cell);
    }
    return $nested;
}
function preset(int $n): array {
    $nested = ['x' => ['y' => 0]];
    for ($i = 0; $i < $n; $i++) {
        $cell = &$nested['x']['y'];
        $cell = ($cell ?? 0) + 2;
        unset($cell);
    }
    return $nested;
}
function cast(int $n): array {
    $nested = [];
    for ($i = 0; $i < $n; $i++) {
        $cell = &$nested['x']['y'];
        $cell = (int) $cell + 2;
        unset($cell);
    }
    return $nested;
}
$s = new Store;
for ($i = 0; $i < 30; $i++) {
    $s->nest('x', 'y', 2);
    $s->nest('x', 'z', 1);
}
echo $s->nested(), "\n";
echo json_encode(viaLocal(30)), json_encode(flat(30)), json_encode(preset(30)), json_encode(cast(30)), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "{\"x\":{\"y\":60,\"z\":30}}\n{\"x\":{\"y\":60}}{\"y\":60}{\"x\":{\"y\":60}}{\"x\":{\"y\":60}}\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `$a[$k]["j"] = &$x` is a nested by-reference store: it used to reach the plain store path and
/// A RUNTIME-named property bound by reference (`$object->$name = &$value`, Symfony's DeepClone
/// hydrator) is a statement-level reference binding: the expression parser only binds plain
/// variables and refused it as "Reference assignment expression target must be a variable".
#[test]
fn test_a_runtime_named_property_can_be_bound_by_reference() {
    let out = compile_and_run(concat!(
        "<?php\n",
        "$o = new stdClass();\n",
        "$props = [\"a\" => 1];\n",
        "foreach ($props as $name => &$value) {\n",
        "    $o->$name = $value;\n",
        "    $o->$name = &$value;\n",
        "}\n",
        "$value = 9;\n",
        "$o->x = 1; $v2 = 5; $o->x = &$v2; $v2 = 6;\n",
        "echo $o->a, \"|\", $o->x;\n",
    ));
    assert_eq!(out, "9|6");
}

/// A property's array element bound by reference, and a property element stored as a literal
/// holding a reference, both read back the referenced variable's later value (php: `2|6`). The
/// property write path lowered its operand as a plain expression and panicked on the marker.
#[test]
fn test_a_property_array_element_can_be_bound_by_reference() {
    let out = compile_and_run(concat!(
        "<?php\n",
        "class Bag { public array $items = []; ",
        "public function bind(string $k, &$v): void { $this->items[$k] = &$v; } ",
        "public function pair(string $k, &$v): void { $this->items[$k] = [&$v, \"m\"]; } }\n",
        "$b = new Bag(); $x = 1; $y = 5; $b->bind(\"a\", $x); $b->pair(\"p\", $y); $x = 2; $y = 6;\n",
        "echo $b->items[\"a\"], \"|\", $b->items[\"p\"][0];\n",
    ));
    assert_eq!(out, "2|6");
}

/// panic the compiler ("array-reference nodes are lowered by their containing literal").
#[test]
fn test_a_nested_element_can_be_bound_by_reference() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f(array $list) { $a = []; $x = 1; foreach ($list as $k) { if ($k) { $a[$k]["j"] = &$x; } } $x = 2; return $a; }
$r = f(["p"]); echo $r["p"]["j"], "\n";
function g() { $a = []; $x = 1; $a["p"]["j"] = &$x; $x = 2; echo $a["p"]["j"], "\n"; $a["p"]["j"] = 5; echo $x, "\n"; }
g();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2\n2\n5\n");
}

/// A literal holding `&$x` stored at a nested key keeps the reference. The reference marker's box
/// tag (13) used to collide with the raw `?ptr<T>` container tag that boxing normalizes to an
/// integer, so every read of such an element printed the address of its cell.
#[test]
fn test_a_literal_with_a_reference_element_stored_nested_reads_back_the_value() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function f(array $list) { $a = []; $x = 1; foreach ($list as $k) { if ($k) { $a[$k]["j"] = [&$x, "m"]; } } $x = 2; return $a; }
$r = f(["p"]); echo $r["p"]["j"][0], "\n";
function g() { $x = 1; $a = [&$x]; $x = 2; echo $a[0], "\n"; }
g();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2\n2\n");
}

/// Storing a closure or a first-class callable into a reference-bound array element releases the
/// share the caller handed over: the marker store dropped it for strings and containers only, so
/// every such write kept one callable descriptor alive.
#[test]
fn test_reference_bound_element_store_of_callables_does_not_leak() {
    let out = compile_and_run(
        r#"<?php
function mk($i) { return strlen(...); }
function flat(int $before): string { return memory_get_usage() - $before < 400000 ? "flat" : "leak"; }
$a = [0, 1];
$r = &$a[0];
$before = memory_get_usage();
for ($i = 0; $i < 50000; $i++) { $a[0] = mk($i); }
echo "fcc ", flat($before), "\n";
$o = [0];
$p = &$o[0];
$before = memory_get_usage();
for ($i = 0; $i < 50000; $i++) { $o[0] = function () use ($i) { return $i; }; }
echo "closure ", flat($before), "\n";
echo $o[0](), ' ', $a[0]('abc'), "\n";
"#,
    );
    assert_eq!(out, "fcc flat\nclosure flat\n49999 3\n");
}

/// `$this->x[$k][] = &$v` binds the new element to the variable's own cell: a nested property
/// append must not stage the reference as a value, which panicked the compiler.
#[test]
fn test_property_nested_append_binds_a_reference_to_the_new_element() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class R {
  private array $o = [];
  public function add(string $e, mixed $l): int {
    $c = &$this->o[$e][];
    $c = $l;
    return count($this->o[$e]);
  }
  public function first(string $e): mixed { return $this->o[$e][0]; }
  public function run(string $e, array $ls): string {
    $this->o[$e] = [];
    foreach ($ls as &$l) { $c = &$this->o[$e][]; $c = $l; }
    return implode(",", $this->o[$e]);
  }
}
$r = new R;
echo $r->add("x", "p"), $r->add("x", "q"), $r->first("x"), "|", $r->run("y", ["p", "q", "r"]);
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "12p|p,q,r", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `$o->$name = &$v` on an erased receiver lowers in a program with SimpleXML (symfony/var-exporter's
/// hydrator): the XML-aware write captured the reference as a value and panicked. Assembly only.
#[test]
fn test_dynamic_property_reference_lowers_with_simplexml() {
    let dir = make_cli_test_dir("dynamic_property_reference_simplexml");
    compile_source_to_asm_with_options(
        r#"<?php
class P { public $a; }
function bind(mixed $o, string $n, &$v): void { $o->$n = &$v; }
$x = 1;
$p = $argc > 9 ? new SimpleXMLElement("<r/>") : new P;
bind($p, "a", $x);
"#,
        &dir,
        8_388_608,
        false,
        false,
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A variadic is an array in the body, whatever the call spreads into it: `array_sum($values)`
/// works when the spread source is an array that holds a reference entry, and the entry's
/// current value is the one summed. The output is `php -n` 8.5's.
#[test]
fn test_a_variadic_filled_from_a_reference_entry_hash_is_an_array() {
    let out = compile_and_run(
        r#"<?php
function typed(int ...$values) { return array_sum($values); }
echo typed(1, 2, 3), "\n";
$x = 5;
$b = [2 => 30, 0 => 10, 1 => 20];
$b[0] =& $x;
$c = $b;
echo typed(...$c), "\n";
$x = 7;
echo typed(...$b), "\n";
"#,
    );
    assert_eq!(out, "6\n55\n57\n");
}

/// A `[&$v]` literal built in a loop (foreach, while, for, do-while, nested, keyed, property
/// source) shares ONE cell with every earlier iteration: the rebind in the next iteration must
/// drop the name's binding, not release the payload through the cell the arrays still hold.
/// Expected output is `php -n`.
#[test]
fn test_literal_references_built_in_every_loop_kind_share_the_cell() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class O { public $pr = 5; public static $sp = 7; }
$o = new O;
$a = [];
$i = 0;
while ($i < 3) { $w = $i; $a[] = [&$w]; $i++; }
var_dump($a);
$b = [];
for ($i = 0; $i < 3; $i++) { $w2 = $i * 2; $b[] = ['k' => &$w2, 'z' => [&$w2]]; }
var_dump($b);
$c = [];
$i = 0;
do { $w3 = $i; $c[] = [&$w3]; $i++; } while ($i < 3);
var_dump($c);
$d = [];
foreach ([1, 2] as $k) { $o->pr = $k; $d[] = [&$o->pr]; }
var_dump($d, $o->pr);
$f = [];
foreach ([1, 2] as $k) { $s = "s$k"; $f[] = [&$s]; $s .= "!"; }
var_dump($f);
function g() {
    $p = [];
    foreach ([0, 1] as $k) { $v = $k; $p[] = [&$v]; }
    foreach ([0, 1] as $k) { foreach ([5, 6] as $j) { $m = $j; $p[] = [[&$m], &$m]; } }
    var_dump($p);
}
g();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r#"array(3) {
  [0]=>
  array(1) {
    [0]=>
    &int(2)
  }
  [1]=>
  array(1) {
    [0]=>
    &int(2)
  }
  [2]=>
  array(1) {
    [0]=>
    &int(2)
  }
}
array(3) {
  [0]=>
  array(2) {
    ["k"]=>
    &int(4)
    ["z"]=>
    array(1) {
      [0]=>
      &int(4)
    }
  }
  [1]=>
  array(2) {
    ["k"]=>
    &int(4)
    ["z"]=>
    array(1) {
      [0]=>
      &int(4)
    }
  }
  [2]=>
  array(2) {
    ["k"]=>
    &int(4)
    ["z"]=>
    array(1) {
      [0]=>
      &int(4)
    }
  }
}
array(3) {
  [0]=>
  array(1) {
    [0]=>
    &int(2)
  }
  [1]=>
  array(1) {
    [0]=>
    &int(2)
  }
  [2]=>
  array(1) {
    [0]=>
    &int(2)
  }
}
array(2) {
  [0]=>
  array(1) {
    [0]=>
    &int(2)
  }
  [1]=>
  array(1) {
    [0]=>
    &int(2)
  }
}
int(2)
array(2) {
  [0]=>
  array(1) {
    [0]=>
    &string(3) "s2!"
  }
  [1]=>
  array(1) {
    [0]=>
    &string(3) "s2!"
  }
}
array(6) {
  [0]=>
  array(1) {
    [0]=>
    &int(1)
  }
  [1]=>
  array(1) {
    [0]=>
    &int(1)
  }
  [2]=>
  array(2) {
    [0]=>
    array(1) {
      [0]=>
      &int(6)
    }
    [1]=>
    &int(6)
  }
  [3]=>
  array(2) {
    [0]=>
    array(1) {
      [0]=>
      &int(6)
    }
    [1]=>
    &int(6)
  }
  [4]=>
  array(2) {
    [0]=>
    array(1) {
      [0]=>
      &int(6)
    }
    [1]=>
    &int(6)
  }
  [5]=>
  array(2) {
    [0]=>
    array(1) {
      [0]=>
      &int(6)
    }
    [1]=>
    &int(6)
  }
}
"#
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The source of an element reference (`$a[$k] = &$value`) may be retyped afterwards: the element
/// shares the cell, so every read through it shows the new value and type (callable to array, object
/// to int), also after a conditional `unset($value)` and in the goto-heavy shape Symfony's DeepClone
/// polyfill uses. The checker used to refuse the later write as `cannot reassign $value`. Expected
/// output is `php -n`.
#[test]
fn test_element_reference_source_may_be_retyped_and_reads_through_the_element() {
    let out = compile_and_run(
        r####"<?php
function loc(): ?array { return ['ref']; }

// 1. the element shares the cell: a retyped source shows through the element
function shared(): void
{
    $a = [];
    $value = function () { return 1; };
    $a[0] = &$value;
    var_dump($a[0] instanceof \Closure);
    $value = ['now', 'an', 'array'];
    var_dump($a[0]);
    $value = 42;
    var_dump($a[0]);
    $value = new \stdClass;
    var_dump($a[0] instanceof \stdClass);
    $value = 'str';
    var_dump($a[0]);
}
shared();

// 2. the source is retyped under a branch, element read after each path
function branchy(bool $flag): void
{
    $a = [];
    $value = 7;
    $a[0] = &$value;
    if ($flag) {
        $value = 'seven';
    }
    var_dump($a[0]);
    $value = [1, 2];
    var_dump($a[0]);
}
branchy(true);
branchy(false);

// 3. conditional unset breaks the link only when it runs
function detach(bool $flag): void
{
    $a = [];
    $value = 1;
    $a[0] = &$value;
    if ($flag) {
        unset($value);
    }
    $value = 'after';
    var_dump($a[0]);
}
detach(true);
detach(false);

// 4. the DeepClone shape: foreach value, element reference, conditional unset, goto
function prepare(array $values): array
{
    $out = [];
    foreach ($values as $k => $value) {
        if ($k === 1) {
            $values[$k] = &$value;
            unset($value);
            $value = $values[$k];
        }
        if (is_array($value)) {
            goto handle;
        } elseif (!is_object($value)) {
            goto handle;
        }
        if ($value instanceof \Closure) {
            if (null !== $ref = loc()) {
                $value = $ref;
                goto handle;
            }
            $value = 'closure';
        } elseif ($value instanceof \Serializable) {
            $value = 7;
        }
        handle:
        $out[$k] = $value;
    }
    return [$out, $values[1] instanceof \Closure];
}
echo json_encode(prepare([1, function () {}, 3])), "\n";
"####,
    );
    assert_eq!(
        out,
        r####"bool(true)
array(3) {
  [0]=>
  string(3) "now"
  [1]=>
  string(2) "an"
  [2]=>
  string(5) "array"
}
int(42)
bool(true)
string(3) "str"
string(5) "seven"
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(7)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(1)
string(5) "after"
[[1,["ref"],3],true]
"####
    );
}

/// `[&$x]` literals in two branches: the second one runs on a path where the earlier
/// literal's promotion never executed, so it must promote `$x` itself (it read a null cell).
#[test]
fn test_reference_literals_in_sibling_branches_promote_on_their_own_path() {
    let out = compile_and_run(
        r#"<?php
function h(array $input): mixed { $out = $input; foreach ($input as $k => $v) { $out[$k] = "f"; } return $out; }
$x = "abc";
$mode = 4;
if ($mode == 3) { $b = [&$x]; $r = h($b); }
if ($mode == 4) { $b = ['a' => &$x]; $r = h($b); }
var_dump($r, $x);
"#,
    );
    assert_eq!(
        out,
        "array(1) {\n  [\"a\"]=>\n  &string(1) \"f\"\n}\nstring(1) \"f\"\n"
    );
}

/// `foreach ($v as $k => &$v)` over a mixed local, in a program that names `ArrayObject`
/// (var-dumper's `ReflectionCaster`): the by-reference walk's rewrite dropped the value variable
/// up front, which here is the very array being walked, and the program crashed. Expected output
/// from php 8.5.
#[test]
fn test_by_reference_foreach_whose_value_variable_is_its_source() {
    let out = compile_and_run(
        r#"<?php
function f(mixed $v) {
    $a = [];
    foreach ($v as $k => &$v) { $a[$k] = &$v; }
    unset($v);
    return $a;
}
$ao = new ArrayObject([1]);
$r = f(['x' => 1, 'y' => 2]);
echo count($r), implode(",", array_keys($r)), "\n";
"#,
    );
    assert_eq!(out, "2x,y\n");
}

/// Two distinct self-referential arrays compared with `===` raise PHP's catchable
/// `Error("Nesting level too deep - recursive dependency?")` instead of recursing until the
/// native stack overflows. The chain clears on the unwind, so the next comparisons still work,
/// and a recursive array still compares strictly equal to itself.
#[test]
fn test_strict_equality_on_two_recursive_arrays_raises_php_error() {
    let out = compile_and_run(
        r#"<?php
$a = [];
$a[] = &$a;
$b = [];
$b[] = &$b;
try {
    var_dump($a === $b);
} catch (\Error $e) {
    echo get_class($e), ': ', $e->getMessage(), "\n";
}
var_dump($a === $a);
var_dump([1, 2] === [1, 2]);
"#,
    );
    assert_eq!(
        out,
        "Error: Nesting level too deep - recursive dependency?\nbool(true)\nbool(true)\n"
    );
}
