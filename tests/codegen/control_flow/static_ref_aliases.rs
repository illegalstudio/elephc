//! Purpose:
//! Regressions for rebinding a referenced `static` local's name by reference: the name
//! detaches from the static's boxed cell and aliases typed storage (a typed property, a typed
//! by-reference parameter) or a `global` name aliases the static while the program's global
//! keeps its value, exactly as php-src does.
//!
//! Called from:
//! - The control-flow codegen integration harness.
//!
//! Key details:
//! - The static's symbol keeps its cell for the next call after the name detaches (#3328).

use super::*;

/// A referenced static rebound to a typed property aliases that property's cell.
#[test]
fn static_name_rebound_to_typed_property_detaches_and_aliases() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class O { public string $p = "p"; }
function a() { static $n = 0; $o = new O; $n = &$o->p; $n .= "!"; return $o->p; }
echo a(), a(), "\n";
"#);
    assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
    assert_eq!(out.stdout, "p!p!\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A referenced static rebound to a typed by-reference parameter aliases the parameter's cell.
#[test]
fn static_name_rebound_to_typed_by_ref_param_detaches_and_aliases() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function b(string &$x) { static $n = 0; $n = &$x; $n .= "!"; }
$s = "s"; b($s); echo $s, "\n";
function c(int &$x) { static $n = 0; $n = &$x; $n = 42; }
$i = 1; c($i); echo $i, "\n";
"#);
    assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
    assert_eq!(out.stdout, "s!\n42\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `global $w; $w = &$n;` makes the local `$w` alias the static; the program's `$w` is unchanged.
#[test]
fn global_name_rebound_to_static_detaches_from_program_global() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function c() { static $n = 0; global $w; $w = &$n; $w = 5; return $n; }
$w = 1; echo c(), c(), "|", $w, "\n";
"#);
    assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
    assert_eq!(out.stdout, "55|1\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Writes through the detached alias land in the typed storage, read back through both names.
#[test]
fn detached_static_alias_writes_are_visible_through_both_names() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class O { public string $p = "p"; public int $q = 7; }
function a() { static $n = 0; $o = new O; $n = &$o->p; $n = "x"; return [$n, $o->p]; }
[$x, $p] = a(); echo $x, "|", $p, "\n";
function b() { static $m = 0; $o = new O; $m = &$o->q; $m = 42; return $o->q; }
echo b(), "\n";
"#);
    assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
    assert_eq!(out.stdout, "x|x\n42\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `unset()` on the detached name keeps the aliased storage and the static's cell intact.
#[test]
fn unset_of_detached_static_name_keeps_both_storages() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class O { public string $p = "p"; }
function a() { static $n = 5; $o = new O; $n = &$o->p; unset($n); return $o->p; }
echo a(), a(), "\n";
function v() { static $n = 0; $n++; return $n; }
echo v(), v(), v(), "\n";
"#);
    assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
    assert_eq!(out.stdout, "pp\n123\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
