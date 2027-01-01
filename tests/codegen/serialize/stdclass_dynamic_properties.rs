//! Purpose:
//! Regressions for objects that `unserialize()` builds from a wire form carrying undeclared
//! property names: `stdClass` and classes that reserve a dynamic-property tail.
//!
//! Called from:
//! - The `serialize` codegen integration test module.
//!
//! Key details:
//! - Every expected output was produced by the local `php` binary from the same source.
//! - The programs never write `stdClass` outside the payload strings, so the class comes from
//!   the wire alone, as it does for a session or cache payload.
//! - Malformed wire forms are compared through `@unserialize()`, which pins the `false` result
//!   without depending on the diagnostic text.

use crate::support::*;

/// The reproducer: an `stdClass` read from the wire keeps its properties and encodes to JSON.
#[test]
fn test_unserialize_stdclass_keeps_properties_when_the_program_never_names_the_class() {
    let out = compile_and_run(
        r##"<?php
foreach (unserialize('a:1:{i:0;O:8:"stdClass":0:{}}') as $o) {
    echo json_encode($o), "\n";
}
$o = unserialize('O:8:"stdClass":1:{s:1:"p";i:7;}');
echo json_encode($o), "\n";
var_dump($o);
echo get_class($o), " ", $o->p, "\n";
var_dump(unserialize('a:1:{i:0;O:8:"stdClass":1:{s:1:"p";i:7;}}'));
$e = unserialize('O:8:"stdClass":0:{}');
var_dump($e, count(get_object_vars($e)), (array)$e);
echo json_encode($e), serialize($e), "\n";
foreach ($e as $k => $v) { echo "never"; }
$e->x = 1;
echo json_encode($e), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"{}
{"p":7}
object(stdClass)#2 (1) {
  ["p"]=>
  int(7)
}
stdClass 7
array(1) {
  [0]=>
  object(stdClass)#1 (1) {
    ["p"]=>
    int(7)
  }
}
object(stdClass)#1 (0) {
}
int(0)
array(0) {
}
{}O:8:"stdClass":0:{}
{"x":1}
"##
    );
}

/// Every value kind survives, and every consumer sees the same object a program-built one gives.
#[test]
fn test_unserialize_stdclass_values_reach_every_consumer() {
    let out = compile_and_run(
        r##"<?php
class Plain { public $a = 1; public $b = [1, 2]; }
$s = 'O:8:"stdClass":9:{s:1:"i";i:-5;s:1:"f";d:1.5;s:1:"s";s:3:"abc";s:1:"t";b:1;s:1:"n";N;s:1:"a";a:2:{i:0;i:1;s:1:"k";s:1:"v";}s:1:"o";O:8:"stdClass":1:{s:1:"z";i:9;}s:1:"u";O:5:"Plain":2:{s:1:"a";i:5;s:1:"b";a:1:{i:0;i:3;}}s:1:"e";s:0:"";}';
$o = unserialize($s);
echo json_encode($o), "\n";
var_dump($o);
echo str_replace(" \n", "\n", print_r($o, true)), "\n";
echo str_replace(" \n", "\n", var_export($o, true)), "\n";
echo $o->i, $o->f, $o->s, var_export($o->t, true), var_export($o->n, true), count($o->a), $o->o->z, $o->u->a, "\n";
echo count((array)$o), " ", count(get_object_vars($o)), "\n";
$o->i = 100;
$o->added = 'new';
echo $o->i, $o->added, "\n";
var_dump(isset($o->s), isset($o->missing), isset($o->added));
$c = clone $o;
$c->i = 5;
echo $o->i, ",", $c->i, "\n";
$p = unserialize($s);
$q = unserialize($s);
var_dump($p == $q, $p === $q, $p == $o);
echo json_encode(unserialize('O:8:"stdClass":2:{s:1:"a";i:1;s:1:"b";a:1:{i:0;i:2;}}'), JSON_PRETTY_PRINT), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"{"i":-5,"f":1.5,"s":"abc","t":true,"n":null,"a":{"0":1,"k":"v"},"o":{"z":9},"u":{"a":5,"b":[3]},"e":""}
object(stdClass)#1 (9) {
  ["i"]=>
  int(-5)
  ["f"]=>
  float(1.5)
  ["s"]=>
  string(3) "abc"
  ["t"]=>
  bool(true)
  ["n"]=>
  NULL
  ["a"]=>
  array(2) {
    [0]=>
    int(1)
    ["k"]=>
    string(1) "v"
  }
  ["o"]=>
  object(stdClass)#2 (1) {
    ["z"]=>
    int(9)
  }
  ["u"]=>
  object(Plain)#3 (2) {
    ["a"]=>
    int(5)
    ["b"]=>
    array(1) {
      [0]=>
      int(3)
    }
  }
  ["e"]=>
  string(0) ""
}
stdClass Object
(
    [i] => -5
    [f] => 1.5
    [s] => abc
    [t] => 1
    [n] =>
    [a] => Array
        (
            [0] => 1
            [k] => v
        )

    [o] => stdClass Object
        (
            [z] => 9
        )

    [u] => Plain Object
        (
            [a] => 5
            [b] => Array
                (
                    [0] => 3
                )

        )

    [e] =>
)

(object) array(
   'i' => -5,
   'f' => 1.5,
   's' => 'abc',
   't' => true,
   'n' => NULL,
   'a' =>
  array (
    0 => 1,
    'k' => 'v',
  ),
   'o' =>
  (object) array(
     'z' => 9,
  ),
   'u' =>
  \Plain::__set_state(array(
     'a' => 5,
     'b' =>
    array (
      0 => 3,
    ),
  )),
   'e' => '',
)
-51.5abctrueNULL295
9 9
100new
bool(true)
bool(false)
bool(true)
100,5
bool(true)
bool(false)
bool(false)
{
    "a": 1,
    "b": [
        2
    ]
}
"##
    );
}

/// Property names keep their spelling, and back-references reach the restored object.
#[test]
fn test_unserialize_stdclass_names_and_references() {
    let out = compile_and_run(
        r##"<?php
$o = unserialize('O:8:"stdClass":4:{s:1:"1";i:10;s:2:"07";i:11;s:0:"";i:12;s:3:"a b";i:13;}');
echo json_encode($o), "\n";
var_dump(isset($o->{'1'}), isset($o->{''}), isset($o->{'a b'}), $o->{'07'}, $o->{'1'});
$o = unserialize('O:8:"stdClass":3:{s:2:"07";i:11;s:0:"";i:12;s:3:"a b";i:13;}');
var_dump($o);
$n = unserialize('O:8:"stdClass":4:{i:1;i:10;i:2;i:11;i:-3;i:12;i:0;i:13;}');
echo json_encode($n), " ", $n->{'1'} + $n->{'2'} + $n->{'-3'} + $n->{'0'}, " ", count((array)$n), "\n";
$a = unserialize('a:3:{i:0;O:8:"stdClass":1:{s:1:"p";i:7;}i:1;r:2;i:2;r:2;}');
$a[1]->p = 8;
echo $a[0]->p, $a[2]->p, "\n";
var_dump($a[0] === $a[1]);
$s = unserialize('O:8:"stdClass":1:{s:4:"self";r:1;}');
var_dump($s->self === $s);
$d = unserialize('O:8:"stdClass":2:{s:1:"a";i:1;s:1:"a";i:2;}');
echo json_encode($d), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"{"1":10,"07":11,"":12,"a b":13}
bool(true)
bool(true)
bool(true)
int(11)
int(10)
object(stdClass)#2 (3) {
  ["07"]=>
  int(11)
  [""]=>
  int(12)
  ["a b"]=>
  int(13)
}
{"1":10,"2":11,"-3":12,"0":13} 46 4
88
bool(true)
bool(true)
{"a":2}
"##
    );
}

/// Two hundred nested levels and two thousand sibling properties decode, encode and re-serialize.
#[test]
fn test_unserialize_stdclass_deep_and_wide_payloads() {
    let out = compile_and_run(
        r##"<?php
$s = 'O:8:"stdClass":0:{}';
for ($i = 0; $i < 200; $i++) {
    $s = 'O:8:"stdClass":1:{s:1:"c";' . $s . '}';
}
$o = unserialize($s);
$depth = 0;
for ($p = $o; isset($p->c); $p = $p->c) {
    $depth++;
}
echo $depth, " ", strlen(json_encode($o, 0, 1000)), "\n";
$n = 2000;
$w = 'O:8:"stdClass":' . $n . ':{';
for ($i = 0; $i < $n; $i++) {
    $k = "k" . $i;
    $w .= 's:' . strlen($k) . ':"' . $k . '";i:' . $i . ';';
}
$w .= '}';
$o = unserialize($w);
echo count(get_object_vars($o)), " ", $o->k0, " ", $o->k1000, " ", $o->k1999, " ", strlen(json_encode($o)), "\n";
$t = 0;
for ($i = 0; $i < $n; $i++) { $t += $o->{"k" . $i}; }
echo $t, "\n";
"##,
    );
    assert_eq!(out, "200 1202\n2000 0 1000 1999 23781\n1999000\n");
}

/// A class that reserves a dynamic-property tail keeps undeclared names; typed slots still check.
#[test]
fn test_unserialize_user_class_dynamic_properties_and_typed_slots() {
    let out = compile_and_run(
        r##"<?php
#[AllowDynamicProperties]
class Open { public $x = 1; protected $p = 2; private $q = 3; }
class Typed { public int $n = 0; public ?string $s = null; }
class Missing { public int $n; public string $s = "dflt"; }
$a = unserialize('O:4:"Open":3:{s:1:"x";i:9;s:4:"dyn1";a:1:{i:0;i:1;}s:4:"dyn2";O:8:"stdClass":1:{s:1:"k";i:4;}}');
var_dump($a);
print_r($a);
echo $a->dyn1[0], $a->dyn2->k, "\n";
$a->dyn3 = 'w';
echo count(get_object_vars($a)), "\n";
$c = clone $a;
$c->dyn1[] = 5;
echo json_encode($a->dyn1), json_encode($c->dyn1), "\n";
var_dump(isset($a->dyn1), isset($a->nope));
$m =unserialize('O:7:"Missing":1:{s:1:"s";s:1:"q";}');
var_dump($m);
foreach (['O:5:"Typed":1:{s:1:"n";s:3:"abc";}', 'O:5:"Typed":1:{s:1:"n";a:0:{}}'] as $bad) {
    try {
        unserialize($bad);
    } catch (TypeError $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
var_dump(unserialize('O:5:"Typed":1:{s:1:"n";i:4;}'));
"##,
    );
    assert_eq!(
        out,
        r##"object(Open)#1 (5) {
  ["x"]=>
  int(9)
  ["p":protected]=>
  int(2)
  ["q":"Open":private]=>
  int(3)
  ["dyn1"]=>
  array(1) {
    [0]=>
    int(1)
  }
  ["dyn2"]=>
  object(stdClass)#2 (1) {
    ["k"]=>
    int(4)
  }
}
Open Object
(
    [x] => 9
    [p:protected] => 2
    [q:Open:private] => 3
    [dyn1] => Array
        (
            [0] => 1
        )

    [dyn2] => stdClass Object
        (
            [k] => 4
        )

)
14
4
[1][1,5]
bool(true)
bool(false)
object(Missing)#4 (1) {
  ["n"]=>
  uninitialized(int)
  ["s"]=>
  string(1) "q"
}
TypeError: Cannot assign string to property Typed::$n of type int
TypeError: Cannot assign array to property Typed::$n of type int
object(Typed)#6 (2) {
  ["n"]=>
  int(4)
  ["s"]=>
  NULL
}
"##
    );
}

/// Malformed wire forms around objects return `false` and never reach the property store.
#[test]
fn test_unserialize_stdclass_malformed_payloads_return_false() {
    let out = compile_and_run(
        r##"<?php
$cases = [
    'count too high' => 'O:8:"stdClass":2:{s:1:"p";i:7;}',
    'count too low' => 'O:8:"stdClass":0:{s:1:"p";i:7;}',
    'cut after name' => 'O:8:"stdClass":',
    'cut inside name' => 'O:8:"stdClass"',
    'cut after count' => 'O:8:"stdClass":1:',
    'cut after brace' => 'O:8:"stdClass":1:{',
    'cut inside value' => 'O:8:"stdClass":1:{s:1:"p";i:',
    'no closing brace' => 'O:8:"stdClass":1:{s:1:"p";i:7;',
    'negative count' => 'O:8:"stdClass":-1:{}',
    'null key' => 'O:8:"stdClass":1:{N;i:7;}',
    'array key' => 'O:8:"stdClass":1:{a:0:{}i:7;}',
    'bool key' => 'O:8:"stdClass":1:{b:1;i:7;}',
    'float key' => 'O:8:"stdClass":1:{d:1.5;i:7;}',
    'object key' => 'O:8:"stdClass":1:{O:8:"stdClass":0:{}i:7;}',
    'wrong name length' => 'O:9:"stdClass":0:{}',
    'huge count' => 'O:8:"stdClass":99999999999:{}',
    'nested cut' => 'O:8:"stdClass":1:{s:1:"a";O:8:"stdClass":1:{s:1:"b";',
];
foreach ($cases as $name => $payload) {
    $r = @unserialize($payload);
    echo str_pad($name, 18), json_encode($r), "\n";
}
"##,
    );
    assert_eq!(
        out,
        "count too high    false\n\
         count too low     false\n\
         cut after name    false\n\
         cut inside name   false\n\
         cut after count   false\n\
         cut after brace   false\n\
         cut inside value  false\n\
         no closing brace  false\n\
         negative count    false\n\
         null key          false\n\
         array key         false\n\
         bool key          false\n\
         float key         false\n\
         object key        false\n\
         wrong name length false\n\
         huge count        false\n\
         nested cut        false\n"
    );
}

/// An unserialized object compares equal to the object the program builds property by property.
#[test]
fn test_unserialize_stdclass_equals_a_program_built_object() {
    let out = compile_and_run(
        r##"<?php
$o = new stdClass;
$o->a = 1;
$o->list = [1, 'two', 3.5];
$o->child = new stdClass;
$o->child->deep = true;
$r = unserialize('O:8:"stdClass":3:{s:1:"a";i:1;s:4:"list";a:3:{i:0;i:1;i:1;s:3:"two";i:2;d:3.5;}s:5:"child";O:8:"stdClass":1:{s:4:"deep";b:1;}}');
var_dump($r == $o);
$r->child->deep = false;
var_dump($r == $o);
echo json_encode($r), "\n";
"##,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(false)\n{\"a\":1,\"list\":[1,\"two\",3.5],\"child\":{\"deep\":false}}\n"
    );
}

/// Restored, replaced, duplicated, referenced and abandoned objects leave no live heap block.
#[test]
fn test_unserialize_stdclass_properties_leave_the_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
#[AllowDynamicProperties]
class Open { public $x = 1; }
for ($i = 0; $i < 20; $i++) {
    $a = unserialize('O:8:"stdClass":2:{s:1:"p";i:7;s:1:"q";a:2:{i:0;s:3:"abc";i:1;O:8:"stdClass":1:{s:1:"z";s:2:"zz";}}}');
    $b = unserialize('a:2:{i:0;O:8:"stdClass":0:{}i:1;O:8:"stdClass":1:{s:1:"k";s:5:"value";}}');
    $c = unserialize('O:4:"Open":2:{s:1:"x";i:3;s:3:"dyn";s:5:"extra";}');
    $d = unserialize('O:8:"stdClass":2:{s:1:"a";i:1;s:1:"a";i:2;}');
    $e = unserialize('O:8:"stdClass":1:{s:1:"s";r:1;}');
    $f = unserialize('a:2:{i:0;O:8:"stdClass":1:{s:1:"a";i:1;}i:1;r:2;}');
    $bad1 = @unserialize('O:8:"stdClass":2:{s:1:"a";i:1;s:1:"b";');
    $bad2 = @unserialize('O:8:"stdClass":1:{s:1:"a";O:8:"stdClass":1:{s:1:"b";');
    $bad3 = @unserialize('O:8:"stdClass":-1:{}');
}
echo json_encode($a), json_encode($b), $c->x, $c->dyn, json_encode($d), json_encode($f), "\n";
var_dump($bad1, $bad2, $bad3);
unset($a, $b, $c, $d, $e, $f);
echo "done\n";
"##,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "{\"p\":7,\"q\":[\"abc\",{\"z\":\"zz\"}]}[{},{\"k\":\"value\"}]3extra{\"a\":2}[{\"a\":1},{\"a\":1}]\nbool(false)\nbool(false)\nbool(false)\ndone\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
