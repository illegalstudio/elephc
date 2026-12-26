//! Purpose:
//! Interpreter tests for `$GLOBALS[...]` elements resolving through the eval global scope.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - The access is legal only while an `eval()` call executes, which the tests model with a
//!   backtrace boundary, as the bridge does.

use super::super::*;
use super::support::*;

/// Runs `source` in a function-like scope whose global scope holds `$g = 1`.
///
/// Returns the execution result, the global scope's final `$g`, and the runtime.
fn run(source: &str, in_eval: bool, unreachable: &'static str)
    -> (Result<FakeValue, EvalStatus>, Option<FakeValue>, FakeOps)
{
    let program = parse_fragment(source.as_bytes()).expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut global_scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let initial = values.int(1).expect("allocate initial global");
    global_scope.set("g", initial, ScopeCellOwnership::Owned);
    global_scope.set_unreachable_globals(unreachable);
    context.set_global_scope(&mut global_scope);
    if in_eval {
        context.push_eval_backtrace_boundary();
    }
    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .map(|value| values.get(value));
    let global = global_scope.visible_cell("g").map(|cell| values.get(cell));
    (result, global, values)
}

/// Literal and computed keys address the global scope and leave a same-named local alone.
#[test]
fn globals_elements_read_and_write_the_global_scope() {
    for source in [
        r#"$g = 7; $GLOBALS["g"] = 5; return $GLOBALS["g"];"#,
        r#"$g = 7; $k = "g"; $GLOBALS[$k] = 5; return $GLOBALS[$k];"#,
        r#"$k = "g"; $GLOBALS[$k] += 4; return $GLOBALS["g"];"#,
        r#"$r =& $GLOBALS["g"]; $r = 5; return $GLOBALS["g"];"#,
    ] {
        let (result, global, _) = run(source, true, "");
        assert_eq!(result, Ok(FakeValue::Int(5)), "{source}");
        assert_eq!(global, Some(FakeValue::Int(5)), "{source}");
    }
}

/// `unset` removes the global itself, and a later read warns with PHP's wording.
#[test]
fn unset_globals_element_removes_the_global() {
    let (result, global, values) = run(r#"unset($GLOBALS["g"]); return $GLOBALS["g"];"#, true, "");
    assert_eq!(result, Ok(FakeValue::Null));
    assert_eq!(global, None);
    assert!(values.warnings.iter().any(|warning| warning.contains("Undefined global variable $g")),
        "{:?}", values.warnings);
}

/// An access that cannot reach the program's global throws and changes nothing.
#[test]
fn unreachable_globals_access_throws() {
    for (in_eval, unreachable) in [(false, ""), (true, "other\ng")] {
        let (result, global, _) = run(r#"$GLOBALS["g"] = 5;"#, in_eval, unreachable);
        assert_eq!(result, Err(EvalStatus::UncaughtThrowable));
        assert_eq!(global, Some(FakeValue::Int(1)));
    }
}

/// PHP allows only element access: appending to or replacing `$GLOBALS` does not parse.
#[test]
fn whole_globals_writes_are_rejected() {
    for source in ["$GLOBALS[] = 1;", "$GLOBALS = 1;"] {
        assert!(parse_fragment(source.as_bytes()).is_err(), "{source}");
    }
}
