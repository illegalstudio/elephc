//! Purpose:
//! `Generator::send` (int and Mixed payloads routed through the resume sent_value slot) and `Generator::throw` (exception injection into the caller catch).
//!
//! Called from:
//!  - `cargo test` via the integration test harness; aggregated under
//!    `tests::codegen::generators` in `tests/codegen/generators/mod.rs`.
//!
//! Key details:
//!  - Exercises the frame `sent_value` ownership transfer and the runtime
//!    throw path that terminates the generator before unwinding.

use crate::support::*;

/// Guards issue #355: throwing into a suspended generator runs its finally block once.
#[test]
fn test_generator_throw_runs_finally_without_catch_regression() {
    let out = compile_and_run(
        r#"<?php
function g() {
    try { yield 1; }
    finally { echo 'F'; }
}
$g = g();
$g->rewind();
try { $g->throw(new Exception('x')); }
catch (Exception $e) { echo ':', $e->getMessage(); }
"#,
    );
    assert_eq!(out, "F:x");
}

/// Guards nested finally ordering when a throw enters a suspended generator.
#[test]
fn test_generator_throw_runs_nested_finally_regression() {
    let out = compile_and_run(
        r#"<?php
function g() {
    try {
        try { yield 1; }
        finally { echo 'I'; }
    } finally { echo 'O'; }
}
$g = g();
$g->rewind();
try { $g->throw(new Exception('x')); }
catch (Exception $e) { echo ':', $e->getMessage(); }
"#,
    );
    assert_eq!(out, "IO:x");
}

/// Verifies `Generator::send(int)` routes the payload into a `YieldAssign` resume,
/// which unboxes the `sent_value` slot back to `int` and assigns it to the LHS local.
/// PHP: `send(100)` makes `$a = yield 1` resolve to `$a = 100` on resume.
#[test]
fn test_generator_send_int_arg_routes_into_yield_assign() {
    // `Generator::send($v)` stashes the boxed Mixed pointer in the
    // sent_value slot; the YieldAssign resume path unboxes it back to an
    // int and stores it into the assignment LHS local. Subsequent
    // `current()` reflects whatever the generator yields after that.
    let out = compile_and_run(
        r#"<?php
function echoer() {
    $a = yield 1;
    $b = yield $a;
    yield $b;
}
$g = echoer();
$g->rewind();
echo $g->current(); echo " ";
$g->send(100);
echo $g->current(); echo " ";
$g->send(200);
echo $g->current();
"#,
    );
    assert_eq!(out, "1 100 200");
}

/// Verifies bare `yield` (no expression) consumes `send()` value into the assignment
/// LHS local without requiring an explicit `yield <expr>` on the right side.
/// PHP: `yield` with no value still writes the sent value to `$x`.
#[test]
fn test_generator_bare_yield_assignment_consumes_send_value() {
    let out = compile_and_run(
        r#"<?php
function gen() {
    $x = yield;
    yield $x;
}
$g = gen();
$g->rewind();
$g->send(7);
echo $g->current();
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies the `sent_value` slot is cleared after a plain `next()` resume that does
/// not assign the yield. A subsequent `current()` sees PHP null, which echoes as an
/// empty string.
#[test]
fn test_generator_send_value_is_cleared_after_plain_resume() {
    let out = compile_and_run(
        r#"<?php
function gen() {
    yield 1;
    yield 2;
    $x = yield 3;
    yield $x;
}
$g = gen();
$g->rewind();
$g->send(99);
$g->next();
$g->next();
echo $g->current();
"#,
    );
    assert_eq!(out, "");
}

/// Verifies `Generator::throw($exc)` sets TERMINATED, publishes the exception in the
/// global slot, and tail-calls the unwinder so the caller's `catch` block receives it.
/// PHP: `throw` terminates the generator before unwinding and the exception propagates
/// to the enclosing `try/catch` in the caller.
#[test]
fn test_generator_throw_propagates_to_caller_catch() {
    // `Generator::throw($exc)` sets TERMINATED, publishes the exception
    // in the global slot, and tail-calls the unwinder; the catch in the
    // caller picks it up.
    let out = compile_and_run(
        r#"<?php
function gen() {
    yield 1;
    yield 2;
}
try {
    $g = gen();
    $g->rewind();
    echo $g->current();
    echo " ";
    $g->throw(new Exception("boom"));
    echo "unreachable";
} catch (Exception $e) {
    echo "caught: ";
    echo $e->getMessage();
}
"#,
    );
    assert_eq!(out, "1 caught: boom");
}

/// Issue #329: `Generator::throw($exc)` must resume the generator and raise the
/// exception at the suspended `yield` so a `try/catch` *inside* the generator body
/// can handle it, instead of terminating the generator and propagating to the caller.
/// PHP 8.4 prints `in,boom,done`.
#[test]
fn test_generator_throw_enters_internal_catch() {
    let out = compile_and_run(
        r#"<?php
function g() {
    try {
        yield 1;
    } catch (Exception $e) {
        echo "in,", $e->getMessage();
    }
}
$g = g();
$g->current();
$g->throw(new Exception("boom"));
echo ",done";
"#,
    );
    assert_eq!(out, "in,boom,done");
}

/// Issue #329: after an injected exception is caught inside the generator, execution
/// resumes to the next `yield` and `throw()` returns that next yielded value.
/// PHP 8.4 prints `1|boom2|2`.
#[test]
fn test_generator_throw_internal_catch_then_resumes() {
    let out = compile_and_run(
        r#"<?php
function gen() {
    try {
        yield 1;
    } catch (Exception $e) {
        echo $e->getMessage();
    }
    yield 2;
}
$g = gen();
echo $g->current() . '|';
echo $g->throw(new Exception('boom')) . '|';
echo $g->current();
"#,
    );
    assert_eq!(out, "1|boom2|2");
}

/// Verifies `Generator::send(string)` lands in a Mixed-typed local via refcount transfer
/// (no unboxing to int). The generator alternates `yield <prompt>` / `yield $reply` and
/// the sent string value propagates through the assignment chain.
#[test]
fn test_generator_send_with_string_payload_into_mixed_slot() {
    // `Generator::send($v)` with a string payload now lands in a
    // Mixed-typed local slot via refcount transfer (no unboxing). The
    // generator alternates between `yield <prompt>` and `yield $reply`.
    let out = compile_and_run(
        r#"<?php
function gen() {
    $x = "init";
    $x = yield "first";
    yield $x;
    $x = yield "second";
    yield $x;
}
$g = gen();
$g->rewind();
echo $g->current(); echo " ";
$g->send("alpha");
echo $g->current(); echo " ";
$g->send("beta");
echo $g->current(); echo " ";
$g->send("gamma");
echo $g->current();
"#,
    );
    assert_eq!(out, "first alpha second gamma");
}

/// Verifies `Generator::send(string)` delivers the payload into a fresh
/// `$x = yield ...` assignment and returns the next yielded value to the caller.
#[test]
fn test_generator_send_string_payload_to_fresh_yield_assignment_returns_next_yield() {
    let out = compile_and_run(
        r#"<?php
function g() {
    $x = yield 1;
    echo $x, "\n";
    yield 2;
}

$g = g();
var_dump($g->current());
var_dump($g->send("p"));
"#,
    );
    assert_eq!(out, "int(1)\np\nint(2)\n");
}

/// Regression for issue #308: a value sent into a plain yield assignment
/// remains visible to following generator statements even when the next
/// statement is a ternary echo and the generator then terminates.
#[test]
fn test_generator_send_value_reaches_ternary_echo_before_termination() {
    let out = compile_and_run(
        r#"<?php
function g() {
    $x = yield 1;
    echo $x === null ? "n" : $x;
}

$g = g();
echo $g->current();
$g->send(5);
"#,
    );
    assert_eq!(out, "15");
}

/// Verifies `send()` value participates in Mixed arithmetic when used in expressions
/// on the right side of `yield`. Tests `$a * 2` and `$a + $b` with sent int payloads,
/// and that `send()` on an already-terminated generator returns `null`.
#[test]
fn test_generator_send_value_supports_mixed_arithmetic() {
    let out = compile_and_run(
        r#"<?php
function gen() {
    $a = yield 10;
    $b = yield $a * 2;
    return $a + $b;
}

$g = gen();
echo $g->current();
echo "|";
echo $g->send(5);
echo "|";
echo is_null($g->send(7)) ? "null" : "not-null";
echo "|";
echo $g->getReturn();
"#,
    );
    assert_eq!(out, "10|10|null|12");
}

/// Regression for issue #338: `Generator::send()` on a **fresh** generator must start it,
/// deliver the payload to the first suspended `yield`, and return the NEXT yielded value —
/// not the first one.
///
/// Every other `send()` fixture in this file calls `rewind()` or `current()` first, so the
/// generator is already running by the time the payload arrives and the implicit-start path
/// is never taken. That is why the reported shape went uncovered: `echo $g->send('x')`
/// printed `A`, the value the generator was suspended ON, instead of resuming past it.
///
/// Measured against PHP 8.5.10; the PHP 8.4.20 output recorded on the issue agrees.
#[test]
fn test_generator_send_on_a_fresh_generator_starts_it_and_returns_the_next_yield() {
    // The issue's own reproduction: `send()` is the first call on the generator.
    let out = compile_and_run(
        r#"<?php
function gen() {
    $x = yield 10;
    echo "|$x|";
}
$g = gen();
echo $g->send(99);
"#,
    );
    assert_eq!(out, "|99|");

    // The richer follow-up case, where a second `yield` gives `send()` something to return.
    let out = compile_and_run(
        r#"<?php
function gen() {
    $x = yield 'A';
    echo '|' . $x;
    yield 'B';
}
$g = gen();
echo $g->send('x');
"#,
    );
    assert_eq!(out, "|xB");
}

/// Issue #338, the states around it: a fresh `send()` whose body runs to completion returns
/// `null` and leaves the generator invalid, and a chain of fresh sends threads each payload
/// into the yield it was suspended on, all the way to `getReturn()`.
///
/// The first half is what separates "started and resumed" from "started and handed back the
/// first yield": only a generator that really ran past its single `yield` can be done.
#[test]
fn test_generator_fresh_send_completes_and_chains() {
    let out = compile_and_run(
        r#"<?php
function gen() {
    $x = yield 'only';
    echo "got:$x";
}
$g = gen();
var_dump($g->send('z'));
var_dump($g->valid());
"#,
    );
    assert_eq!(out, "got:zNULL\nbool(false)\n");

    let out = compile_and_run(
        r#"<?php
function gen() {
    $first = yield 'f';
    $second = yield $first . '-mid';
    return $second . '-end';
}
$g = gen();
echo $g->send('one'), ",";
echo $g->send('two'), ",";
echo $g->getReturn();
"#,
    );
    assert_eq!(out, "one-mid,,two-end");
}

/// A `yield` whose only occurrence is the right-hand side of a destructuring expression still
/// makes the function a generator; the value sent in is unpacked and is the expression's value.
#[test]
fn test_generator_yield_inside_destructuring_expression() {
    let out = compile_and_run(
        r#"<?php
function rows() { return ([$a] = (yield [1])); }
$g = rows();
echo get_class($g), json_encode($g->current()), "\n";
$g->send([5]);
echo json_encode($g->valid()), json_encode($g->getReturn()), "\n";
function pick(int $c) {
    $r = match ($c) {
        1 => [$x, $y] = yield 'pair',
        default => [$x, $y] = [0, 0],
    };
    echo $x, "-", $y, count($r), "\n";
}
$p = pick(1);
echo $p->current(), "\n";
$p->send([7, 8]);
class R { public function each() { return (['k' => $v] = yield 'm') ? $v : 0; } }
$m = (new R)->each();
echo $m->current();
$m->send(['k' => 9]);
echo $m->getReturn(), "\n";
"#,
    );
    assert_eq!(out, "Generator[1]\nfalse[5]\npair\n7-82\nm9\n");
}
