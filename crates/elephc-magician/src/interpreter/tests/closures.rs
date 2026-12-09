//! Purpose:
//! Interpreter tests for eval closure literals, captures, and callable dispatch.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - These cases exercise eval-only closure execution against fake runtime cells.
//! - Closure values are PHP-visible `Closure` objects with eval-retained bodies.

use super::super::*;
use super::support::*;

/// Verifies attributed arrow closures capture outer variables by value and execute.
#[test]
fn execute_program_dispatches_attributed_arrow_closure() {
    let program = parse_fragment(
        br#"$prefix = "captured:";
$fn = #[Marker("arrow")] fn (string $value): string => $prefix . $value;
return $fn("ready");"#,
    )
    .expect("parse attributed arrow closure");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute arrow closure");

    assert_eq!(
        values.get(result),
        FakeValue::String("captured:ready".to_string())
    );
}

/// Verifies a straight-line generator closure returns a `Generator`, not an `ArrayIterator`.
///
/// `php -n` 8.5.6 prints `Generator` for `get_class($generator())` and `2=two;5=five;` for the
/// keyed walk. This test used to assert `ArrayIterator`, which was the shape of the eager
/// lowering that re-evaluated every yielded expression at call time; it could not model an
/// infinite generator, `send()` or `yield from`, and it ran the body before anyone asked.
#[test]
fn execute_program_dispatches_straight_line_generator_closure() {
    let program = parse_fragment(
        br#"$generator = function () { yield 0 => "first"; yield 1 => "second"; };
$keyed = function () { yield 2 => "two"; yield 5 => "five"; };
foreach ($keyed() as $k => $v) { echo $k; echo "="; echo $v; echo ";"; }
return get_class($generator());"#,
    )
    .expect("parse generator closure");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute generator closure");

    assert_eq!(values.output, "2=two;5=five;");
    assert_eq!(
        values.get(result),
        FakeValue::String("Generator".to_string())
    );
}

/// Accepts eval closure objects through Closure, callable, and object parameter declarations.
#[test]
fn execute_program_accepts_closure_parameter_types() {
    let program = parse_fragment(br#"
class ClosureHolder {
    public function __construct(public Closure $callback) {}
}
function accepts_closure(Closure $callback) { return $callback(); }
function accepts_callable(callable $callback) { return $callback(); }
function accepts_object(object $callback) { return $callback(); }
$callback = function() { return 7; };
$holder = new ClosureHolder($callback);
echo accepts_closure($holder->callback), accepts_callable($callback), accepts_object($callback);
"#).expect("parse typed closure fixture");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    execute_program(&program, &mut scope, &mut values).expect("bind eval closure parameter types");
    assert_eq!(values.output, "777");
}

/// Verifies eval closure literals dispatch through direct variable calls and call_user_func_array.
#[test]
fn execute_program_dispatches_eval_closure_literal() {
    let program = parse_fragment(
        br#"$fn = function($left, $right = 2) { return $left + $right; };
echo $fn(3); echo ":";
echo call_user_func_array($fn, ["right" => 6, "left" => 5]);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "5:11");
}

/// Calls a closure and a string callable directly from their expressions.
#[test]
fn execute_program_calls_immediate_eval_callable_expressions() {
    let program = parse_fragment(
        br#"function eval_callable_length($value) { return strlen($value); }
echo (function($value) { return $value + 1; })(41); echo ":";
echo ('eval_callable_length')('elephc');"#,
    )
    .expect("parse immediate callable expressions");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute immediate callable expressions");

    assert_eq!(values.output, "42:6");
}

/// Verifies by-value eval closure captures snapshot the defining value for each invocation.
#[test]
fn execute_program_closure_by_value_capture_uses_snapshot() {
    let program = parse_fragment(
        br#"$x = 1;
$fn = function() use ($x) { $x += 1; return $x; };
$x = 5;
echo $fn(); echo ":";
echo $fn(); echo ":";
echo $x;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    let x = scope.visible_cell("x").expect("scope should contain x");

    assert_eq!(values.output, "2:2:5");
    assert_eq!(values.get(x), FakeValue::Int(5));
}

/// Verifies by-reference eval closure captures write back before a failing body escapes.
#[test]
fn execute_program_closure_by_ref_capture_writes_back_before_throw() {
    let program = parse_fragment(
        br#"$x = 1;
$fn = function() use (&$x) { $x = 9; missing_eval_closure_function(); };
$fn();"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let mut context = ElephcEvalContext::new();
    let err = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect_err("closure should throw");
    let x = scope.visible_cell("x").expect("scope should contain x");

    assert_eq!(err, EvalStatus::UncaughtThrowable);
    assert_eq!(values.get(x), FakeValue::Int(9));
    values.release(context.take_pending_throw().expect("undefined function Error")).unwrap();
}

/// Verifies eval closure by-reference parameters mutate the caller variable.
#[test]
fn execute_program_closure_by_ref_parameter_writes_back() {
    let program = parse_fragment(
        br#"$fn = function(&$value) { $value += 2; };
$value = 3;
$fn($value);
return $value;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.get(result), FakeValue::Int(5));
}

/// Verifies eval closure values are callable but do not leak into function_exists.
#[test]
fn execute_program_closure_is_callable_without_function_exists_leak() {
    let program = parse_fragment(
        br#"$fn = function() { return "ok"; };
echo is_callable($fn) ? "C" : "c";
echo call_user_func($fn);"#,
    )
    .expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .expect("execute eval ir");
    let fn_cell = scope.visible_cell("fn").expect("scope should contain fn");
    let FakeValue::Object(_) = values.get(fn_cell) else {
        panic!("closure representation should be a PHP object");
    };
    let identity = values
        .object_identity(fn_cell)
        .expect("closure object should have identity");
    let name = context
        .closure_object_name(identity)
        .expect("closure object should map to callable name");

    assert_eq!(values.output, "Cok");
    assert!(context.has_closure(name));
    assert!(!context.has_function(name));
}
