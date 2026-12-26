//! Purpose:
//! End-to-end tests for compiled writes through a variable that `eval()` bound by reference:
//! declared types of the properties sharing it, earlier statements of a loop, and names the
//! function only defines afterwards.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Expected texts are PHP's output for the same program.
//! - A reference that outlives the fragment is owned by every name, so each program also has to
//!   leave a clean heap.

use crate::support::*;

/// Runs `source` with heap diagnostics and checks its output and that nothing leaks.
fn assert_clean_output(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A compiled write through a variable bound to a typed property converts like a write to the
/// property, or throws PHP's `TypeError` and changes nothing.
#[test]
fn test_eval_bound_typed_property_checks_compiled_writes() {
    assert_clean_output(r#"<?php
class P {}
class T { public int $n = 1; public array $a = [1]; public ?P $p = null; public float $f = 1.5; public int|string $u = 1; public ?int $m = 1; }
function put(&$p) { $p = "no"; }
function f() {
  $o = new T;
  $v = 0; eval('$v = &$o->n;');
  $v = "42"; var_dump($o->n); $v++; $v += 2; $v .= "7"; var_dump($o->n);
  try { $v = "abc"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  try { put($v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  $c = function () use (&$v) { $v = "99"; }; $c(); var_dump($o->n);
  foreach (["7", "8"] as $v) {} $r = ($v = "44"); --$v; var_dump($r, $o->n);
  $a = 0; eval('$a = &$o->a;'); $a[] = 5; echo json_encode($o->a), "\n";
  try { $a = "x"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  $p = 0; eval('$p = &$o->p;'); try { $p = new T; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  $p = new P; echo get_class($o->p), "\n";
  $g = 0; eval('$g = &$o->f;'); $g = 3; var_dump($o->f);
  $u = 0; eval('$u = &$o->u;'); $u = true; var_dump($o->u);
  $x = 9; eval('$o->n = &$x; $o->m = &$x;'); $x = "12"; var_dump($o->n, $o->m);
  try { $x = null; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  try { $x = [1]; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } var_dump($x);
}
f();
"#, "int(42)\nint(457)\nCannot assign string to reference held by property T::$n of type int\n\
Cannot assign string to reference held by property T::$n of type int\nint(99)\nint(44)\nint(43)\n[1,5]\n\
Cannot assign string to reference held by property T::$a of type array\n\
Cannot assign T to reference held by property T::$p of type ?P\nP\nfloat(3)\nint(1)\nint(12)\nint(12)\n\
Cannot assign null to reference held by property T::$n of type int\n\
Cannot assign array to reference held by property T::$n of type int\nint(12)\n");
}

/// The same holds for typed static properties, classes the fragment declares, program globals and
/// a fragment whose source is only known at run time.
#[test]
fn test_eval_bound_typed_statics_and_globals_check_compiled_writes() {
    assert_clean_output(r#"<?php
class T { public int $n = 1; public static int $i = 3; public static array $l = []; public static int $w = 1; }
function s() {
  $v = 0; eval('$v = &T::$i;'); $v = "4"; $v++; var_dump(T::$i);
  try { $v = "abc"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  $l = 0; eval('$l = &T::$l;'); try { $l = 4; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
function d() {
  $v = 0; $w = 0; eval('class Ev { public int $n = 1; public static ?int $z = null; } $q = new Ev; $v = &$q->n; $w = &Ev::$z;');
  $v = "77"; eval('var_dump($q->n);'); try { $v = "abc"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
  try { $w = []; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
function r($code) { $x = 4; eval($code); try { $x = [1]; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } $x = "31"; var_dump(T::$w); }
function k(T $o) { $v = 0; eval('$v = &$o->n;'); return function () use (&$v) { $v = "zz"; }; }
s(); d(); r('T::$w = &$x;');
$o = new T; $c = k($o); try { $c(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$g = 0; eval('$g = &$o->n;'); $g = "8"; $g++; var_dump($o->n);
try { $g = "abc"; } catch (TypeError $e) { echo $e->getMessage(), " ", $e->getLine(), "\n"; } var_dump($g);
"#, "int(5)\nCannot assign string to reference held by property T::$i of type int\n\
Cannot assign int to reference held by property T::$l of type array\nint(77)\n\
Cannot assign string to reference held by property Ev::$n of type int\n\
Cannot assign array to reference held by property Ev::$z of type ?int\n\
Cannot assign array to reference held by property T::$w of type int\nint(31)\n\
Cannot assign string to reference held by property T::$n of type int\nint(9)\n\
Cannot assign string to reference held by property T::$n of type int 18\nint(9)\n");
}

/// `strict_types` of the compiled file decides the conversion of its writes.
#[test]
fn test_eval_bound_typed_property_follows_the_writers_strict_types() {
    assert_clean_output(r#"<?php
declare(strict_types=1);
class T { public int $n = 1; public float $f = 1.0; }
function a() {
  $o = new T; $v = 0; eval('$v = &$o->n;');
  try { $v = "5"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } $v = 6; var_dump($o->n);
  $g = 0; eval('$g = &$o->f;'); $g = 3; var_dump($o->f);
}
a();
"#, "Cannot assign string to reference held by property T::$n of type int\nint(6)\nfloat(3)\n");
}

/// On the next iteration, statements before the `eval()` write through the reference it made.
#[test]
fn test_eval_references_reach_earlier_statements_of_a_loop() {
    assert_clean_output(r#"<?php
function a() { $h = 10; $g = 0; for ($i = 0; $i < 3; $i++) { if ($i > 0) { $g++; echo "$g $h\n"; } eval('$g = &$h;'); } }
function b($code) { $n = 0; $s = ""; do { $s .= "x"; if ($n > 0) { $t .= "y"; echo $s, " ", $t, "\n"; } eval($code); $n++; } while ($n < 3); }
function c() { $x = 1; $i = 0; while ($i < 3) { foreach ([1, 2] as $j) { $x += $j; if ($i || $j > 1) { $y++; } eval('$y = &$x;'); } $i++; } var_dump($x, $y); }
function d() { $l = [1, 2]; for ($i = 0; $i < 3; $i++) { $l[] = $i; if ($i) { $z[] = 9; } eval('$z = &$l;'); } echo json_encode($l), "\n"; }
function e() { $b = 0; for ($i = 0; $i < 3; $i++) { $b = $i ? 2 : 1; if ($i) { echo $a; } eval('$a = &$b;'); $b = $i ? 12 : 10; echo $a, " "; unset($b); } echo "\n"; }
function g() { $a = 1; $b = 0; for ($i = 0; $i < 3; $i++) { if ($i) { $b++; yield $a; } eval('$b = &$a;'); } }
a(); b('$t = &$s;'); c(); d(); e();
foreach (g() as $v) { echo $v; } echo "\n";
$g = 0; $h = 1; for ($i = 0; $i < 3; $i++) { if ($i) { $g++; echo $g, $h, "\n"; } eval('$g = &$h;'); }
"#, "11 11\n12 12\nxxy xxy\nxxyxy xxyxy\nint(15)\nint(15)\n[1,2,0,1,9,2,9]\n10 1012 1212 \n23\n22\n33\n");
}

/// A name first defined after the `eval()` joins the reference the fragment made to it, also when
/// both names were undefined.
#[test]
fn test_eval_references_to_names_defined_later() {
    assert_clean_output(r#"<?php
function a() { eval('$a = &$later;'); $later = 5; echo $a, "\n"; $a = 7; echo $later, "\n"; }
function b($code) { eval($code); $later = 5; echo $a, "\n"; $a = 7; echo $later, "\n"; }
function c() { eval('$y = &$x; $p = &$q;'); $x = 3; $q = 4; echo $y, $p, "\n"; $y = 8; echo $x, $q, "\n"; }
function d($code) { eval($code); $arr[1] = 6; echo $s, "\n"; $s = 7; echo $arr[1], "\n"; }
function e() { eval('$z = [&$later];'); $later = 5; echo $z[0], "\n"; }
function f() { eval('$b = &$a;'); eval('$c = &$b;'); $a = "s"; echo $a, $b, $c, "\n"; unset($b); $b = 4; echo $a, $c, "\n"; }
a(); b('$a = &$later;'); c(); d('$s = &$arr[1];'); e(); f();
eval('$m = &$n;'); $n = 5; echo $m, "\n"; $m = 7; echo $n, "\n";
"#, "5\n7\n5\n7\n34\n84\n6\n7\n5\nsss\nss\n5\n7\n");
}

/// A compiled `unset()` of a referenced variable leaves the name undefined for later fragments.
#[test]
fn test_eval_after_compiled_unset_of_a_reference() {
    assert_clean_output(r#"<?php
function a() { $y = 0; $x = 1; eval('$y = &$x;'); unset($x); eval('echo isset($x) ? 1 : 0;'); eval('$y = 7;'); echo $y, "\n"; }
function b() { for ($i = 0; $i < 3; $i++) { eval('$y = &$x; $x = "v$i";'); echo $x, $y, " "; unset($x, $y); eval('echo isset($x) ? 1 : 0;'); } echo "\n"; }
a(); b();
"#, "07\nv0v0 0v1v1 0v2v2 0\n");
}
