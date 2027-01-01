//! Purpose:
//! Verifies that a property whose value no longer matches its scalar default keeps it, both when
//! an untyped value is stored and when a merge or array literal reads it back.
//!
//! Called from:
//! - The codegen integration suite through `oop`.
//!
//! Key details:
//! - The receiver is an untyped parameter, so the read is boxed and its merge slot must be too;
//!   the syntactic `int` guess once cast the payload into an integer.
//! - A write of an untyped parameter reaches the slot as `mixed`; the slot must widen with it
//!   instead of keeping the default's scalar storage.
//! - Every fixture runs under heap debug because the merge transfers an owned boxed read.

use super::*;

/// Runs `body` after a class with an `int`-default untyped property, requiring a clean heap.
fn assert_property_reads(body: &str, expected: &str) {
    let source = format!(
        "<?php\nclass Slot {{ public $n = 0; public $next = null; }}\n\
         function make($v) {{ $s = new Slot(); $s->n = $v; return $s; }}\n{body}"
    );
    let out = compile_and_run_with_heap_debug(&source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap: {}",
        out.stderr
    );
}

/// The reported shape: `null` beside the read keeps string, float, array, object, bool, null
/// and int payloads, whichever type the property's default suggests.
#[test]
fn test_untyped_property_ternary_beside_null_keeps_payload() {
    assert_property_reads(
        r#"
function read($m) { return $m === null ? null : $m->n; }
var_dump(read(make("abc")));
var_dump(read(make(1.5)));
var_dump(read(make([1, "x"])));
var_dump(read(make(new Slot())) instanceof Slot);
var_dump(read(make(true)));
var_dump(read(make(null)));
var_dump(read(make(7)));
var_dump(read(new Slot()));
var_dump(read(null));
"#,
        "string(3) \"abc\"\nfloat(1.5)\narray(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  string(1) \"x\"\n}\n\
         bool(true)\nbool(true)\nNULL\nint(7)\nint(0)\nNULL\n",
    );
}

/// The write shapes of the report: a later assignment and a constructor assignment.
#[test]
fn test_untyped_property_ternary_reads_direct_and_constructor_writes() {
    assert_property_reads(
        r#"
class Built { public $n = 0; function __construct($v) { $this->n = $v; } }
function read($m) { return $m === null ? null : $m->n; }
$s = new Slot();
$s->n = "abc";
echo read($s), "|", read(new Built("built")), "|", read(new Built(2.25));
"#,
        "abc|built|2.25",
    );
}

/// Merges beside an int or string, `?:`, `match`, a nested receiver and a runtime property name
/// all keep the boxed payload, including the int that a string merge slot would stringify.
#[test]
fn test_untyped_property_other_merges_keep_payload() {
    assert_property_reads(
        r#"
function besideInt($m) { return $m ? $m->n : 5; }
function besideString($m) { return $m ? $m->n : "none"; }
function shortTernary($m) { return $m->n ?: 5; }
function matched($m) { return match (true) { $m === null => null, default => $m->n }; }
function nested($m) { return $m ? $m->next->n : 1; }
function named($m, $p) { return $m ? $m->$p : 1; }
function added($m) { return $m ? $m->n + 1 : 0; }
$outer = new Slot();
$outer->next = make("inner");
foreach (["abc", 1.5, [1, 2], 7] as $v) {
    $m = make($v);
    echo json_encode([besideInt($m), besideString($m), shortTernary($m), matched($m), named($m, "n")]), "\n";
}
echo nested($outer), "|", added(make(1.5)), "|", besideInt(null), "|", besideString(null);
"#,
        "[\"abc\",\"abc\",\"abc\",\"abc\",\"abc\"]\n[1.5,1.5,1.5,1.5,1.5]\n\
         [[1,2],[1,2],[1,2],[1,2],[1,2]]\n[7,7,7,7,7]\ninner|2.5|5|none",
    );
}

/// Indexed and associative literals stamp such an element `mixed` instead of `int`.
#[test]
fn test_untyped_property_array_literal_elements_keep_payload() {
    assert_property_reads(
        r#"
function listed($m) { return [$m->n]; }
function keyed($m) { return ["k" => $m->n]; }
function listedName($m, $p) { return [$m->$p]; }
function keyedName($m, $p) { return ["k" => $m->$p]; }
foreach (["abc", 1.5, [1, 2], 7] as $v) {
    $m = make($v);
    echo json_encode([listed($m), keyed($m), listedName($m, "n"), keyedName($m, "n")]), "\n";
}
var_dump(keyed(make(new Slot()))["k"] instanceof Slot, listed(make(new Slot()))[0] instanceof Slot);
"#,
        "[[\"abc\"],{\"k\":\"abc\"},[\"abc\"],{\"k\":\"abc\"}]\n\
         [[1.5],{\"k\":1.5},[1.5],{\"k\":1.5}]\n\
         [[[1,2]],{\"k\":[1,2]},[[1,2]],{\"k\":[1,2]}]\n\
         [[7],{\"k\":7},[7],{\"k\":7}]\nbool(true)\nbool(true)\n",
    );
}

/// A boxed writer widens a slot whose default is any scalar, read back with no merge involved.
#[test]
fn test_untyped_property_scalar_defaults_widen_for_mixed_writes() {
    assert_property_reads(
        r#"
class Defaults {
    public $i = 0;
    public $f = 1.5;
    public $b = true;
    public $s = "s";
    public $first;
}
function fill($v) {
    $d = new Defaults();
    $d->first = 3;
    $d->i = $v; $d->f = $v; $d->b = $v; $d->s = $v; $d->first = $v;
    return $d;
}
echo json_encode(new Defaults()), "\n";
foreach (["abc", 2.5, [1, 2], ["k" => "v"], true, null, 7] as $v) {
    $d = fill($v);
    echo json_encode([$d->i, $d->f, $d->b, $d->s, $d->first]), "\n";
}
$d = fill(new Slot());
var_dump($d->i instanceof Slot, $d->f instanceof Slot, $d->b instanceof Slot, $d->s instanceof Slot);
"#,
        "{\"i\":0,\"f\":1.5,\"b\":true,\"s\":\"s\",\"first\":null}\n\
         [\"abc\",\"abc\",\"abc\",\"abc\",\"abc\"]\n[2.5,2.5,2.5,2.5,2.5]\n\
         [[1,2],[1,2],[1,2],[1,2],[1,2]]\n\
         [{\"k\":\"v\"},{\"k\":\"v\"},{\"k\":\"v\"},{\"k\":\"v\"},{\"k\":\"v\"}]\n\
         [true,true,true,true,true]\n[null,null,null,null,null]\n[7,7,7,7,7]\n\
         bool(true)\nbool(true)\nbool(true)\nbool(true)\n",
    );
}

/// Static slots share both rules: a boxed writer widens them, and merges and literals read the
/// loaded type.
#[test]
fn test_untyped_static_property_keeps_payload_in_merges_and_literals() {
    assert_property_reads(
        r#"
class Shared { public static $n = 0; public static string $typed = "typed"; }
function store($v) { Shared::$n = $v; }
function besideNull($b) { return $b ? Shared::$n : null; }
function besideInt($b) { return $b ? Shared::$n : 5; }
function typed($b) { return $b ? Shared::$typed : 5; }
echo Shared::$n, "\n";
foreach (["abc", 1.5, [1, 2], 7] as $v) {
    store($v);
    echo json_encode([besideNull(true), besideInt(true), [Shared::$n], ["k" => Shared::$n]]), "\n";
}
store(new Slot());
var_dump(besideNull(true) instanceof Slot, besideNull(false), besideInt(false), typed(true));
store(null);
"#,
        "0\n[\"abc\",\"abc\",[\"abc\"],{\"k\":\"abc\"}]\n[1.5,1.5,[1.5],{\"k\":1.5}]\n\
         [[1,2],[1,2],[[1,2]],{\"k\":[1,2]}]\n[7,7,[7],{\"k\":7}]\n\
         bool(true)\nNULL\nint(5)\nstring(5) \"typed\"\n",
    );
}
