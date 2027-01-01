//! Purpose:
//! Checks the `r:` and `R:` markers `serialize()` writes for shared objects and references, and
//! the identity `unserialize()` rebuilds from them.
//!
//! Called from:
//! - The `serialize` codegen integration test module.
//!
//! Key details:
//! - The expected output was produced by the local `php` binary from the same source.
//! - Malformed back references are compared through `@unserialize()`.

use crate::support::*;

/// Verifies an object met twice is one object again, a cycle ends, and a back reference that names
/// no earlier value refuses the payload.
#[test]
fn test_serialize_keeps_shared_values_shared() {
    let out = compile_and_run(
        r##"<?php
class P { public $a; public $b; protected $c = 1; public ?P $next = null; }
$x = 1;
echo $s = serialize([&$x, &$x, 2]), "\n", json_encode(unserialize($s)), "\n";
$p = new P;
$p->a = 5;
$p->next = $p;
echo str_replace("\0", '~', $s = serialize($p)), "\n";
$u = unserialize($s);
$u->a = 'n';
var_dump($u->next === $u, $u->next->a);
$o = new P;
echo str_replace("\0", '~', $s = serialize([$o, $o, [$o], new ArrayObject([$o, 1])])), "\n";
$u = unserialize($s);
var_dump($u[0] === $u[1], $u[2][0] === $u[1], $u[3][0] === $u[0]);
$k = ['v' => 1];
echo str_replace("\0", '~', $s = serialize(['k' => &$k, 'r' => &$k, 'o' => $o, 'p' => $o])), "\n", json_encode(unserialize($s)), "\n";
foreach (['a:1:{i:0;R:5;}', 'r:1;', 'a:2:{i:0;i:1;i:1;R:9;}', 'a:1:{i:0;r:7;}'] as $bad) {
    var_dump(@unserialize($bad));
}
"##,
    );
    assert_eq!(
        out,
        r##"a:3:{i:0;i:1;i:1;R:2;i:2;i:2;}
[1,1,2]
O:1:"P":4:{s:1:"a";i:5;s:1:"b";N;s:4:"~*~c";i:1;s:4:"next";r:1;}
bool(true)
string(1) "n"
a:4:{i:0;O:1:"P":4:{s:1:"a";N;s:1:"b";N;s:4:"~*~c";i:1;s:4:"next";N;}i:1;r:2;i:2;a:1:{i:0;r:2;}i:3;O:11:"ArrayObject":4:{i:0;i:0;i:1;a:2:{i:0;r:2;i:1;i:1;}i:2;a:0:{}i:3;N;}}
bool(true)
bool(true)
bool(true)
a:4:{s:1:"k";a:1:{s:1:"v";i:1;}s:1:"r";R:2;s:1:"o";O:1:"P":4:{s:1:"a";N;s:1:"b";N;s:4:"~*~c";i:1;s:4:"next";N;}s:1:"p";r:4;}
{"k":{"v":1},"r":{"v":1},"o":{"a":null,"b":null,"next":null},"p":{"a":null,"b":null,"next":null}}
bool(false)
bool(false)
bool(false)
bool(false)
"##
    );
}

/// Verifies every value an `R:` names is one PHP reference shared with the back-reference, so a
/// write through either place is seen by both: array entries, `stdClass` and declared
/// properties, self-referencing arrays, repeated targets and a nested `unserialize()` in
/// `__wakeup()`. Expected output is PHP 8.3's, and nothing is leaked.
#[test]
fn test_unserialize_references_share_writes() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
$r = unserialize('a:3:{i:0;i:1;i:1;R:2;i:2;s:1:"z";}');
$r[0] = 9; echo json_encode($r), "\n";
$s = unserialize('a:2:{i:0;s:3:"abc";i:1;R:2;}');
$s[1] .= "d"; echo $s[0], "\n";
$c = $s; $c[0] = "copy"; echo json_encode([$s, $c]), "\n";
$a = unserialize('a:2:{i:0;a:1:{i:0;i:5;}i:1;R:2;}');
$a[1][] = 6; echo json_encode($a), "\n";
$self = unserialize('a:1:{i:0;a:2:{i:0;i:1;i:1;R:2;}}');
$self[0][1][0] = 7; echo $self[0][0], "\n";
$o = unserialize('O:8:"stdClass":2:{s:1:"p";i:1;s:1:"q";R:2;}');
$o->q = 8; echo $o->p, "\n";
class P { public $a; public mixed $b; public int $n = 0; }
$p = unserialize('O:1:"P":3:{s:1:"a";i:1;s:1:"b";R:2;s:1:"n";i:4;}');
$p->b = 3; echo $p->a, $p->n, "\n";
$mix = unserialize('a:3:{i:0;O:1:"P":3:{s:1:"a";s:1:"x";s:1:"b";N;s:1:"n";i:1;}i:1;R:3;i:2;r:2;}');
$mix[1] = "y"; echo $mix[0]->a, $mix[2]->a, "\n";
$typed = unserialize('a:2:{i:0;i:5;i:1;O:1:"P":3:{s:1:"a";N;s:1:"b";N;s:1:"n";R:2;}}');
echo $typed[1]->n, $typed[0], "\n";
$two = unserialize('a:4:{i:0;i:1;i:1;i:2;i:2;R:3;i:3;R:2;}');
$two[0] = 10; $two[1] = 20; echo json_encode($two), "\n";
$dup = unserialize('a:3:{i:0;i:1;i:0;i:2;i:1;R:2;}');
echo json_encode($dup), "\n";
var_dump(@unserialize('a:2:{i:0;i:1;i:1;R:9;}'), @unserialize('a:1:{i:0;R:0;}'));
$round = serialize(unserialize('a:2:{i:0;i:1;i:1;R:2;}')); echo $round, "\n";
var_dump(unserialize('a:2:{i:0;i:1;i:1;R:2;}'));
class Nest { public $v; public function __wakeup() { $this->v = unserialize('a:2:{i:0;i:1;i:1;R:2;}'); } }
$n = unserialize('a:3:{i:0;O:4:"Nest":1:{s:1:"v";N;}i:1;i:3;i:2;R:4;}');
$n[1] = 4; $n[0]->v[0] = 5; echo json_encode($n), "\n";
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"[9,9,"z"]
abcd
[["copy","copy"],["copy","copy"]]
[[5,6],[5,6]]
7
8
34
yy
55
[10,20,20,10]
[2,2]
bool(false)
bool(false)
a:2:{i:0;i:1;i:1;R:2;}
array(2) {
  [0]=>
  &int(1)
  [1]=>
  &int(1)
}
[{"v":[5,5]},4,4]
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a repeated array key or property name drops its earlier binding, as PHP does:
/// a plain value does not write through a reference, an incoming `R:` rebinds the key, and
/// a later `R:` to the key's first value shares the replacement. Expected output is PHP 8.3's.
#[test]
fn test_unserialize_repeated_keys_rebind_references() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function show(mixed $v): void { echo json_encode($v), "\n"; }
$a = unserialize('a:3:{i:0;i:1;i:1;i:2;i:0;R:3;}');
$a[0] = 9; show($a); $a[1] = 7; show($a);
$b = unserialize('a:4:{i:0;i:1;i:1;R:2;i:2;i:5;i:0;i:8;}');
show($b); $b[0] = 3; show($b);
$c = unserialize('a:4:{i:0;i:1;i:1;R:2;i:2;i:5;i:0;R:3;}');
$c[0] = 100; show($c);
$d = unserialize('a:4:{i:0;i:1;i:1;R:2;i:0;i:8;i:2;R:2;}');
$d[2] = 6; show($d);
$s = unserialize('O:8:"stdClass":3:{s:1:"a";i:1;s:1:"b";R:2;s:1:"a";i:8;}');
show($s);
class P { public $a; public $b; public mixed $c = 0; }
$p = unserialize('O:1:"P":3:{s:1:"a";i:1;s:1:"b";R:2;s:1:"a";i:8;}');
show($p); $p->a = 2; show($p);
$q = unserialize('O:1:"P":3:{s:1:"a";i:1;s:1:"b";i:2;s:1:"b";R:2;}');
$q->a = 5; show($q);
$r = unserialize('O:1:"P":3:{s:1:"c";i:1;s:1:"b";R:2;s:1:"c";i:8;}');
show($r);
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"[9,9]
[7,7]
[8,1,5]
[3,1,5]
[100,1,100]
[6,1,6]
{"a":8,"b":1}
{"a":8,"b":1,"c":0}
{"a":2,"b":1,"c":0}
{"a":5,"b":5,"c":0}
{"a":null,"b":1,"c":8}
"##
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies that an `R:` index names a place, as in PHP: replacing an entry that only referenced
/// another value leaves that value's index alone, an index read after its place was replaced gets
/// what the place holds now, and a nested call keeps its own places. Expected output is PHP 8.3's.
#[test]
fn test_unserialize_repeated_keys_keep_indices_on_their_places() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function show(mixed $v): void { echo json_encode($v), "\n"; }
$a = unserialize('a:6:{i:0;s:1:"a";i:1;i:5;i:2;R:3;i:2;i:9;i:3;R:3;i:4;R:3;}');
$a[3] = 6; show($a);
$b = unserialize('a:6:{i:0;i:1;i:1;i:2;i:2;R:2;i:2;R:3;i:2;R:3;i:3;R:2;}');
$b[0] = 100; $b[1] = 200; show($b);
$c = unserialize('a:5:{i:0;i:1;i:1;R:2;i:0;i:5;i:1;i:7;i:2;R:2;}');
show($c); $c[0] = 6; show($c);
$s = unserialize('O:8:"stdClass":4:{s:1:"a";i:1;s:1:"b";R:2;s:1:"b";i:2;s:1:"c";R:2;}');
$s->c = 4; show($s);
$t = unserialize('a:3:{s:1:"o";O:8:"stdClass":3:{s:1:"p";i:1;s:1:"p";i:2;s:1:"q";R:3;}s:1:"r";R:3;s:1:"t";R:4;}');
show($t); $t["r"] = 8; show($t);
class Box implements Serializable {
    public $d;
    public function serialize() { return serialize($this->d); }
    public function unserialize($s) { $this->d = unserialize($s); }
}
$in = 'a:4:{i:0;i:7;i:1;R:6;i:1;i:8;i:2;R:6;}';
show(unserialize('a:5:{i:0;i:1;i:1;R:2;i:1;i:3;i:2;C:3:"Box":' . strlen($in) . ':{' . $in . '}i:3;R:2;}'));
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"["a",6,9,6,6]
[100,200,200,100]
[5,7,5]
[6,7,6]
{"a":4,"b":2,"c":4}
{"o":{"p":2,"q":2},"r":2,"t":2}
{"o":{"p":8,"q":8},"r":8,"t":8}
[1,3,{"d":[7,8,7]},1]
"##
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies an `R:` naming the very key or property it is stored under, which only a repeated
/// name can produce, fails as in PHP, while the same key of a sibling array still shares.
#[test]
fn test_unserialize_rejects_self_reference_through_repeated_key() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class P { public $a; public mixed $b = 0; }
var_dump(
    @unserialize('a:2:{i:0;i:1;i:0;R:2;}'),
    @unserialize('a:1:{s:1:"k";a:2:{i:0;i:1;i:0;R:3;}}'),
    @unserialize('O:8:"stdClass":2:{s:1:"a";i:1;s:1:"a";R:2;}'),
    @unserialize('O:1:"P":2:{s:1:"a";i:1;s:1:"a";R:2;}')
);
echo json_encode(unserialize('a:2:{i:0;a:1:{i:0;i:7;}i:1;a:1:{i:0;R:3;}}')), "\n";
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "bool(false)\nbool(false)\nbool(false)\nbool(false)\n[[7],[7]]\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies a nested `unserialize()` from `__wakeup()` or `__unserialize()` leaves the outer
/// call's recorded locations intact, so a later outer `R:` naming its own destination still fails.
#[test]
fn test_unserialize_nested_call_keeps_outer_reference_locations() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class W { public function __wakeup() { unserialize('a:2:{i:0;i:8;i:1;R:2;}'); } }
class U { public function __unserialize(array $d) { unserialize('a:2:{i:0;i:8;i:1;R:2;}'); } }
var_dump(
    @unserialize('a:3:{i:0;i:1;i:1;O:1:"W":0:{}i:0;R:2;}'),
    @unserialize('a:3:{i:0;i:1;i:1;O:1:"U":0:{}i:0;R:2;}')
);
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "bool(false)\nbool(false)\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies the highest `R:` number of one nested load does not size the snapshot of the next:
/// after a large load inside `__wakeup()`, a small one there allocates a small snapshot, and the
/// outer `R:` still resolves.
#[test]
fn test_unserialize_nested_load_keeps_its_own_reference_bound() {
    let out = compile_and_run(
        r##"<?php
class Loads {
    public function __wakeup() {
        $parts = [];
        for ($i = 0; $i < 20000; $i++) { $parts[] = "i:$i;i:1;"; }
        unserialize('a:20001:{' . implode('', $parts) . 'i:20000;R:20000;}');
        unset($parts);
        memory_reset_peak_usage();
        $before = memory_get_usage();
        unserialize('i:1;');
        echo memory_get_peak_usage() - $before < 100000 ? "small" : "large", "\n";
    }
}
echo json_encode(unserialize('a:3:{i:0;i:7;i:1;O:5:"Loads":0:{}i:2;R:2;}')), "\n";
"##,
    );
    assert_eq!(out, "small\n[7,{},7]\n");
}

/// Verifies a cell made for a repeated name outlives the entry that held it: `__wakeup()`
/// removes the array entry or rebinds the property and a later outer `R:` still reads the value.
#[test]
fn test_unserialize_replaced_cell_survives_removal_in_wakeup() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class P { public $a; public $b; public function __wakeup() { $x = 5; $this->a = &$x; } }
class H { public array $m = []; public function __wakeup() { unset($this->m['k']); } }
$p = unserialize('a:2:{i:0;O:1:"P":3:{s:1:"a";i:1;s:1:"b";R:3;s:1:"a";s:4:"kept";}i:1;R:3;}');
echo json_encode($p), "\n";
$h = unserialize('a:2:{i:0;O:1:"H":1:{s:1:"m";a:3:{s:1:"k";i:1;s:1:"j";R:4;s:1:"k";s:4:"kept";}}i:1;R:4;}');
echo json_encode($h), "\n";
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "[{\"a\":5,\"b\":1},\"kept\"]\n[{\"m\":{\"j\":1}},\"kept\"]\n");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies `unset()` of a property still works in a program that calls `unserialize()`, where
/// properties sit in reference cells: reading and encoding the object afterwards does not crash.
#[test]
fn test_unset_property_in_a_program_that_unserializes() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class P { public $a = 1; public mixed $c = 3; public $b = 2; public function __wakeup() { unset($this->a); } }
$p = new P;
unset($p->a, $p->c);
echo json_encode($p), serialize($p), "\n";
$q = unserialize('O:1:"P":2:{s:1:"a";i:7;s:1:"b";i:8;}');
echo serialize($q), "\n";
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "{\"b\":2}O:1:\"P\":1:{s:1:\"b\";i:2;}\nO:1:\"P\":2:{s:1:\"c\";i:3;s:1:\"b\";i:8;}\n"
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies an `R:` naming the object being decoded shares its place, from inside its own
/// properties too.
#[test]
fn test_unserialize_object_self_references_share_writes() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class W { public $p; public function __wakeup() { $this->p = 3; } }
$a = unserialize('a:2:{i:0;O:8:"stdClass":1:{s:1:"p";R:2;}i:1;R:2;}');
$o = $a[0];
$a[1] = 7;
var_dump($o->p);
$a = unserialize('a:2:{i:0;O:8:"stdClass":1:{s:1:"p";R:2;}i:1;i:5;}');
echo get_class($a[0]->p), "\n";
$a = unserialize('a:2:{i:0;O:1:"W":1:{s:1:"p";R:2;}i:1;R:2;}');
var_dump($a[0], $a[1]);
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "int(7)\nstdClass\nint(3)\nint(3)\n");
}

/// Verifies `serialize()` writes `R:` between declared properties that share a reference, also
/// through `__sleep()`, and keeps `r:` for an object two properties merely hold.
#[test]
fn test_serialize_writes_references_between_properties() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class M { public $a; public $b; }
class S { public $a; public $b; public function __sleep() { return ['a', 'b']; } }
$o = unserialize('O:1:"M":2:{s:1:"a";i:1;s:1:"b";R:2;}');
echo $s = serialize($o), "\n";
$p = unserialize($s);
$p->a = 9;
echo $p->b, "\n";
echo serialize(unserialize('O:1:"S":2:{s:1:"a";i:1;s:1:"b";R:2;}')), "\n";
$q = new M;
$q->a = new stdClass;
$q->b = $q->a;
echo serialize([$q]), "\n";
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "O:1:\"M\":2:{s:1:\"a\";i:1;s:1:\"b\";R:2;}\n9\n",
            "O:1:\"S\":2:{s:1:\"a\";i:1;s:1:\"b\";R:2;}\n",
            "a:1:{i:0;O:1:\"M\":2:{s:1:\"a\";O:8:\"stdClass\":0:{}s:1:\"b\";r:3;}}\n",
        )
    );
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies a property the program unsets still takes part in a reference, and that `unset()`
/// leaves the other place its value.
#[test]
fn test_unserialize_binds_properties_the_program_unsets() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class P { public $a = 1; public $b = 2; }
$o = unserialize('O:1:"P":2:{s:1:"a";s:2:"xy";s:1:"b";R:2;}');
$o->a = 'shared';
echo $o->b, "\n";
unset($o->a);
var_dump($o->b, isset($o->a), $o->a ?? 'none');
echo serialize($o), "\n";
$o->a = 7;
var_dump($o->a, $o->b, isset($o->a));
unset($o->a);
$o->a .= 'z';
var_dump($o->a);
unset($o->a);
$o->a[] = 3;
var_dump($o->a);
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "shared\nstring(6) \"shared\"\nbool(false)\nstring(4) \"none\"\n",
            "O:1:\"P\":1:{s:1:\"b\";s:6:\"shared\";}\n",
            "int(7)\nstring(6) \"shared\"\nbool(true)\n",
            "string(1) \"z\"\narray(1) {\n  [0]=>\n  int(3)\n}\n",
        ),
    );
    assert!(out.stderr.contains("Undefined property: P::$a"), "{}", out.stderr);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// Verifies `eval()` can unset a property that `unserialize()` bound by reference.
#[test]
fn test_eval_unsets_a_property_that_shares_a_reference() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class P { public $a = 1; public $b = 2; }
$o = unserialize('O:1:"P":2:{s:1:"a";i:4;s:1:"b";R:2;}');
eval('unset($o->a); var_dump(isset($o->a), $o->b, $o->a ?? 9); $o->a = 8; var_dump($o->a, $o->b);');
echo serialize($o), "\n";
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(false)\nint(4)\nint(9)\nint(8)\nint(4)\nO:1:\"P\":2:{s:1:\"a\";i:8;s:1:\"b\";i:4;}\n"
    );
}

/// Verifies `__sleep()` keeps the reference two run-time properties share.
#[test]
fn test_sleep_writes_references_between_dynamic_properties() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class Box { public function __sleep(): array { return ['a', 'b']; } }
$o = unserialize($argc > 9 ? '' : 'O:8:"stdClass":2:{s:1:"a";i:1;s:1:"b";R:2;}');
echo serialize($o), "\n";
$box = unserialize($argc > 9 ? '' : 'O:3:"Box":2:{s:1:"a";i:1;s:1:"b";R:2;}');
echo serialize($box);
"#,
    );
    assert_eq!(
        out,
        "O:8:\"stdClass\":2:{s:1:\"a\";i:1;s:1:\"b\";R:2;}\nO:3:\"Box\":2:{s:1:\"a\";i:1;s:1:\"b\";R:2;}"
    );
}

/// Verifies `array_replace()` keeps shared references and drops the ones it replaces, as PHP.
#[test]
fn test_array_replace_keeps_references() {
    let out = compile_and_run(
        r#"<?php
$x = 1;
$y = 1;
$old = ['k' => 0, 'j' => 'z'];
$old['k'] = &$y;
$new = ['a' => 0, 'k' => 3];
$new['a'] = &$x;
$out = array_replace($old, $new);
$x = 5;
echo $out['a'], $new['a'], $out['k'], $old['k'], $y, $out['j'];
"#,
    );
    assert_eq!(out, "55311z");
}

/// Verifies a reference cell that only one entry owns, as a by-reference `foreach` leaves, is
/// written as a plain value each time it is met, while a shared one and an array that contains
/// itself still take `R:`. Expected payloads are PHP's.
#[test]
fn test_serialize_writes_a_sole_owner_reference_as_a_value() {
    let out = compile_and_run(
        r#"<?php
$a = [1]; foreach ($a as &$v) {} unset($v);
echo serialize([$a, $a]), "\n";
$o = new stdClass; $b = [$o]; foreach ($b as &$v) {} unset($v);
echo serialize([$o, $b]), "\n";
$rows = [['n' => 1]]; foreach ($rows as &$row) {} unset($row);
echo serialize([$rows, $rows]), "\n";
$p = 1; $q = [[&$p]]; foreach ($q as &$z) {} unset($z);
echo serialize([$q, $q]), "\n";
$s = []; $s['x'] = &$s;
echo serialize($s);
"#,
    );
    assert_eq!(
        out,
        "a:2:{i:0;a:1:{i:0;i:1;}i:1;a:1:{i:0;i:1;}}\n\
         a:2:{i:0;O:8:\"stdClass\":0:{}i:1;a:1:{i:0;r:2;}}\n\
         a:2:{i:0;a:1:{i:0;a:1:{s:1:\"n\";i:1;}}i:1;a:1:{i:0;a:1:{s:1:\"n\";i:1;}}}\n\
         a:2:{i:0;a:1:{i:0;a:1:{i:0;i:1;}}i:1;a:1:{i:0;a:1:{i:0;R:4;}}}\n\
         a:1:{s:1:\"x\";a:1:{s:1:\"x\";R:2;}}"
    );
}

/// Verifies a payload with more than 65536 shared references and objects is written with its
/// back-references and read back with them, by a registry that grows with the payload and is
/// reused after a smaller and a refused call.
#[test]
fn test_serialize_and_unserialize_keep_references_past_65536_values() {
    let out = compile_and_run_with_heap_size(
        r#"<?php
$a = []; for ($i = 0; $i < 70000; $i++) { $x = $i; $a[$i] = &$x; $a["k$i"] = &$x; unset($x); }
$o = []; for ($i = 0; $i < 70000; $i++) { $o[] = new stdClass; } $o[] = $o[69999];
$s = serialize($a);
$t = serialize($o);
echo strlen($s), " ", substr($s, -30), "\n", substr($t, -20), "\n";
for ($round = 0; $round < 2; $round++) {
    $b = unserialize($s); $b[69999]++; echo $b["k69999"], " ";
    $p = unserialize($t); $p[69999]->n = $round; echo $p[70000]->n, " ";
    $small = unserialize('a:2:{i:0;i:7;i:1;R:2;}'); $small[0]++; echo $small[1], " ";
    echo var_export(@unserialize(substr($s, 0, -3)), true), "\n";
}
"#,
        268_435_456,
    );
    assert_eq!(
        out,
        "2545579 i:69999;s:6:\"k69999\";R:70001;}\n\
         :{}i:70000;r:70001;}\n\
         70000 0 8 false\n\
         70000 1 8 false\n"
    );
}

/// Verifies the registry is sized by the values of a payload, not by the terminator bytes its
/// strings, class names, and custom data hold, so a long string fits a small heap.
#[test]
fn test_unserialize_does_not_reserve_slots_for_terminators_inside_strings() {
    let out = compile_and_run_with_heap_size(
        r#"<?php
$big = str_repeat(";}", 2097152);
$r = unserialize(serialize([$big, $big]));
echo strlen($r[0]), " ", strlen($r[1]), "\n";
"#,
        33_554_432,
    );
    assert_eq!(out, "4194304 4194304\n");
}

/// Verifies the registry keeps room for the values still to come when a `Serializable` callback
/// decodes many of its own, and that bytes after the first value do not change its size.
#[test]
fn test_unserialize_sizes_nested_legacy_calls_and_ignores_trailing_bytes() {
    let out = compile_and_run_with_heap_size(
        r#"<?php
class P implements Serializable {
    public function serialize() { $a = []; for ($i = 0; $i < 100000; $i++) { $a[] = $i; } return serialize($a); }
    public function unserialize($s) { unserialize($s); }
}
$o = [new P]; for ($i = 0; $i < 60000; $i++) { $o[] = new stdClass; } $o[] = $o[60000];
$r = unserialize(serialize($o));
$r[60000]->n = 5;
echo count($r), " ", $r[60001]->n, " ";
$x = []; for ($i = 0; $i < 70000; $i++) { $x[] = new stdClass; } $x[] = $x[69999];
$y = @unserialize(serialize($x) . "a:999999:{");
echo count($y), "\n";
"#,
        536_870_912,
    );
    assert_eq!(out, "60002 5 70001\n");
}

/// Verifies the arrays a by-reference `foreach` left in single-owner cells leave no record behind:
/// saving them peaks as high as saving the same rows never visited by reference.
#[test]
fn test_serialize_forgets_single_owner_array_cells() {
    let growth = |visit: &str| {
        let source = r#"<?php
$rows = [];
for ($i = 0; $i < 20000; $i++) { $rows[] = [$i]; }
VISIT
$before = memory_get_peak_usage();
$saved = serialize($rows);
echo memory_get_peak_usage() - $before;
"#;
        let out = compile_and_run_with_heap_size(&source.replace("VISIT", visit), 64 * 1024 * 1024);
        out.parse::<i64>().expect(&out)
    };
    let plain = growth("");
    let visited = growth("foreach ($rows as &$row) {} unset($row);");
    assert!((visited - plain).abs() < 100_000, "plain {plain}, visited {visited}");
}

/// Verifies an `R:` cannot bind a typed union property to a value outside its type, even when the
/// program binds that property by reference elsewhere.
#[test]
fn test_unserialize_checks_a_referenced_union_property() {
    let out = compile_and_run(
        r##"<?php
class P { public int|string $u = 0; }
$p = new P;
$alias = &$p->u;
try { unserialize('a:2:{i:0;a:0:{}i:1;O:1:"P":1:{s:1:"u";R:2;}}'); echo "bound\n"; }
catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$r = unserialize('a:2:{i:0;i:5;i:1;O:1:"P":1:{s:1:"u";R:2;}}');
var_dump($r[1]->u);
"##,
    );
    assert_eq!(out, "Cannot assign array to property P::$u of type string|int\nint(5)\n");
}
