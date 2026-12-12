//! Purpose:
//! Regressions for `unserialize()` into the untyped properties of a user class: the value in the
//! payload is stored as php stores it, whatever type the program's own writes suggest.
//!
//! Called from:
//! - The `serialize` codegen integration test module.
//!
//! Key details:
//! - An untyped property takes its slot type from the writes the checker sees (`public $d = 5`
//!   is an int slot), but `unserialize()` names the class and the values in the payload, so it
//!   is a writer of unknown type. A program that can hydrate objects (a call to `unserialize`, the
//!   name spelled as a callable string or a first-class callable, session decoding, `eval`) types
//!   every untyped instance property of its own classes as `Mixed`.
//! - Before that, the string, array or object in the payload left its address in an int slot
//!   (`var_dump` printed `int(4486213288)`), a float slot printed pointer bits, and an integer in
//!   the payload was followed as the pointer of an array or string slot (SIGSEGV).
//! - Declared types keep php's `TypeError`; the cells below that expect it say so.
//! - Every expected output was produced by the local `php` binary from the same source.

use crate::support::*;

/// Runs one program and compares its output with php's.
fn assert_same(label: &str, source: &str, expected: &str) {
    let out = compile_and_run(source);
    assert_eq!(out, expected, "{label}");
}

/// The five programs of the defect: an int slot given a string, an array, an integer aimed at an
/// array slot, a string aimed at a float slot, and an integer aimed at a string slot.
#[test]
fn test_unserialize_stores_the_payload_value_in_an_untyped_property() {
    assert_same(
        "d1",
        r##"<?php
class A { public $d = 5; }
var_dump(unserialize('O:1:"A":1:{s:1:"d";s:3:"abc";}'));
"##,
        r##"object(A)#1 (1) {
  ["d"]=>
  string(3) "abc"
}
"##,
    );
    assert_same(
        "d2",
        r##"<?php
class A { public $d = 5; }
var_dump(unserialize('O:1:"A":1:{s:1:"d";a:1:{i:0;i:1;}}'));
"##,
        r##"object(A)#1 (1) {
  ["d"]=>
  array(1) {
    [0]=>
    int(1)
  }
}
"##,
    );
    assert_same(
        "d3",
        r##"<?php
class B { public $arr = [1, 2]; public $str = "abc"; public $f = 1.5; }
$o = unserialize('O:1:"B":1:{s:3:"arr";i:1094795585;}');
var_dump($o->arr);
var_dump($o);
"##,
        r##"int(1094795585)
object(B)#1 (3) {
  ["arr"]=>
  int(1094795585)
  ["str"]=>
  string(3) "abc"
  ["f"]=>
  float(1.5)
}
"##,
    );
    assert_same(
        "d4",
        r##"<?php
class B { public $arr = [1, 2]; public $str = "abc"; public $f = 1.5; }
$o = unserialize('O:1:"B":1:{s:1:"f";s:5:"hello";}');
var_dump($o->f);
"##,
        r##"string(5) "hello"
"##,
    );
    assert_same(
        "d5",
        r##"<?php
class B { public $arr = [1, 2]; public $str = "abc"; public $f = 1.5; }
$o = unserialize('O:1:"B":1:{s:3:"str";i:1094795585;}');
echo strlen($o->str), "\n";
var_dump($o->str);
"##,
        r##"10
int(1094795585)
"##,
    );
}

/// Slot kind by payload kind: every cell prints what php prints, with no crash and no address,
/// and the heap is clean afterwards. The slot kinds are the types the checker infers from the
/// writes it sees (int, float, bool, string, list, associative array, null-only, nullable,
/// mixed, object); the payloads cover each wire type, a user object, `stdClass` and back
/// references to values of another type. (`R:` inside an object body is a separate, older
/// difference and is not part of the matrix.)
#[test]
fn test_unserialize_matrix_of_untyped_slot_kinds_and_payload_kinds() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class KInt { public $d = 5; }
class KFloat { public $d = 1.5; }
class KBool { public $d = true; }
class KStr { public $d = "abc"; }
class KList { public $d = [1, 2]; }
class KAssoc { public $d = ["a" => 1]; }
class KNull { public $d = null; }
class KNullable { public $d = null; }
class KMixed { public $d = null; }
class KObj { public $d = null; }
class Pair { public $d = 5; public $e = "s"; }
class Plain { public $p = 1; }

function writers(KNullable $n, KMixed $m, KObj $o) {
    $n->d = 7;
    $n->d = null;
    $m->d = 1;
    $m->d = "str";
    $o->d = new Plain();
}

function show($v) {
    if (is_object($v)) {
        return "object(" . get_class($v) . ")" . count((array)$v);
    }
    if (is_float($v)) {
        return "float(" . $v . ")";
    }
    return gettype($v) . "(" . json_encode($v) . ")";
}

$kinds = ["KInt", "KFloat", "KBool", "KStr", "KList", "KAssoc", "KNull", "KNullable", "KMixed", "KObj"];
$payloads = [
    "N" => 'N;',
    "b" => 'b:1;',
    "i" => 'i:7;',
    "d" => 'd:2.5;',
    "s" => 's:3:"xyz";',
    "a" => 'a:2:{i:0;i:1;i:1;i:2;}',
    "aa" => 'a:1:{s:1:"k";s:1:"v";}',
    "O" => 'O:5:"Plain":1:{s:1:"p";i:9;}',
    "S" => 'O:8:"stdClass":1:{s:1:"x";i:3;}',
];
foreach ($kinds as $kind) {
    foreach ($payloads as $label => $payload) {
        $wire = 'O:' . strlen($kind) . ':"' . $kind . '":1:{s:1:"d";' . $payload . '}';
        try {
            $o = unserialize($wire);
            echo $kind, "/", $label, ": ", show($o->d), "\n";
        } catch (Throwable $t) {
            echo $kind, "/", $label, ": ", get_class($t), ": ", $t->getMessage(), "\n";
        }
    }
}
foreach (["r" => 'O:4:"Pair":2:{s:1:"d";i:5;s:1:"e";r:1;}',
          "rs" => 'O:4:"Pair":2:{s:1:"d";s:2:"hi";s:1:"e";r:1;}', "ro" => 'O:4:"Pair":2:{s:1:"d";O:5:"Plain":1:{s:1:"p";i:1;}s:1:"e";r:2;}'] as $label => $wire) {
    try {
        $o = unserialize($wire);
        echo "Pair/", $label, ": ", show($o->d), " ", show($o->e), "\n";
    } catch (Throwable $t) {
        echo "Pair/", $label, ": ", get_class($t), ": ", $t->getMessage(), "\n";
    }
}
"##,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let expected = r##"KInt/N: NULL(null)
KInt/b: boolean(true)
KInt/i: integer(7)
KInt/d: float(2.5)
KInt/s: string("xyz")
KInt/a: array([1,2])
KInt/aa: array({"k":"v"})
KInt/O: object(Plain)1
KInt/S: object(stdClass)1
KFloat/N: NULL(null)
KFloat/b: boolean(true)
KFloat/i: integer(7)
KFloat/d: float(2.5)
KFloat/s: string("xyz")
KFloat/a: array([1,2])
KFloat/aa: array({"k":"v"})
KFloat/O: object(Plain)1
KFloat/S: object(stdClass)1
KBool/N: NULL(null)
KBool/b: boolean(true)
KBool/i: integer(7)
KBool/d: float(2.5)
KBool/s: string("xyz")
KBool/a: array([1,2])
KBool/aa: array({"k":"v"})
KBool/O: object(Plain)1
KBool/S: object(stdClass)1
KStr/N: NULL(null)
KStr/b: boolean(true)
KStr/i: integer(7)
KStr/d: float(2.5)
KStr/s: string("xyz")
KStr/a: array([1,2])
KStr/aa: array({"k":"v"})
KStr/O: object(Plain)1
KStr/S: object(stdClass)1
KList/N: NULL(null)
KList/b: boolean(true)
KList/i: integer(7)
KList/d: float(2.5)
KList/s: string("xyz")
KList/a: array([1,2])
KList/aa: array({"k":"v"})
KList/O: object(Plain)1
KList/S: object(stdClass)1
KAssoc/N: NULL(null)
KAssoc/b: boolean(true)
KAssoc/i: integer(7)
KAssoc/d: float(2.5)
KAssoc/s: string("xyz")
KAssoc/a: array([1,2])
KAssoc/aa: array({"k":"v"})
KAssoc/O: object(Plain)1
KAssoc/S: object(stdClass)1
KNull/N: NULL(null)
KNull/b: boolean(true)
KNull/i: integer(7)
KNull/d: float(2.5)
KNull/s: string("xyz")
KNull/a: array([1,2])
KNull/aa: array({"k":"v"})
KNull/O: object(Plain)1
KNull/S: object(stdClass)1
KNullable/N: NULL(null)
KNullable/b: boolean(true)
KNullable/i: integer(7)
KNullable/d: float(2.5)
KNullable/s: string("xyz")
KNullable/a: array([1,2])
KNullable/aa: array({"k":"v"})
KNullable/O: object(Plain)1
KNullable/S: object(stdClass)1
KMixed/N: NULL(null)
KMixed/b: boolean(true)
KMixed/i: integer(7)
KMixed/d: float(2.5)
KMixed/s: string("xyz")
KMixed/a: array([1,2])
KMixed/aa: array({"k":"v"})
KMixed/O: object(Plain)1
KMixed/S: object(stdClass)1
KObj/N: NULL(null)
KObj/b: boolean(true)
KObj/i: integer(7)
KObj/d: float(2.5)
KObj/s: string("xyz")
KObj/a: array([1,2])
KObj/aa: array({"k":"v"})
KObj/O: object(Plain)1
KObj/S: object(stdClass)1
Pair/r: integer(5) object(Pair)2
Pair/rs: string("hi") object(Pair)2
Pair/ro: object(Plain)1 object(Plain)1
"##;
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A confused property inside an object inside an array, objects nested in properties, and the
/// classes whose `__unserialize` / `__wakeup` hooks do not go through property hydration.
#[test]
fn test_unserialize_nested_untyped_properties_and_magic_hooks() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class A { public $d = 5; public $s = "abc"; public $l = [1, 2]; }
class Holder { public $inner = null; public $items = []; public $n = 3; }
class Hooked {
    public $a = 1;
    public $b = "two";
    public $log = [];
    public function __unserialize(array $data): void {
        $this->a = $data["a"];
        $this->b = $data["b"];
        $this->log[] = "unserialize";
    }
}
class Woken {
    public $x = 10;
    public $y = 2.5;
    public $tag = "t";
    public function __wakeup(): void {
        $this->tag = "woken:" . gettype($this->x) . ":" . gettype($this->y);
    }
}
function show($v) {
    if (is_object($v)) {
        return "object(" . get_class($v) . ")";
    }
    if (is_float($v)) {
        return "float(" . $v . ")";
    }
    return gettype($v) . "(" . json_encode($v) . ")";
}
// a confused property inside an object inside an array
$list = unserialize('a:2:{i:0;O:1:"A":1:{s:1:"d";s:3:"zzz";}i:1;O:1:"A":3:{s:1:"d";a:1:{i:0;i:1;}s:1:"s";i:1094795585;s:1:"l";s:2:"hi";}}');
foreach ($list as $i => $o) {
    echo $i, ": ", show($o->d), " ", show($o->s), " ", show($o->l), "\n";
}
// an object nested in the property of another object, itself in an array
$h = unserialize('O:6:"Holder":3:{s:5:"inner";O:1:"A":1:{s:1:"d";d:0.5;}s:5:"items";a:1:{i:0;O:1:"A":1:{s:1:"s";a:0:{}}}s:1:"n";s:1:"x";}');
echo show($h->inner), " ", show($h->inner->d), " ", show($h->items[0]->s), " ", show($h->n), "\n";
// the magic hooks do not go through the property hydration
$k = unserialize('O:6:"Hooked":2:{s:1:"a";i:5;s:1:"b";d:1.5;}');
echo show($k->a), " ", show($k->b), " ", json_encode($k->log), "\n";
$w = unserialize('O:5:"Woken":3:{s:1:"x";s:1:"q";s:1:"y";i:3;s:3:"tag";N;}');
echo show($w->x), " ", show($w->y), " ", show($w->tag), "\n";
// the program's own writes still behave
$a = new A();
$a->d = 7;
$a->d += 1;
$a->s .= "!";
$a->l[] = 3;
echo show($a->d), " ", show($a->s), " ", show($a->l), "\n";
"##,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let expected = r##"0: string("zzz") string("abc") array([1,2])
1: array([1]) integer(1094795585) string("hi")
object(A) float(0.5) array([]) string("x")
integer(5) float(1.5) ["unserialize"]
string("q") integer(3) string("woken:string:integer")
integer(8) string("abc!") array([1,2,3])
"##;
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The ways a program can reach the unserializer without a literal `unserialize(` call.
#[test]
fn test_unserialize_reached_through_callable_spellings_widens_untyped_properties() {
    assert_same(
        "spellings",
        r##"<?php
class P { public $v = 1; public $w = "w"; }
$wire = 'O:1:"P":2:{s:1:"v";s:3:"str";s:1:"w";i:42;}';
$cases = [
    "call_user_func" => fn() => call_user_func('unserialize', $wire),
    "string var" => function () use ($wire) { $f = 'unserialize'; return $f($wire); },
    "first class" => function () use ($wire) { $f = unserialize(...); return $f($wire); },
    "backslash" => fn() => \unserialize('O:1:"P":1:{s:1:"v";a:0:{}}'),
];
foreach ($cases as $label => $case) {
    $o = $case();
    echo $label, ": ", json_encode($o), "\n";
}
"##,
        r##"call_user_func: {"v":"str","w":42}
string var: {"v":"str","w":42}
first class: {"v":"str","w":42}
backslash: {"v":[],"w":"w"}
"##,
    );
}

/// Declared property types keep php's `TypeError` (the untyped `$d` and `$u` store the payload).
#[test]
fn test_unserialize_declared_property_types_still_throw_type_error() {
    assert_same(
        "typed",
        r##"<?php
class A { public $d = 5; public int $e = 1; public string $s = "x"; public array $a = []; public ?A $o = null; public $u = "str"; }
function show($p) {
    try {
        $o = unserialize($p);
        echo json_encode($o->d), " ", json_encode($o->e), " ", json_encode($o->s), " ", json_encode($o->a), " ", json_encode($o->u), "\n";
    } catch (\Throwable $t) {
        echo get_class($t), ": ", $t->getMessage(), "\n";
    }
}
show('O:1:"A":1:{s:1:"s";i:1094795585;}');
show('O:1:"A":1:{s:1:"e";s:3:"abc";}');
show('O:1:"A":1:{s:1:"a";i:1094795585;}');
show('O:1:"A":1:{s:1:"o";i:1094795585;}');
show('O:1:"A":1:{s:1:"e";d:1.5;}');
show('O:1:"A":2:{s:1:"d";s:3:"abc";s:1:"u";i:1094795585;}');
"##,
        r##"TypeError: Cannot assign int to property A::$s of type string
TypeError: Cannot assign string to property A::$e of type int
TypeError: Cannot assign int to property A::$a of type array
TypeError: Cannot assign int to property A::$o of type ?A
TypeError: Cannot assign float to property A::$e of type int
"abc" 1 "x" [] 1094795585
"##,
    );
}
