//! Purpose:
//! End-to-end coverage for boxed values written to typed properties, under `strict_types` and not.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected value is PHP's stdout. Values are picked at runtime so the checker cannot
//!   decide the write.

use super::*;

/// Under `strict_types`, direct, static, runtime-name, unknown-receiver and compound writes refuse
/// a value of another type, keeping the property, and still widen `int` to `float`.
#[test]
fn test_strict_property_writes_refuse_other_types() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
declare(strict_types=1);
class C { public int $i = 0; public float $f = 0.5; public string $s = "a"; public static int $n = 0; }
function t(callable $write) { try { $write(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
function any(mixed $o, mixed $v) { $o->i = $v; }
$v = $argc > 0 ? "5" : 1;
$seven = $argc > 0 ? 7 : "a";
$c = new C();
t(function() use ($c, $v) { $c->i = $v; });
t(function() use ($v) { C::$n = $v; });
t(function() use ($c, $v) { $name = $v > 0 ? "f" : "i"; $c->$name = $v; });
t(function() use ($c, $v) { any($c, $v); });
t(function() use ($c, $v) { any($c, $v); });
t(function() use ($c, $v) { $c->i += $v; });
t(function() use ($c, $seven) { $c->s = $seven; });
t(function() use ($c, $seven) { $c->f = $seven; });
var_dump($c->i, C::$n, $c->s, $c->f);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "Cannot assign string to property C::$i of type int\n",
            "Cannot assign string to property C::$n of type int\n",
            "Cannot assign string to property C::$f of type float\n",
            "Cannot assign string to property C::$i of type int\n",
            "Cannot assign string to property C::$i of type int\n",
            "Cannot assign int to property C::$s of type string\n",
            "int(5)\nint(0)\nstring(1) \"a\"\nfloat(7)\n",
        ),
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Without `strict_types`, a static property converts a numeric string and refuses any other
/// string, as an instance property does.
#[test]
fn test_weak_static_property_write_checks_boxed_values() {
    let out = compile_and_run(
        r#"<?php
class C { public static int $n = 0; }
function value(mixed $v): mixed { return $v; }
foreach (["5", "x"] as $text) {
    $v = value($text);
    try { C::$n = $v; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    var_dump(C::$n);
}
"#,
    );
    assert_eq!(out, "int(5)\nCannot assign string to property C::$n of type int\nint(5)\n");
}

/// Under `strict_types`, a `false` union member admits `false` from a boxed value and refuses
/// `true` instead of converting it to the union's other member.
#[test]
fn test_strict_false_union_refuses_true() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
declare(strict_types=1);
class P { public string|false $s = "a"; public static int|false $i = 0; }
function any(mixed $v): mixed { return $v; }
function run() {
    $p = new P();
    foreach ([false, true] as $v) {
        try { $p->s = any($v); var_dump($p->s); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        try { P::$i = any($v); var_dump(P::$i); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    }
}
run();
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(false)\nbool(false)\nCannot assign true to property P::$s of type string|false\n\
         Cannot assign true to property P::$i of type int|false\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
