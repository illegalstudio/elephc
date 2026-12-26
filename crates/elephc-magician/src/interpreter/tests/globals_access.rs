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
    if !unreachable.is_empty() { global_scope.set_unreachable_globals(unreachable); }
    context.set_global_scope(&mut global_scope);
    if in_eval {
        context.begin_native_eval();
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

/// A reference to a global outlives `unset($GLOBALS[...])` and does not follow a new global.
#[test]
fn references_survive_unset_of_the_global() {
    for source in [
        r#"$r =& $GLOBALS["g"]; unset($GLOBALS["g"]); $GLOBALS["g"] = 2; return $r;"#,
        r#"$k = "g"; $r =& $GLOBALS[$k]; unset($GLOBALS[$k]); $GLOBALS[$k] = 2; return $r;"#,
        r#"$r = 9; $r =& $GLOBALS["g"]; unset($GLOBALS["g"]); $GLOBALS["g"] = 2; return $r;"#,
        r#"global $g; unset($GLOBALS["g"]); $GLOBALS["g"] = 2; return $g;"#,
        r#"$r =& $GLOBALS["g"]; $s =& $r; unset($GLOBALS["g"]); $GLOBALS["g"] = 2; $s = 1; return $r;"#,
    ] {
        let (result, global, _) = run(source, true, "");
        assert_eq!(result, Ok(FakeValue::Int(1)), "{source}");
        assert_eq!(global, Some(FakeValue::Int(2)), "{source}");
    }
}

/// When another global shares the reference, a local alias stays bound to that one.
#[test]
fn references_follow_the_remaining_global_of_the_group() {
    let program = parse_fragment(
        br#"$h =& $g; function f() { $r =& $GLOBALS["g"]; unset($GLOBALS["g"]); $r = 5; } f(); return $h;"#,
    ).expect("parse eval fragment");
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let initial = values.int(1).expect("allocate initial global");
    scope.set("g", initial, ScopeCellOwnership::Owned);
    context.set_global_scope(&mut scope);
    context.begin_native_eval();
    let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values)
        .map(|value| values.get(value));
    assert_eq!(result, Ok(FakeValue::Int(5)));
}

/// A refused builtin call evaluates a `$GLOBALS` key once and does not read the element.
#[test]
fn refused_builtin_call_evaluates_the_globals_key() {
    let (_, global, values) = run(
        r#"function pick() { echo "p"; return "missing"; }
        try { array_pop($GLOBALS[pick()], 0); } catch (ArgumentCountError $e) { echo "E"; }"#,
        true,
        "",
    );
    assert_eq!(values.output, "pE");
    assert_eq!(global, Some(FakeValue::Int(1)));
    assert!(values.warnings.is_empty(), "{:?}", values.warnings);
}

/// Keys follow PHP's array-key conversion, and arrays and objects are refused.
#[test]
fn globals_keys_convert_like_array_keys() {
    for (key, name) in [("false", "0"), ("true", "1"), ("1.5", "1"), ("7", "7"), ("null", ""), (r#""08""#, "08")] {
        let source = format!(r#"$k = {key}; $GLOBALS[$k] = 5; return $GLOBALS["{name}"];"#);
        let (result, _, _) = run(&source, true, "");
        assert_eq!(result, Ok(FakeValue::Int(5)), "{source}");
    }
    for key in ["[]", "new Named()"] {
        let source = format!(
            r#"class Named {{ function __toString() {{ return "g"; }} }}
            $k = {key};
            try {{ $GLOBALS[$k] = 5; return 0; }} catch (TypeError $e) {{ return 1; }}"#,
        );
        let (result, global, _) = run(&source, true, "");
        assert_eq!(result, Ok(FakeValue::Int(1)), "{source}");
        assert_eq!(global, Some(FakeValue::Int(1)), "{source}");
    }
}

/// An `eval()` nested in code that compiled code called directly does not make globals reachable.
#[test]
fn nested_eval_does_not_make_globals_reachable() {
    let source = r#"eval('$GLOBALS["g"] = 5;');"#;
    let (result, global, _) = run(source, false, "");
    assert_eq!(result, Err(EvalStatus::UncaughtThrowable));
    assert_eq!(global, Some(FakeValue::Int(1)));
    let (_, global, _) = run(source, true, "");
    assert_eq!(global, Some(FakeValue::Int(5)));
}

/// In a function frame's global scope, only globals that native code shares can be written.
#[test]
fn function_frame_refuses_to_create_an_unshared_global() {
    for (source, refused) in [
        (r#"$GLOBALS["g"] = 5;"#, false),
        (r#"$GLOBALS["fresh"] = 5;"#, true),
        (r#"$k = "fresh"; $GLOBALS[$k] = 5;"#, true),
        (r#"$GLOBALS["fresh"][] = 5;"#, true),
        (r#"$r =& $GLOBALS["fresh"];"#, true),
        (r#"unset($GLOBALS["fresh"]);"#, false),
        (r#"return isset($GLOBALS["fresh"]);"#, false),
    ] {
        let program = parse_fragment(source.as_bytes()).expect("parse eval fragment");
        let mut context = ElephcEvalContext::new();
        let mut scope = ElephcEvalScope::new();
        let mut global_scope = ElephcEvalScope::new();
        let mut values = FakeOps::default();
        let initial = values.int(1).expect("allocate initial global");
        global_scope.set_from_aot("g", initial, ScopeCellOwnership::Owned);
        global_scope.set_unreachable_globals("other");
        context.set_global_scope(&mut global_scope);
        context.begin_native_eval();
        let result = execute_program_with_context(&mut context, &program, &mut scope, &mut values);
        assert_eq!(result.is_err(), refused, "{source}");
        assert!(global_scope.visible_cell("fresh").is_none(), "{source}");
    }
}
