//! Reference aliases stored as array elements: `$r = &$v; $p[] = &$r;`.

use crate::support::*;

#[test]
fn test_an_alias_of_a_variable_can_be_appended_as_a_reference_element() {
    // The variable, its alias and the entry share one cell: the cell must hold the boxed payload
    // the entry reads from its very first promotion. Expected output is `php -n`'s.
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$v = 1;
$r = &$v;
$p = [];
$p[] = &$r;
$v = 2;
echo $p[0], "\n";
$p[0] = 3;
echo $v, " ", $r, "\n";
$r = 9;
echo $p[0], " ", $v, "\n";

function chain() {
    $a = 5;
    $b = &$a;
    $c = &$b;
    $list = [];
    for ($i = 0; $i < 3; $i++) {
        $list[] = &$c;
    }
    $a = 7;
    echo implode(",", $list), "\n";
    $list[1] = 8;
    echo $a, $b, $c, "\n";
    $s = "x";
    $t = &$s;
    $m = ['k' => &$t];
    $s .= "y";
    echo $m['k'], "\n";
}
chain();

class K {
    public array $keep = [];
    public function run() {
        $n = 10;
        $q = &$n;
        $this->keep[] = &$q;
        $n++;
        echo $this->keep[0], "\n";
        $f = function () use (&$q) { $q += 5; };
        $f();
        echo $n, $this->keep[0], "\n";
    }
}
(new K)->run();
"#,
    );
    assert_eq!(out.stdout, "2\n3 3\n9 9\n7,7,7\n888\nxy\n11\n1616\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A runtime-named reference store shares its cell with the source in both directions, for a
/// declared untyped slot, a `mixed` slot and a dynamic property of `stdClass`: it used to read
/// null from a declared slot and never write back to the source. Expected output from php 8.5.
#[test]
fn test_runtime_named_property_reference_shares_its_cell_with_a_variable() {
    let out = compile_and_run(
        r#"<?php
class Box { public $a = 1; public mixed $m = 1; }
function bind(Box $o, string $n, string $first) {
    $v = $first;
    $o->$n = &$v;
    echo $o->$n, "\n";
    $v = 'again';
    echo $o->$n, "\n";
    $o->$n = 'changed';
    echo $v, "\n";
}
bind(new Box, 'a', 'five');
bind(new Box, 'm', 'six');
$s = new stdClass;
$n = 'dyn';
$x = 'X1';
$s->$n = &$x;
$x = 'X2';
echo $s->dyn, "\n";
$s->dyn = 'X3';
echo $x, "\n";
"#,
    );
    assert_eq!(out, "five\nagain\nchanged\nsix\nagain\nchanged\nX2\nX3\n");
}

/// `$r = &$h->data()` on a receiver typed as a union of classes that all return by reference
/// adopts the returned cell: the write through `$r` used to land in a copy (php prints
/// `{"a":1,"u":1}`, elephc printed `{"a":1}`).
#[test]
fn test_reference_to_a_by_ref_method_result_on_a_union_receiver_shares_the_cell() {
    let out = compile_and_run(
        r#"<?php
class Holder {
    private array $d = ['a' => 1];
    public function &data(): array { return $this->d; }
    public function all(): array { return $this->d; }
}
class Sub extends Holder {}
function viaUnion(Holder|Sub|null $h) {
    $r = &$h->data();
    $r['u'] = 1;
}
$h = new Holder;
viaUnion($h);
echo json_encode($h->all()), "\n";
"#,
    );
    assert_eq!(out, "{\"a\":1,\"u\":1}\n");
}

/// `$v = &$o->$n` on a receiver typed only `object` binds the declared slot like a class-typed
/// receiver does: the local used to keep a plain copy (php prints `again` / `back`, elephc
/// printed `five` / `back`).
#[test]
fn test_runtime_named_property_reference_binds_through_an_object_typed_receiver() {
    let out = compile_and_run(
        r#"<?php
class Box { public $a = 1; }
function bind(object $o, string $n) {
    $v = 'five';
    $o->$n = $v;
    $v = &$o->$n;
    $v = 'again';
    echo $o->a, "\n";
    $o->a = 'back';
    echo $v, "\n";
}
bind(new Box, 'a');
"#,
    );
    assert_eq!(out, "again\nback\n");
}

/// `$objects[$i]->$name = &$refs[$rid]` (polyfill-deepclone's hydrator) shares the cell with the
/// array element: the property reads the element and a later write through either side shows in
/// the other. Expected output from php 8.5.
#[test]
fn test_runtime_named_property_reference_shares_its_cell_with_an_array_element() {
    let out = compile_and_run(
        r#"<?php
class Box { public $a = 1; }
function hydrate(array $objects, string $name, array &$refs, int $rid) {
    $objects[0]->$name = &$refs[$rid];
    return $objects[0];
}
$refs = [5 => 'five'];
$o = hydrate([new Box()], 'a', $refs, 5);
echo $o->a, "\n";
$refs[5] = 'again';
echo $o->a, "\n";
$o->a = 'changed';
echo $refs[5], "\n";
"#,
    );
    assert_eq!(out, "five\nagain\nchanged\n");
}

/// `$objects[$i]->$name = &$refs[$rid]` (polyfill-deepclone's hydrator): a dynamic property bound to
/// an array element's reference was refused ("Complex reference targets currently require a
/// variable or declared-property source"), which sent the whole file to the runtime autoloader.
/// The statement now compiles; the branch that runs it is not taken here.
/// Expected output from php 8.5.
#[test]
fn test_dynamic_property_reference_to_array_element_compiles() {
    let out = compile_and_run(
        r#"<?php
class Box { public $a = 1; }
function hydrate(array $objects, string $name, array &$refs, int $rid) {
    if ($rid > 0) { return $objects[0]; }
    $objects[0]->$name = &$refs[$rid];
    return $objects[0];
}
$refs = [5 => 'five'];
$o = hydrate([new Box()], 'a', $refs, 5);
echo $o->a, "\n";
"#,
    );
    assert_eq!(out, "1\n");
}
