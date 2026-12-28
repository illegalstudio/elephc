//! Purpose:
//! Heap balance of runtime-typed arguments bound to nullable, union, class, `array`,
//! `iterable` and variadic parameters, accepted, converted and refused.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A binding returns an owned cell next to the caller's own argument, so both the accepting
//!   and the refusing path must release what they own, on direct calls and through callables.
//! - Each fixture loops, so one lost reference per call shows up as live blocks at exit.

use crate::support::*;

/// Declarations shared by the fixtures, and a runner that counts accepted and refused calls.
const DECLARATIONS: &str = r#"<?php
class P { public function __construct(public int $i) {} }
class S { public function __toString(): string { return str_repeat("s", 20); } }
function m(mixed $v): mixed { return $v; }
function ni(?int $p) { return $p; }
function ns(?string $p) { return $p; }
function ua(int|array $p) { return $p; }
function pn(?P $p) { return $p; }
function it(iterable $p) { return 1; }
function vs(string ...$m) { return 1; }
function vp(P ...$m) { return 1; }
function va(int $a, array ...$m) { return 1; }
function two(?string $a, ?int $b) { return 1; }
"#;

/// Runs `calls` several times with heap debugging and asserts the counts and a clean heap.
fn assert_balanced(calls: &[&str], accepted: usize, refused: usize) {
    let mut source = format!("{DECLARATIONS}$ok = 0; $no = 0;\nfor ($i = 0; $i < 4; $i++) {{\n");
    for call in calls {
        source.push_str(&format!(
            "    try {{ {call}; $ok++; }} catch (TypeError $e) {{ unset($e); $no++; }}\n"
        ));
    }
    source.push_str("}\necho $ok, ' ', $no;\n");
    let out = compile_and_run_with_heap_debug(&source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, format!("{} {}", accepted * 4, refused * 4), "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Direct calls release the argument and the bound cell once each, whether the value binds
/// unchanged, is converted, or is refused after an earlier parameter was converted.
#[test]
fn test_direct_calls_balance_bound_arguments() {
    assert_balanced(
        &[
            r#"ni(m("5"))"#, r#"ns(m(new S))"#, r#"ns(m(str_repeat("z", $i + 3)))"#,
            r#"ua(m([1, $i]))"#, r#"pn(m(new P($i)))"#, r#"it(m([1, $i]))"#,
            r#"two(m(new S), m("5"))"#, r#"vp(m(new P(1)), m(new P(2)))"#, r#"va(1, m([$i]), [3])"#,
            r#"ni(m([$i]))"#, r#"ns(m([$i]))"#, r#"ua(m(new P(1)))"#, r#"pn(m(new S))"#,
            r#"it(m(new S))"#, r#"two(m(new S), m("zz"))"#, r#"vs(m("a" . $i), m([$i]))"#,
            r#"vp(m(new P(1)), m(new S))"#, r#"va(1, m([$i]), m("q"))"#,
        ],
        9,
        9,
    );
}

/// Calls through a runtime callable name balance the same bindings in the descriptor invoker.
#[test]
fn test_callable_calls_balance_bound_arguments() {
    assert_balanced(
        &[
            r#"call_user_func(m("ns"), m(new S))"#, r#"call_user_func(m("ua"), [$i])"#,
            r#"call_user_func(m("pn"), new P(1))"#, r#"call_user_func(m("it"), [$i])"#,
            r#"call_user_func(m("vs"), "a" . $i, 5)"#,
            r#"call_user_func(m("vp"), new P(1), new P(2))"#,
            r#"call_user_func(m("two"), m(new S), "5")"#,
            r#"call_user_func_array(m("ns"), ["p" => "a" . $i])"#,
            r#"call_user_func(m("ns"), [$i])"#, r#"call_user_func(m("ua"), new P(1))"#,
            r#"call_user_func(m("pn"), new S)"#, r#"call_user_func(m("it"), new S)"#,
            r#"call_user_func(m("vs"), "a" . $i, [$i])"#,
            r#"call_user_func(m("vp"), new P(1), new S)"#,
            r#"call_user_func(m("va"), 1, "q")"#, r#"call_user_func(m("two"), m(new S), "zz")"#,
        ],
        8,
        8,
    );
}

/// A named variadic element refused after an earlier one was bound releases the collector.
#[test]
fn test_refused_named_variadic_element_releases_the_collector() {
    assert_balanced(&[r#"vs(k: m("a" . $i), l: m([$i]))"#], 0, 1);
}

/// Objects bound to a class-typed variadic, nullable or plain parameter are destroyed when the
/// call returns, not when the caller's frame ends.
#[test]
fn test_bound_objects_are_destroyed_when_the_call_returns() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class D { public function __construct(public int $i) {} public function __destruct() { echo "d", $this->i; } }
function m(mixed $v): mixed { return $v; }
function vd(D ...$p) { echo count($p); }
function one(D $p) { echo 1; }
function on(?D $p) { echo 1; }
vd(m(new D(5)), m(new D(6))); echo "|";
one(m(new D(7))); echo "|";
on(m(new D(8))); echo "|";
call_user_func(m('vd'), new D(9), new D(3)); echo "|";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "2d5d6|1d7|1d8|2d9d3|", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
