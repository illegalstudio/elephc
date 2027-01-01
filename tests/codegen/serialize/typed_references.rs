//! Purpose:
//! Checks that an `R:` naming a typed property shares one PHP reference in `unserialize()`, with
//! the property's type enforced on every alias.
//!
//! Called from:
//! - The `serialize` codegen integration test module.
//!
//! Key details:
//! - The expected output was produced by PHP 8.3 from the same source.
//! - Heap debug checks that refused values and refused writes release what they own.

use crate::support::*;

/// Verifies a typed property, an array entry and a `mixed` property share one reference, and that
/// every write through it converts or is refused like PHP, including inside `try` in a
/// by-reference `foreach`.
#[test]
fn test_unserialize_typed_property_shares_reference() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class P { public int $n = 0; public mixed $m = null; }
function run() {
    $d = unserialize('a:2:{i:0;i:5;i:1;O:1:"P":2:{s:1:"n";R:2;s:1:"m";R:2;}}');
    $d[0] = 9; echo $d[1]->n, $d[1]->m, "\n";
    $d[1]->n = 11; echo $d[0], "\n";
    $d[1]->m = 12; echo $d[1]->n, "\n";
    $e = unserialize('a:2:{i:0;i:5;i:1;O:1:"P":1:{s:1:"n";R:2;}}');
    $e[0] = "42"; var_dump($e[1]->n);
    $e[0] .= "1"; $e[0]++; var_dump($e[1]->n);
    try { $e[0] = []; } catch (TypeError $x) { echo $x->getMessage(), "\n"; }
    foreach ($e as &$v) {
        if (is_int($v)) { try { $v = "zz"; } catch (TypeError $x) { echo $x->getMessage(), "\n"; } }
    }
    $r = &$e[0];
    try { $r = "q"; } catch (TypeError $x) { echo $x->getMessage(), "\n"; }
    var_dump($e[1]->n);
}
run();
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "99\n11\n12\nint(42)\nint(422)\n\
         Cannot assign array to reference held by property P::$n of type int\n\
         Cannot assign string to reference held by property P::$n of type int\n\
         Cannot assign string to reference held by property P::$n of type int\n\
         int(422)\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies union, float, nullable-int and class-typed properties bound by `R:` keep their
/// declaration, and that a wrong value or class is refused while the data is read.
#[test]
fn test_unserialize_typed_property_reference_checks_declaration() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class B { public function __construct(public int $k = 0) {} }
class Q { public int|string $u = 0; public ?B $o = null; public float $f = 0.0; public ?int $ni = null; }
function refused(string $data) {
    try { unserialize($data); echo "accepted\n"; } catch (TypeError $x) { echo $x->getMessage(), "\n"; }
}
function run() {
    $d = unserialize('a:2:{i:0;i:3;i:1;O:1:"Q":1:{s:1:"f";R:2;}}');
    var_dump($d[0], $d[1]->f); $d[0] = 7; var_dump($d[1]->f);
    $d = unserialize('a:2:{i:0;N;i:1;O:1:"Q":1:{s:2:"ni";R:2;}}');
    $d[0] = 5; var_dump($d[1]->ni);
    $o = unserialize('O:1:"Q":2:{s:1:"u";i:1;s:2:"ni";R:2;}');
    $o->u = 9; var_dump($o->ni); $o->ni = 3; var_dump($o->u);
    $d = unserialize('a:2:{i:0;O:1:"B":1:{s:1:"k";i:4;}i:1;O:1:"Q":1:{s:1:"o";R:2;}}');
    $d[0] = null; var_dump($d[1]->o);
    try { $d[0] = new Q; } catch (TypeError $x) { echo $x->getMessage(), "\n"; }
    try { $d[0] = 5; } catch (TypeError $x) { echo $x->getMessage(), "\n"; }
    refused('a:2:{i:0;s:1:"x";i:1;O:1:"Q":1:{s:2:"ni";R:2;}}');
    refused('a:2:{i:0;O:1:"Q":0:{}i:1;O:1:"Q":1:{s:1:"o";R:2;}}');
    refused('O:1:"Q":1:{s:1:"o";O:1:"Q":0:{}}');
}
run();
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "float(3)\nfloat(3)\nfloat(7)\nint(5)\nint(9)\nint(3)\nNULL\n\
         Cannot assign Q to reference held by property Q::$o of type ?B\n\
         Cannot assign int to reference held by property Q::$o of type ?B\n\
         Cannot assign string to property Q::$ni of type ?int\n\
         Cannot assign Q to property Q::$o of type ?B\n\
         Cannot assign Q to property Q::$o of type ?B\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `declare(strict_types=1)` governs writes into an array entry that `R:` shares with a
/// typed property: a numeric string is refused, and an int still widens into a float.
#[test]
fn test_unserialize_typed_property_reference_honors_strict_types() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
declare(strict_types=1);
class P { public int $n = 0; public float $f = 0.0; }
function run() {
    $e = unserialize('a:2:{i:0;i:5;i:1;O:1:"P":1:{s:1:"n";R:2;}}');
    try { $e[0] = "42"; echo "accepted\n"; } catch (TypeError $x) { echo $x->getMessage(), "\n"; }
    var_dump($e[1]->n);
    $f = unserialize('a:2:{i:0;d:1.5;i:1;O:1:"P":1:{s:1:"f";R:2;}}');
    $f[0] = 3; var_dump($f[1]->f);
}
run();
"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "Cannot assign string to reference held by property P::$n of type int\nint(5)\nfloat(3)\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an `R:` that would convert the value a typed property already holds raises PHP's
/// incompatible-properties `TypeError`, while the other order refuses the float as PHP does.
#[test]
fn test_unserialize_reference_refuses_converting_a_held_value() {
    let out = compile_and_run(
        r#"<?php
class P { public int $n = 0; public float $f = 0.0; }
class U { public int|float $n = 0; public ?float $f = null; }
class Q { public float $f = 0.0; public int $n = 0; }
foreach (['O:1:"P":2:{s:1:"n";i:1;s:1:"f";R:2;}', 'O:1:"U":2:{s:1:"n";i:1;s:1:"f";R:2;}', 'O:1:"Q":2:{s:1:"f";i:1;s:1:"n";R:2;}'] as $data) {
    try { unserialize($data); echo "decoded\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
try { unserialize('O:1:"Q":2:{s:1:"f";d:2;s:1:"n";d:2;}'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$array = unserialize('a:2:{i:0;i:1;i:1;R:2;}');
var_dump($array[1]);
"#,
    );
    assert_eq!(out, "Reference with value of type int held by property P::$n of type int is not compatible with property P::$f of type float\nReference with value of type int held by property U::$n of type int|float is not compatible with property U::$f of type ?float\nCannot assign float to property Q::$n of type int\nCannot assign float to property Q::$n of type int\nint(1)\n");
}

/// Verifies a `mixed` property sharing a reference with a `float` one refuses the writes that
/// would convert the value, and that decoding such a pair from an int raises too.
#[test]
fn test_unserialize_reference_counts_a_mixed_property_as_a_type_source() {
    let out = compile_and_run(
        r#"<?php
class M { public mixed $n = 0; public float $f = 0.0; }
$s = unserialize('O:1:"M":2:{s:1:"n";d:1;s:1:"f";R:2;}');
try { $s->f = 2; var_dump($s); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $s->n = 3; var_dump($s); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
function set(mixed &$v) { $v = 4; }
try { set($s->n); var_dump($s); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { unserialize('O:1:"M":2:{s:1:"n";i:1;s:1:"f";R:2;}'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "object(M)#1 (2) {\n  [\"n\"]=>\n  &float(2)\n  [\"f\"]=>\n  &float(2)\n}\nCannot assign int to reference held by property M::$n of type mixed and property M::$f of type float, as this would result in an inconsistent type conversion\nCannot assign int to reference held by property M::$n of type mixed and property M::$f of type float, as this would result in an inconsistent type conversion\nReference with value of type int held by property M::$n of type mixed is not compatible with property M::$f of type float\n");
}

/// Verifies a property unset out of a shared reference is checked against its own type only,
/// not against the properties still holding the reference.
#[test]
fn test_unset_shared_property_takes_its_own_declaration_again() {
    let out = compile_and_run(
        r#"<?php
class P { public int|string $wide = 0; public int $n = 0; public float|string $f = ""; }
function attempt(Closure $c) { try { $c(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
foreach (['wide', 'n'] as $which) {
    $p = unserialize('a:2:{i:0;O:1:"P":2:{s:4:"wide";i:1;s:1:"n";R:3;}i:1;R:3;}');
    $o = $p[0];
    $p[1] = 5;
    if ($which === 'wide') {
        unset($o->wide);
        attempt(function () use ($o) { $o->wide = "text"; var_dump($o->wide, $o->n); });
        attempt(function () use ($o) { $o->n = "x"; });
    } else {
        unset($o->n);
        attempt(function () use ($o) { $o->n = "text"; });
        attempt(function () use ($o) { $o->n = "12"; var_dump($o->wide, $o->n); });
    }
}
"#,
    );
    assert_eq!(out, "string(4) \"text\"\nint(5)\nCannot assign string to property P::$n of type int\nCannot assign string to property P::$n of type int\nint(5)\nint(12)\n");
}

/// Verifies a strict file's write through `[&$p->n]` is refused even after a weak file wrote the
/// property, in a program that never calls `unserialize()`.
#[test]
fn test_array_entry_of_typed_property_honors_strict_types_without_unserialize() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
include 'strict.php';
class P { public int $n = 1; }
function write(mixed $value, P $p): void { $p->n = $value; }
$p = new P;
write("3", $p);
refuse($p);
"#,
            ),
            (
                "strict.php",
                r#"<?php
declare(strict_types=1);
function refuse(P $p): void {
    $a = [&$p->n];
    try { $a[0] = "2"; echo "converted "; } catch (TypeError $e) { echo "TypeError "; }
    echo $p->n;
}
"#,
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "TypeError 3");
}
