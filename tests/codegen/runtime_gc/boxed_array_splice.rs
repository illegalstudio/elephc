//! Purpose:
//! Covers copy-on-write and removed-slot ownership during boxed and concrete array splices.
//!
//! Called from:
//! - The runtime GC codegen integration module.
//!
//! Key details:
//! - Removed pointers transfer ownership instead of being retained after leaving the source.

use crate::support::*;

/// Separating a reference receiver protects its aliases and leaves removed heap values owned once.
#[test]
fn test_boxed_array_splice_removals_and_growth_preserve_aliases() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function spliceValues(array &$values): array { return array_splice($values, 1, 2, ["p", "q", "r", "s"]); }
$values = [str_repeat("a", 3), str_repeat("b", 3), str_repeat("c", 3), str_repeat("d", 3)];
$alias = $values;
$removed = spliceValues($values);
echo implode(",", $values), "|", implode(",", $alias), "|", implode(",", $removed), "|";
unset($values, $alias);
echo $removed[0], ":", $removed[1];
unset($removed);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "aaa,p,q,r,s,ddd|aaa,bbb,ccc,ddd|bbb,ccc|bbb:ccc", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Concrete object slots leave the source without an extra retained owner or a premature destructor.
#[test]
fn test_array_splice_refcounted_transfers_multiple_object_owners() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class SpliceOwner {
    public int $id;
    public function __construct(int $id) { $this->id = $id; }
    public function __destruct() { echo "drop:", $this->id, "|"; }
}
$values = [new SpliceOwner(1), new SpliceOwner(2), new SpliceOwner(3), new SpliceOwner(4)];
$removed = array_splice($values, 1, 2);
echo count($values), ":", count($removed), ":", $removed[0]->id, ":", $removed[1]->id, "|";
unset($removed);
echo "rest|";
unset($values);
echo "done";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "2:2:2:3|drop:2|drop:3|rest|drop:1|drop:4|done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Empty and full removals preserve payload tags without invoking any per-element retain loop.
#[test]
fn test_boxed_array_splice_empty_and_full_removal_ownership() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function removeRange(array &$values, int $offset, int $length): array { return array_splice($values, $offset, $length); }
$values = [[str_repeat("x", 2)], [str_repeat("y", 2)]];
echo count(removeRange($values, 1, 0)), ":", count($values), "|";
$removed = removeRange($values, 0, 99);
echo count($values), ":", $removed[0][0], ":", $removed[1][0];
unset($values, $removed);
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "0:2|0:xx:yy", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A hash payload keeps string keys, renumbers integer ones and takes PHP's offsets and lengths.
#[test]
fn test_boxed_array_splice_keeps_string_keys() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function kv(int $n): array { $r = ["b" => str_repeat("B", $n), "q" => str_repeat("A", $n)]; if ($n > 0) { $r[] = 5; $r["z"] = [1, "k" => str_repeat("n", $n)]; $r[7] = 1.5; } return $r; }
function kw(int $n): array { $r = kv($n); unset($r[0], $r[7]); return $r; }
function s(mixed ...$r) { $c = $r; $x = array_splice($r, 1, 2); return [$c, $r, $x]; }
function t(array $r, int $o, ?int $l = null) { $x = array_splice($r, $o, $l); return [$r, $x]; }
function u(array &$r, int $o, int $l, $w) { return array_splice($r, $o, $l, $w); }
function v(array &$r) { return array_splice($r, 1, 1, [str_repeat("N", 2), 9, null]); }
function w(array &$r) { array_splice($r, 1, 0, "str"); array_splice($r, -1, 1, 4); array_splice($r, 0, 1, ["x", 2.5]); }
class P { public array $i = []; }
$n = $argc;
echo json_encode(s(...kw($n))), "\n", json_encode(s("p", ...kw($n))), "\n", json_encode(s(1, 2, 3, 4)), "\n";
foreach ([[0, 2], [2, null], [-2, null], [-2, 1], [1, -1], [9, 1], [-9, 2], [0, -9], [0, null], [3, 0]] as $p) echo json_encode(t(kv($n), $p[0], $p[1])), "\n";
$a = kv($n); $k = $a; echo json_encode(u($a, 1, 1, ["one", "two"])), json_encode($a), json_encode($k), "\n";
$a = kv($n); echo json_encode(v($a)), json_encode($a), "\n"; w($a); echo json_encode($a), "\n";
$p = new P; $p->i = kv($n); $x = array_splice($p->i, 1, 3, $p->i); echo json_encode($x), json_encode($p->i), "\n";
for ($i = 0; $i < 50; $i++) { $a = kv($n); array_splice($a, $i % 5, 2, [str_repeat("w", $i)]); } echo json_encode($a), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"[{"b":"B","q":"A","z":{"0":1,"k":"n"}},{"b":"B"},{"q":"A","z":{"0":1,"k":"n"}}]
[{"0":"p","b":"B","q":"A","z":{"0":1,"k":"n"}},{"0":"p","z":{"0":1,"k":"n"}},{"b":"B","q":"A"}]
[[1,2,3,4],[1,4],[2,3]]
[{"0":5,"z":{"0":1,"k":"n"},"1":1.5},{"b":"B","q":"A"}]
[{"b":"B","q":"A"},{"0":5,"z":{"0":1,"k":"n"},"1":1.5}]
[{"b":"B","q":"A","0":5},{"z":{"0":1,"k":"n"},"0":1.5}]
[{"b":"B","q":"A","0":5,"1":1.5},{"z":{"0":1,"k":"n"}}]
[{"b":"B","0":1.5},{"q":"A","0":5,"z":{"0":1,"k":"n"}}]
[{"b":"B","q":"A","0":5,"z":{"0":1,"k":"n"},"1":1.5},[]]
[{"0":5,"z":{"0":1,"k":"n"},"1":1.5},{"b":"B","q":"A"}]
[{"b":"B","q":"A","0":5,"z":{"0":1,"k":"n"},"1":1.5},[]]
[[],{"b":"B","q":"A","0":5,"z":{"0":1,"k":"n"},"1":1.5}]
[{"b":"B","q":"A","0":5,"z":{"0":1,"k":"n"},"1":1.5},[]]
{"q":"A"}{"b":"B","0":"one","1":"two","2":5,"z":{"0":1,"k":"n"},"3":1.5}{"b":"B","q":"A","0":5,"z":{"0":1,"k":"n"},"7":1.5}
{"q":"A"}{"b":"B","0":"NN","1":9,"2":null,"3":5,"z":{"0":1,"k":"n"},"4":1.5}
{"0":"x","1":2.5,"2":"str","3":"NN","4":9,"5":null,"6":5,"z":{"0":1,"k":"n"},"7":4}
{"q":"A","0":5,"z":{"0":1,"k":"n"}}{"b":"B","0":"B","1":"A","2":5,"3":{"0":1,"k":"n"},"4":1.5,"5":1.5}
{"b":"B","q":"A","0":5,"z":{"0":1,"k":"n"},"1":"wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww"}
"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Objects removed from, kept in and inserted into a hash payload are destroyed exactly once.
#[test]
fn test_boxed_array_splice_hash_owns_objects_once() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class Drop { public static int $gone = 0; public function __construct(public int $id) {} public function __destruct() { Drop::$gone++; } }
function objs(int $n): array { $r = ["a" => new Drop(1), "b" => new Drop(2)]; if ($n > 0) $r["c"] = new Drop(3); return $r; }
function cut(array &$r) { return array_splice($r, 1, 1, [new Drop(9), "s"]); }
$a = objs($argc); $x = cut($a); echo count($a), count($x), $x["b"]->id, $a["c"]->id, "|", Drop::$gone; unset($x); echo Drop::$gone; unset($a); echo Drop::$gone;
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"4123|014"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Reference elements that stay in a hash payload keep their referent.
#[test]
fn test_boxed_array_splice_keeps_references() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function cut(array &$r) { return array_splice($r, 0, 1); }
$v = 1; $w = 2; $a = ["x" => &$v, "y" => &$w, "z" => 3]; $x = cut($a); $a["y"] = 5; echo $w, json_encode($a), json_encode($x), "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, r#"5{"y":5,"z":3}{"x":1}
"#, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
