//! Purpose:
//! Integration tests for the return type of a closure whose body wraps a call in `@`, a ternary,
//! `??` or `match`. EIR lowering re-derives a closure signature from the body and did not look
//! through those wrappers the way the checker does, so `fn() => @filesize($p)` returned the
//! syntactic `int` and lost the `false` of the checked `int|false`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected values are real `php` 8.5 output for the same fixture, with stderr discarded
//!   because php warns about the NUL byte for an unsuppressed call.

use crate::support::*;

/// A closure whose body is an @-suppressed int|false builtin, alone or inside a ternary, ??, match or parentheses.
#[test]
fn test_closure_returning_a_suppressed_or_joined_builtin_call_keeps_false() {
    let out = compile_and_run(
        r#"<?php
$bad = "/etc/hosts" . chr(0) . ($argc > 5 ? "x" : ".png");
$f = fn() => @filesize($bad);
var_dump($f());
$h = fn() => @filemtime("/nonexistent-" . $argc);
var_dump($h());
var_dump(@filesize($bad));
$p = $bad;
$c = function () use ($p) { return @filesize($p); };
var_dump($c());
$t = fn() => $argc > 0 ? @filesize($bad) : 5;
var_dump($t());
$n = fn() => @filesize($bad) ?? 7;
var_dump($n());
$m = fn() => match (true) { $argc > 0 => @filesize($bad), default => 5 };
var_dump($m());
$k = fn() => (@filesize($bad));
var_dump($k());
function probe(string $label, callable $f) { $r = $f(); echo $label, ": ", var_export($r, true), "\n"; }
probe('filesize', fn() => @filesize($bad));
probe('filemtime', fn() => @filemtime($bad));
"#,
    );
    assert_eq!(
        out,
        r#"bool(false)
bool(false)
bool(false)
bool(false)
bool(false)
bool(false)
bool(false)
bool(false)
filesize: false
filemtime: false
"#
    );
}

