//! Purpose:
//! End-to-end coverage of the runtime object walkers over an untyped property that nothing in
//! the program ever gives a non-null value (`public $d = null;`, `public $d;`).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The checker leaves such a property at `Void` and its propinit stores the in-band null
//!   sentinel. `_class_json_desc_*` called the slot an int (`json_encode` printed
//!   `9223372036854775806`) and `_class_vd_desc_*` / `_class_serprop_*` called it a boxed Mixed
//!   cell, so `var_dump` dereferenced the sentinel and died with SIGSEGV. Every descriptor now
//!   carries `NULL_ONLY_PROPERTY_TAG` for it.
//! - Expected output is real `php` 8.5 output for the exact fixture text.

use super::*;

/// The reproduction: `var_dump(new A)` printed `["d"]=>` and then crashed, `json_encode(new A)`
/// printed the sentinel as an integer.
#[test]
fn test_var_dump_and_json_encode_of_a_null_only_untyped_property() {
    let out = compile_and_run(
        r#"<?php
class A { public $d = null; }
var_dump(new A);
echo json_encode(new A), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "object(A)#1 (1) {\n",
            "  [\"d\"]=>\n",
            "  NULL\n",
            "}\n",
            "{\"d\":null}\n",
        )
    );
}

/// A property with no default is implicitly `= null`; every object walker and projection agrees
/// with `php` on it, next to a string and an int property whose slots are ordinary.
#[test]
fn test_every_object_walker_over_an_implicitly_null_untyped_property() {
    let out = compile_and_run(
        r#"<?php
class C { public $d; public $e = 5; public $s = "x"; }
$c = new C;
var_dump($c);
echo json_encode($c), "\n";
print_r($c);
var_export($c);
echo "\n";
echo serialize($c), "\n";
var_dump((array)$c);
var_dump(get_object_vars($c));
$u = unserialize(serialize($c));
var_dump($u == $c);
var_dump($u);
echo json_encode($u), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "object(C)#1 (3) {\n",
            "  [\"d\"]=>\n",
            "  NULL\n",
            "  [\"e\"]=>\n",
            "  int(5)\n",
            "  [\"s\"]=>\n",
            "  string(1) \"x\"\n",
            "}\n",
            "{\"d\":null,\"e\":5,\"s\":\"x\"}\n",
            "C Object\n",
            "(\n",
            "    [d] => \n",
            "    [e] => 5\n",
            "    [s] => x\n",
            ")\n",
            "\\C::__set_state(array(\n",
            "   'd' => NULL,\n",
            "   'e' => 5,\n",
            "   's' => 'x',\n",
            "))\n",
            "O:1:\"C\":3:{s:1:\"d\";N;s:1:\"e\";i:5;s:1:\"s\";s:1:\"x\";}\n",
            "array(3) {\n",
            "  [\"d\"]=>\n",
            "  NULL\n",
            "  [\"e\"]=>\n",
            "  int(5)\n",
            "  [\"s\"]=>\n",
            "  string(1) \"x\"\n",
            "}\n",
            "array(3) {\n",
            "  [\"d\"]=>\n",
            "  NULL\n",
            "  [\"e\"]=>\n",
            "  int(5)\n",
            "  [\"s\"]=>\n",
            "  string(1) \"x\"\n",
            "}\n",
            "bool(true)\n",
            "object(C)#2 (3) {\n",
            "  [\"d\"]=>\n",
            "  NULL\n",
            "  [\"e\"]=>\n",
            "  int(5)\n",
            "  [\"s\"]=>\n",
            "  string(1) \"x\"\n",
            "}\n",
            "{\"d\":null,\"e\":5,\"s\":\"x\"}\n",
        )
    );
}

/// Null-only properties inherited through a parent, with protected and private visibility, read
/// through the child: dumps, projections, scalar reads, interpolation and clone/`==`.
#[test]
fn test_null_only_untyped_properties_through_a_parent_class() {
    let out = compile_and_run(
        r#"<?php
class P { public $d = null; protected $p = null; private $q = null; public function probe() { return $this->q; } }
class K extends P { public $own = null; public $n = 1; }
$k = new K;
var_dump($k);
echo json_encode($k), "\n";
print_r($k);
var_export($k);
echo "\n";
var_dump(get_object_vars($k));
var_dump($k->d === null, isset($k->d), $k->d ?? "dflt", $k->probe());
echo "[{$k->d}]\n";
$clone = clone $k;
var_dump($clone == $k);
var_dump($clone);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "object(K)#1 (5) {\n",
            "  [\"d\"]=>\n",
            "  NULL\n",
            "  [\"p\":protected]=>\n",
            "  NULL\n",
            "  [\"q\":\"P\":private]=>\n",
            "  NULL\n",
            "  [\"own\"]=>\n",
            "  NULL\n",
            "  [\"n\"]=>\n",
            "  int(1)\n",
            "}\n",
            "{\"d\":null,\"own\":null,\"n\":1}\n",
            "K Object\n",
            "(\n",
            "    [d] => \n",
            "    [p:protected] => \n",
            "    [q:P:private] => \n",
            "    [own] => \n",
            "    [n] => 1\n",
            ")\n",
            "\\K::__set_state(array(\n",
            "   'd' => NULL,\n",
            "   'p' => NULL,\n",
            "   'q' => NULL,\n",
            "   'own' => NULL,\n",
            "   'n' => 1,\n",
            "))\n",
            "array(3) {\n",
            "  [\"d\"]=>\n",
            "  NULL\n",
            "  [\"own\"]=>\n",
            "  NULL\n",
            "  [\"n\"]=>\n",
            "  int(1)\n",
            "}\n",
            "bool(true)\n",
            "bool(false)\n",
            "string(4) \"dflt\"\n",
            "NULL\n",
            "[]\n",
            "bool(true)\n",
            "object(K)#2 (5) {\n",
            "  [\"d\"]=>\n",
            "  NULL\n",
            "  [\"p\":protected]=>\n",
            "  NULL\n",
            "  [\"q\":\"P\":private]=>\n",
            "  NULL\n",
            "  [\"own\"]=>\n",
            "  NULL\n",
            "  [\"n\"]=>\n",
            "  int(1)\n",
            "}\n",
        )
    );
}

/// `unserialize` aimed at a null-only slot: a serialized null round-trips exactly like `php`,
/// and a serialized non-null value is ignored (the slot has no storage for it) instead of being
/// stored as a boxed cell the descriptors do not own. The other property keeps its value, the
/// objects dump without a crash, and the heap stays clean.
#[test]
fn test_unserialize_into_a_null_only_untyped_property_keeps_the_slot_intact() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { public $d = null; public $e = 7; }
$u = unserialize('O:1:"A":2:{s:1:"d";N;s:1:"e";i:9;}');
var_dump($u);
echo json_encode($u), "\n";
$v = unserialize('O:1:"A":2:{s:1:"d";s:3:"str";s:1:"e";i:9;}');
var_dump($v->e);
echo "done\n";
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let expected = concat!(
        "object(A)#1 (2) {\n",
        "  [\"d\"]=>\n",
        "  NULL\n",
        "  [\"e\"]=>\n",
        "  int(9)\n",
        "}\n",
        "{\"d\":null,\"e\":9}\n",
        "int(9)\n",
        "done\n",
    );
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A class with a dynamic-property tail still finds a declared null-only row by name: the value
/// is dropped there and does not reach the dynamic-property hash, while an undeclared name in the
/// same payload does. `get_object_vars` counts the declared slot once (php prints 3 as well).
#[test]
fn test_unserialize_declared_null_only_name_never_becomes_a_dynamic_property() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
#[AllowDynamicProperties]
class Open { public $d = null; public $e = 7; }
$u = unserialize('O:4:"Open":3:{s:1:"d";s:3:"str";s:1:"e";i:9;s:3:"dyn";i:5;}');
echo count(get_object_vars($u)), " ", $u->e, " ", $u->dyn, "\n";
echo json_encode(array_keys(get_object_vars($u))), "\n";
$n = unserialize('O:4:"Open":2:{s:1:"d";N;s:3:"dyn";i:5;}');
var_dump($n);
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let expected = concat!(
        "3 9 5\n",
        "[\"d\",\"e\",\"dyn\"]\n",
        "object(Open)#2 (3) {\n",
        "  [\"d\"]=>\n",
        "  NULL\n",
        "  [\"e\"]=>\n",
        "  int(7)\n",
        "  [\"dyn\"]=>\n",
        "  int(5)\n",
        "}\n",
    );
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Repeated dumps of fresh null-only objects under heap-debug leave nothing behind: the slot owns
/// no cell, so no walker may retain or release one.
#[test]
fn test_null_only_untyped_property_walkers_leave_the_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Row { public $note = null; public $id = 1; }
function dump_all(Row $r) {
    var_dump($r);
    echo json_encode($r), "\n";
    print_r($r);
    echo serialize($r), "\n";
}
for ($i = 0; $i < 2; $i++) {
    dump_all(new Row);
}
$rows = [new Row, new Row];
echo json_encode($rows), "\n";
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let one_round = concat!(
        "object(Row)#1 (2) {\n",
        "  [\"note\"]=>\n",
        "  NULL\n",
        "  [\"id\"]=>\n",
        "  int(1)\n",
        "}\n",
        "{\"note\":null,\"id\":1}\n",
        "Row Object\n",
        "(\n",
        "    [note] => \n",
        "    [id] => 1\n",
        ")\n",
        "O:3:\"Row\":2:{s:4:\"note\";N;s:2:\"id\";i:1;}\n",
    );
    let expected = format!(
        "{one_round}{one_round}[{{\"note\":null,\"id\":1}},{{\"note\":null,\"id\":1}}]\n"
    );
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
