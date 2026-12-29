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

/// A program global is boxed whatever type the checker inferred, so a hash in it is still spliced.
///
/// The boxed runtime path takes only lists and silently left a hash payload unchanged.
#[test]
fn test_array_splice_changes_a_hash_in_a_program_global() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function inferredSpliceHash() { $a = [5 => 1, 7 => "b", 9 => "a"]; return $a; }
function declaredSpliceArray(): array { return ["x" => 1, 7 => "b", "z" => "a"]; }
function showSpliced() { global $k; echo json_encode($k), "|"; }
function spliceInside() { global $k; array_splice($k, 0, 1); }
$k = inferredSpliceHash();
$removed = array_splice($k, 0, 1); showSpliced(); echo count($k), json_encode($removed), "|";
$k = inferredSpliceHash(); spliceInside(); showSpliced();
$k = inferredSpliceHash(); array_splice($k, 1, 1, ["p", "q"]); showSpliced();
$k = ["x" => 1, 7 => "b", "z" => "a"]; $copy = $k;
$removed = array_splice($k, 0, 2); showSpliced(); echo json_encode($removed), json_encode($copy), "|";
$k = declaredSpliceArray(); array_splice(offset: -1, array: $k); showSpliced();
$k = [1, "b", 3]; array_splice($k, 0, 1); showSpliced();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, concat!(
        r#"["b","a"]|2[1]|["b","a"]|[1,"p","q","a"]|"#,
        r#"{"z":"a"}|{"x":1,"0":"b"}{"x":1,"7":"b","z":"a"}|{"x":1,"0":"b"}|["b",3]|"#,
    ), "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A plain `mixed` receiver tests its layout at run time and still rejects a non-array.
#[test]
fn test_array_splice_tests_the_layout_of_a_mixed_parameter() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function spliceMixed(mixed $m) {
    try { $removed = array_splice($m, 1, 1, ["n"]); echo json_encode($removed), json_encode($m), "|"; }
    catch (TypeError $error) { echo "TypeError|"; }
}
spliceMixed(["x" => 1, 7 => "b", "z" => "a"]);
spliceMixed([4 => 10, 6 => 20, 8 => 30]);
spliceMixed([1, 2, 3]);
spliceMixed([]);
spliceMixed("text");
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, concat!(
        r#"["b"]{"x":1,"0":"n","z":"a"}|[20][10,"n",30]|[2][1,"n",3]|[]["n"]|TypeError|"#,
    ), "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
