//! Purpose:
//! Parser tests for print, strings, calls, includes, constants, named args, spread args, isset, and empty.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - These cases cover function-like and call-expression parsing.

use super::support::*;

/// Represents non-UTF-8 literals explicitly while keeping real Unicode and synthesized names ordinary strings.
#[test]
fn string_literal_bytes_parse_without_utf8_reencoding() {
    for (source, expected) in [(r#"return "\xFF\377";"#.to_owned(), EvalConst::Bytes(vec![0xff, 0xff])),
        (r#"return "\xC3\xA9";"#.to_owned(), EvalConst::String("é".to_owned())),
        ("return '\u{e000}';".to_owned(), EvalConst::String("\u{e000}".to_owned()))] {
        let program = parse_fragment(source.as_bytes()).unwrap();
        assert_eq!(program.statements(), &[EvalStmt::Return(Some(EvalExpr::Const(expected)))]);
    }
}

/// Verifies print fragments lower to expression-form print with the printed value.
#[test]
fn parse_fragment_accepts_print_source() {
    let program = parse_fragment(br#"print "hi";"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Expr(EvalExpr::Print(Box::new(EvalExpr::Const(
            EvalConst::String("hi".to_string())
        ))))]
    );
}
/// Verifies single- and double-quoted strings keep PHP-compatible simple escapes.
#[test]
fn parse_fragment_preserves_php_string_escape_semantics() {
    let program = parse_fragment(br#"return ['A\nB', "A\qB", "A\v\e\fB", 'It\'s'];"#)
        .expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::Array(vec![
            EvalArrayElement::Value(EvalExpr::Const(EvalConst::String("A\\nB".to_string()))),
            EvalArrayElement::Value(EvalExpr::Const(EvalConst::String("A\\qB".to_string()))),
            EvalArrayElement::Value(EvalExpr::Const(EvalConst::String(
                "A\x0b\x1b\x0cB".to_string()
            ))),
            EvalArrayElement::Value(EvalExpr::Const(EvalConst::String("It's".to_string()))),
        ])))]
    );
}

/// Verifies a nowdoc lowers to the same literal EvalIR form as a single-quoted string.
#[test]
fn parse_fragment_accepts_flexible_nowdoc_source() {
    let program = parse_fragment(b"return <<<'EOT'\n    literal $value\\n\n    EOT;").expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::Const(EvalConst::String(
            "literal $value\\n".to_string()
        ))))]
    );
}

/// Verifies non-UTF-8 bytes inside PHP string literals remain byte-exact EvalIR constants.
#[test]
fn parse_fragment_preserves_binary_string_literal_bytes() {
    let program = parse_fragment(b"return '\xa9';").expect("binary string should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::Const(EvalConst::Bytes(vec![0xa9]))))]
    );
}
/// Rejects bare numeric postfixes before evaluation while allowing grouped numeric callees.
#[test]
fn parse_fragment_rejects_bare_numeric_postfixes() {
    for expr in ["1()", "1.5()", "-1()", "1(...)", "1[0]"] {
        let source = format!("echo 'ran'; {expr};");
        assert!(
            matches!(parse_fragment_error(source.as_bytes()), Err(EvalParseError::UnexpectedToken)),
            "{source}",
        );
    }

    let program = parse_fragment(b"echo 'ran'; (1)();").expect("parse grouped numeric callee");
    assert!(matches!(
        program.statements().last(),
        Some(EvalStmt::Expr(EvalExpr::DynamicCall { callee, .. }))
            if matches!(callee.as_ref(), EvalExpr::Const(EvalConst::Int(1)))
    ));
}

/// Verifies call expressions preserve their callee name and source-order arguments.
#[test]
fn parse_fragment_accepts_call_expression_source() {
    let program = parse_fragment(br#"return eval("return 1;");"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::Call {
            name: "eval".to_string(),
            args: vec![EvalCallArg::positional(EvalExpr::Const(EvalConst::String(
                "return 1;".to_string()
            )))],
        }))]
    );
}
/// Verifies include and require constructs parse as expressions with path metadata.
#[test]
fn parse_fragment_accepts_include_require_expression_source() {
    let program = parse_fragment(br#"return include "a" . ".php"; require_once("b.php");"#)
        .expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[
            EvalStmt::Return(Some(EvalExpr::Include {
                path: Box::new(EvalExpr::Binary {
                    op: EvalBinOp::Concat,
                    left: Box::new(EvalExpr::Const(EvalConst::String("a".to_string()))),
                    right: Box::new(EvalExpr::Const(EvalConst::String(".php".to_string()))),
                }),
                required: false,
                once: false,
            })),
            EvalStmt::Expr(EvalExpr::Include {
                path: Box::new(EvalExpr::Const(EvalConst::String("b.php".to_string()))),
                required: true,
                once: true,
            }),
        ]
    );
}
/// Verifies explicitly qualified call expressions normalize away the leading slash.
#[test]
fn parse_fragment_accepts_qualified_call_expression_source() {
    let program = parse_fragment(br#"return \strlen("abcd");"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::Call {
            name: "strlen".to_string(),
            args: vec![EvalCallArg::positional(EvalExpr::Const(EvalConst::String(
                "abcd".to_string()
            )))],
        }))]
    );
}
/// First-class function callables retain source spelling and namespace fallback metadata.
#[test]
fn parse_fragment_accepts_first_class_function_callable_source() {
    for (source, name, fallback) in [
        ("return StrLenX(...);", "StrLenX", None),
        ("namespace App; return StrLenX(...);", "App\\StrLenX", Some("StrLenX")),
        ("namespace App; return \\StrLenX(...);", "StrLenX", None),
        ("namespace App; return Other\\StrLenX(...);", "App\\Other\\StrLenX", None),
        ("namespace App; use function Lib\\MissingCall as Nope; return nOpE(...);", "Lib\\MissingCall", None),
    ] {
        let program = parse_fragment(source.as_bytes()).expect("fragment should parse");
        assert_eq!(
            program.statements(),
            &[EvalStmt::Return(Some(EvalExpr::FunctionCallable {
                name: name.to_string(),
                fallback_name: fallback.map(str::to_string),
            }))]
        );
    }
}
/// Verifies variable callable expressions lower to dynamic calls with source-order args.
#[test]
fn parse_fragment_accepts_dynamic_call_expression_source() {
    let program =
        parse_fragment(br#"return $fn(first: "a", ...$rest);"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::DynamicCall {
            callee: Box::new(EvalExpr::LoadVar("fn".to_string())),
            args: vec![
                EvalCallArg::named("first", EvalExpr::Const(EvalConst::String("a".to_string())),),
                EvalCallArg::spread(EvalExpr::LoadVar("rest".to_string())),
            ],
        }))]
    );
}

/// Verifies first-class invokable object syntax parses as a callable value.
#[test]
fn parse_fragment_accepts_first_class_invokable_object_callable_source() {
    let program = parse_fragment(br#"return $box(...);"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::InvokableCallable {
            object: Box::new(EvalExpr::LoadVar("box".to_string()))
        }))]
    );
}

/// Verifies dynamic calls can be applied after another postfix expression.
#[test]
fn parse_fragment_accepts_postfix_dynamic_call_source() {
    let program =
        parse_fragment(br#"return $callbacks[0]("abcd");"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::DynamicCall {
            callee: Box::new(EvalExpr::ArrayGet {
                array: Box::new(EvalExpr::LoadVar("callbacks".to_string())),
                index: Box::new(EvalExpr::Const(EvalConst::Int(0))),
            }),
            args: vec![EvalCallArg::positional(EvalExpr::Const(EvalConst::String(
                "abcd".to_string()
            )))],
        }))]
    );
}
/// Verifies bare constant names lower to dynamic constant-fetch expressions.
#[test]
fn parse_fragment_accepts_constant_fetch_source() {
    let program = parse_fragment(br#"return \Dyn\EvalConst;"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::ConstFetch(
            "Dyn\\EvalConst".to_string()
        )))]
    );
}
/// Verifies function calls preserve named arguments in source order.
#[test]
fn parse_fragment_accepts_named_call_argument_source() {
    let program = parse_fragment(br#"return add(y: 2, x: 1);"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::Call {
            name: "add".to_string(),
            args: vec![
                EvalCallArg::named("y", EvalExpr::Const(EvalConst::Int(2))),
                EvalCallArg::named("x", EvalExpr::Const(EvalConst::Int(1))),
            ],
        }))]
    );
}
/// Verifies function calls preserve spread arguments in source order.
#[test]
fn parse_fragment_accepts_spread_call_argument_source() {
    let program = parse_fragment(br#"return add(...$args);"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::Call {
            name: "add".to_string(),
            args: vec![EvalCallArg::spread(EvalExpr::LoadVar("args".to_string()))],
        }))]
    );
}
/// Verifies `isset` parses as a case-insensitive function-like expression.
#[test]
fn parse_fragment_accepts_isset_source() {
    let program =
        parse_fragment(br#"return ISSET($x, $items["k"]);"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::Call {
            name: "ISSET".to_string(),
            args: vec![
                EvalCallArg::positional(EvalExpr::LoadVar("x".to_string())),
                EvalCallArg::positional(EvalExpr::ArrayGet {
                    array: Box::new(EvalExpr::LoadVar("items".to_string())),
                    index: Box::new(EvalExpr::Const(EvalConst::String("k".to_string()))),
                }),
            ],
        }))]
    );
}
/// Verifies `empty` parses as a case-insensitive function-like expression.
#[test]
fn parse_fragment_accepts_empty_source() {
    let program = parse_fragment(br#"return EMPTY($items["k"]);"#).expect("fragment should parse");
    assert_eq!(
        program.statements(),
        &[EvalStmt::Return(Some(EvalExpr::Call {
            name: "EMPTY".to_string(),
            args: vec![EvalCallArg::positional(EvalExpr::ArrayGet {
                array: Box::new(EvalExpr::LoadVar("items".to_string())),
                index: Box::new(EvalExpr::Const(EvalConst::String("k".to_string()))),
            })],
        }))]
    );
}

/// Verifies ordinary variable tokens produce the same conservative mask used by native code.
#[test]
fn parse_fragment_records_named_scope_accesses() {
    assert_eq!(eval_scope_name_mask("sum"), 1_u64 << 40);
    let program = parse_fragment(br#"$sum = $sum + $step;"#)
        .expect("fragment should parse");
    assert_eq!(
        program.scope_access_mask(),
        eval_scope_name_mask("sum") | eval_scope_name_mask("step")
    );
}

/// Verifies scope introspection and dynamic global access select every caller-scope name.
#[test]
fn parse_fragment_marks_unbounded_scope_accesses() {
    for source in [
        br#"return get_defined_vars();"#.as_slice(),
        br#"return CoMpAcT('value');"#.as_slice(),
        br#"extract($items);"#.as_slice(),
        br#"return call_user_func('get_defined_vars');"#.as_slice(),
        br#"return call_user_func_array('GET_DEFINED_VARS', []);"#.as_slice(),
        br#"$callback();"#.as_slice(),
        br#"return $GLOBALS['value'];"#.as_slice(),
    ] {
        let program = parse_fragment(source).expect("fragment should parse");
        assert_eq!(program.scope_access_mask(), EVAL_SCOPE_ACCESS_ALL);
    }
}
