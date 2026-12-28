//! Purpose:
//! End-to-end tests for undefined local variables passed as call arguments inside `eval()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - A by-value parameter reads its argument, so PHP warns once; a by-reference one binds it silently.
//! - Each argument uses its own variable, so a missing or repeated warning names the failing form.

use crate::support::*;

/// Declarations shared by the fixtures: compiled callees, then eval-declared ones.
const DECLARATIONS: &str = r#"<?php
function ntake($v) {} function nzero() {} function nref(&$r) { $r = 1; }
class P { function __construct($v = 1) {} function m($v) {} static function s($v) {}
  function r(&$v) { $v = 1; } static function sr(&$v) { $v = 1; } }
class PR { function __construct(&$v) { $v = 1; } }
$nclosure = function ($v) {}; $nrefclosure = function (&$v) { $v = 1; };
eval('function take($v) {} function zero() {} function rest(...$v) {}
function fill(&$r) { $r = 5; } function refrest($a, &...$v) {}
class K { function __construct($v = 1) {} function m($v) {} static function s($v) {}
  function r(&$v) { $v = 1; } static function sr(&$v) { $v = 1; }
  function inner() { $this->m($i1); self::m($i2); static::s($i3); $n = new self($i4); } }
class KC extends K { function __construct($v) { parent::__construct($i5); } }
class KR { function __construct(&$v) { $v = 1; } }
class M { function __call($n, $a) {} static function __callStatic($n, $a) {} }
class I { function __invoke($v) {} }
class Q extends P {} class QR extends PR {}
$f = function($v) {}; $k = new K; $m = "m"; $z = new P;');
"#;

/// Runs one fragment after the shared declarations and returns its stdout and stderr together.
fn run(fragment: &str) -> String {
    let output = compile_and_run_capture(&format!("{DECLARATIONS}eval('{fragment}');"));
    let all = format!("{}{}", output.stdout, output.stderr);
    assert!(output.success, "{all}");
    all
}

/// Asserts that every numbered variable warned exactly once and that nothing else did.
fn assert_warns_once(all: &str, names: &[(&str, usize)]) {
    let mut expected = 0;
    for (prefix, count) in names {
        for index in 1..=*count {
            let warning = format!("Undefined variable ${prefix}{index} ");
            assert_eq!(all.matches(&warning).count(), 1, "{prefix}{index}: {all}");
        }
        expected += count;
    }
    assert_eq!(all.matches("Undefined variable").count(), expected, "{all}");
}

/// Eval-declared functions, methods, constructors and closures warn once per by-value argument.
#[test]
fn test_eval_undefined_argument_warns_once_for_eval_callees() {
    let all = run(r#"take($a1); take(v: $a2); take(0, $a3); zero($a4); rest(1, $a5); rest(x: $a6);
$n = "take"; $n($a7); $h = take(...); $h($a8);
$k->m($a9); $k->m(v: $a10); $k->m(0, $a11); $k?->m($a12); $k->$m($a13);
K::s($a14); K::s(0, $a15); $c = "K"; $c::s($a16);
$o = new K($a17); $o = new K(v: $a18); $o = new K(0, $a19); $o = new $c($a20);
$o = new class($a21) { function __construct($v) {} };
$f($a22); $f(0, $a23); $f(v: $a24); (function($v) {})($a25); $f->__invoke($a26); $f->call($k, $a27);
$j = [$k, "m"]; $j($a28); $i = new I; $i($a29); $k2 = $k->m(...); $k2($a30);
$q = new M; $q->zip($a31); M::zap($a32);
$k->inner(); $o = new KC(1);"#);
    assert_warns_once(&all, &[("a", 32), ("i", 5)]);
}

/// Compiled callees called from eval, inherited ones and builtins reached by name warn once too.
#[test]
fn test_eval_undefined_argument_warns_once_for_native_callees() {
    let all = run(r#"ntake($b1); ntake(v: $b2); ntake(0, $b3); nzero($b4); $n = "ntake"; $n($b5);
$o = new P($b6); $z->m($b7); P::s($b8); $nclosure($b9);
$q = new Q($b10); $q->m($b11); Q::s($b12);
$n = "strlen"; $n($b13); $n = "max"; $n(1, $b14);"#);
    assert_warns_once(&all, &[("b", 14)]);
}

/// By-reference parameters bind an undefined variable without a warning, and so does a variable
/// that a `global` statement declared.
#[test]
fn test_eval_undefined_argument_is_silent_by_reference() {
    let all = run(r#"fill($r1); fill(r: $r2); refrest(1, $r3, $r4); refrest(1, z: $r5);
$k->r($r6); K::sr($r7); $o = new KR($r8); $w = function(&$v) { $v = 1; }; $w($r9); $w->__invoke($r10);
$n = "fill"; $n($r11); $h = fill(...); $h($r12);
nref($r13); $z->r($r14); P::sr($r15); $o = new PR($r16); $nrefclosure($r17); $n = "nref"; $n($r18);
$q = new Q; $q->r($r19); Q::sr($r20); $o = new QR($r21);
$n = "sscanf"; $n("1", "%d", $r22);
function declared() { global $nothing; take($nothing); } declared();
take($r1); echo "r1=", $r1, " r20=", $r20;"#);
    assert_warns_once(&all, &[]);
    assert!(all.contains("r1=5 r20=1"), "{all}");
}

/// The warning reaches a user error handler before the callee runs.
#[test]
fn test_eval_undefined_argument_warning_precedes_the_call() {
    let all = run(r#"function loud($v) { echo $v === null ? "null" : "x"; }
set_error_handler(function($no, $message) { echo "[", $message, "]"; return true; });
loud($undef);"#);
    assert!(all.contains("[Undefined variable $undef]null"), "{all}");
}
