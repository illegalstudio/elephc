//! Purpose:
//! Regression tests for optimizer effects basic_calls behavior over parser AST fixtures.
//! Documents the pass contracts that must survive control-flow, effect, and scalar rewrites.
//!
//! Called from:
//! - `crate::optimize::tests` through Rust's test harness
//!
//! Key details:
//! - Fixtures are intentionally small and structural; expected AST equality captures observable optimizer semantics.

use super::*;

/// Discarded NaN or dynamic string casts retain warning callbacks and catchable throws.
#[test]
fn test_nan_string_cast_effects_preserve_callbacks() {
    for operand in [Expr::new(ExprKind::FloatLiteral(f64::NAN), Span::dummy()), Expr::var("value")] {
        let cast = Expr::new(ExprKind::Cast {
            target: CastType::String, expr: Box::new(operand),
        }, Span::dummy());
        let effect = expr_effect(&cast);
        assert!(effect.has_side_effects && effect.may_throw && effect.writes_globals);
    }
    let finite = Expr::new(ExprKind::Cast {
        target: CastType::String,
        expr: Box::new(Expr::new(ExprKind::FloatLiteral(1.5), Span::dummy())),
    }, Span::dummy());
    assert!(!expr_is_observable(&finite));
}

/// Dynamic spreads retain validation and callback effects; known array literals keep their child effects.
#[test]
fn test_effect_analysis_keeps_dynamic_array_spread_observable() {
    let dynamic = Expr::new(ExprKind::Spread(Box::new(Expr::var("items"))), Span::dummy());
    let effect = expr_effect(&dynamic);
    assert!(effect.may_throw && effect.has_side_effects && effect.writes_globals);
    let literal = Expr::new(
        ExprKind::Spread(Box::new(Expr::new(
            ExprKind::ArrayLiteral(vec![Expr::int_lit(1)]), Span::dummy(),
        ))),
        Span::dummy(),
    );
    assert!(!expr_is_observable(&literal));
    let tokens = crate::lexer::tokenize(
        "<?php try { [...$items]; } catch (Error $error) { echo 'caught'; } finally { echo 'done'; }",
    ).unwrap();
    let program = crate::parser::parse(&tokens).unwrap();
    for optimized in [prune_constant_control_flow(program.clone()), eliminate_dead_code(program)] {
        assert!(optimized.iter().any(|statement| matches!(
            &statement.kind,
            StmtKind::Try { catches, finally_body: Some(_), .. } if !catches.is_empty()
        )), "{optimized:?}");
    }
}

/// A key an associative spread can supply is never reported as a statically missing offset.
///
/// A literal that mixes keys with a spread is `ExprKind::ArrayLiteralMixed`, which the static
/// read analysis must leave dynamic: the spread source can merge in any key.
#[test]
fn test_effect_analysis_keeps_assoc_spread_array_read_unknown() {
    let spread = Expr::new(
        ExprKind::Spread(Box::new(Expr::var("extra"))),
        Span::dummy(),
    );
    let with_spread = Expr::new(
        ExprKind::ArrayLiteralMixed(vec![
            crate::parser::ast::ArrayEntry::Keyed(Expr::string_lit("a"), Expr::int_lit(1)),
            crate::parser::ast::ArrayEntry::Spread(spread),
        ]),
        Span::dummy(),
    );
    let without_spread = Expr::new(
        ExprKind::ArrayLiteralAssoc(vec![(Expr::string_lit("a"), Expr::int_lit(1))]),
        Span::dummy(),
    );
    assert_eq!(
        crate::optimize::effects::statically_known_array_read(
            &with_spread,
            &Expr::string_lit("b"),
        ),
        None,
    );
    assert_eq!(
        crate::optimize::effects::statically_known_array_read(
            &without_spread,
            &Expr::string_lit("b"),
        ),
        Some(false),
    );
    assert_eq!(
        crate::optimize::effects::statically_known_array_read(
            &with_spread,
            &Expr::int_lit(0),
        ),
        None,
    );
}

/// Reference source calls and implicit target destruction both preserve catch and finally clauses.
#[test]
fn test_effect_analysis_preserves_reference_assignment_exception_boundaries() {
    for assignment in ["$alias = &source();", "$alias = &$value;"] {
        let source = format!(
            "<?php try {{ {assignment} }} catch (Exception $error) {{ echo 'caught'; }} finally {{ echo 'done'; }}"
        );
        let tokens = crate::lexer::tokenize(&source).unwrap();
        let program = crate::parser::parse(&tokens).unwrap();
        let StmtKind::Try { try_body, .. } = &program[0].kind else { panic!("expected try fixture"); };
        let effect = stmt_effect(&try_body[0]);
        assert!(effect.may_throw && effect.has_side_effects && effect.writes_globals);
        for optimized in [
            prune_constant_control_flow(program.clone()),
            eliminate_dead_code(program),
        ] {
            assert!(optimized.iter().any(|statement| matches!(
                &statement.kind,
                StmtKind::Try { catches, finally_body: Some(_), .. } if !catches.is_empty()
            )), "{assignment}: {optimized:?}");
        }
    }
}

/// Destructor callbacks keep collection observable and preserve its catch and finally clauses.
#[test]
fn test_effect_analysis_preserves_collection_exception_boundaries() {
    let expr = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from("gc_collect_cycles"),
            args: Vec::new(),
        },
        Span::dummy(),
    );
    let effect = expr_effect(&expr);
    assert!(effect.may_throw && effect.has_side_effects && effect.writes_globals);

    let tokens = crate::lexer::tokenize(
        "<?php try { gc_collect_cycles(); } catch (Exception $error) { echo 'caught'; } finally { echo 'done'; }",
    ).unwrap();
    let program = crate::parser::parse(&tokens).unwrap();
    for optimized in [
        prune_constant_control_flow(program.clone()),
        eliminate_dead_code(program),
    ] {
        assert!(optimized.iter().any(|statement| matches!(
            &statement.kind,
            StmtKind::Try { catches, finally_body: Some(_), .. } if !catches.is_empty()
        )), "{optimized:?}");
    }
}

/// Verifies that `strlen` is classified as a pure call with no side effects,
/// no exception potential, and no observable behavior.
#[test]
fn test_effect_analysis_recognizes_pure_builtin_calls() {
    let expr = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from("strlen"),
            args: vec![Expr::string_lit("abc")],
        },
        Span::dummy(),
    );

    assert!(!expr_has_side_effects(&expr));
    assert!(!expr_effect(&expr).may_throw);
    assert!(!expr_is_observable(&expr));
}

/// Verifies that `eval` is modeled as an observable, throwing dynamic barrier.
#[test]
fn test_effect_analysis_treats_eval_as_dynamic_barrier() {
    let expr = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from("eval"),
            args: vec![Expr::string_lit("$x = 5;")],
        },
        Span::dummy(),
    );

    assert!(expr_has_side_effects(&expr));
    assert!(expr_effect(&expr).may_throw);
    assert!(expr_is_observable(&expr));
}

/// Verifies unknown property and array reads remain conservative dynamic barriers.
#[test]
fn test_effect_analysis_keeps_unknown_property_and_array_reads_observable() {
    let property = Expr::new(
        ExprKind::PropertyAccess {
            object: Box::new(Expr::var("entry")),
            property: "name".to_string(),
        },
        Span::dummy(),
    );
    let array = Expr::new(
        ExprKind::ArrayAccess {
            array: Box::new(Expr::var("items")),
            index: Box::new(Expr::int_lit(0)),
        },
        Span::dummy(),
    );

    assert!(expr_has_side_effects(&property));
    assert!(expr_effect(&property).may_throw);
    assert!(expr_has_side_effects(&array));
    assert!(expr_effect(&array).may_throw);
    assert!(expr_is_observable(&array));
}

/// Verifies present literal offsets stay pure while missing offsets can invoke error handlers.
#[test]
fn test_effect_analysis_refines_literal_array_reads() {
    let array = Expr::new(
        ExprKind::ArrayLiteral(vec![Expr::int_lit(10), Expr::int_lit(20)]),
        Span::dummy(),
    );
    let present = Expr::new(
        ExprKind::ArrayAccess {
            array: Box::new(array.clone()),
            index: Box::new(Expr::int_lit(1)),
        },
        Span::dummy(),
    );
    let missing = Expr::new(
        ExprKind::ArrayAccess {
            array: Box::new(array),
            index: Box::new(Expr::int_lit(4)),
        },
        Span::dummy(),
    );

    assert!(!expr_is_observable(&present));
    assert!(!expr_effect(&present).may_throw);
    assert!(!expr_effect(&present).writes_globals);
    assert!(expr_is_observable(&missing));
    assert!(expr_effect(&missing).may_throw);
    assert!(expr_effect(&missing).writes_globals);
}

/// Verifies a read-only runtime registry probe no longer inherits the all-effects fallback.
#[test]
fn test_effect_analysis_refines_read_only_builtin_metadata() {
    let expr = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from("function_exists"),
            args: vec![Expr::string_lit("strlen")],
        },
        Span::dummy(),
    );

    assert!(!expr_has_side_effects(&expr));
    assert!(!expr_effect(&expr).may_throw);
    assert!(!expr_is_observable(&expr));
}

/// Verifies catchable builtin validation errors remain visible to try/catch pruning.
#[test]
fn test_effect_analysis_preserves_throwing_builtin_metadata() {
    let expr = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from("clamp"),
            args: vec![
                Expr::int_lit(5),
                Expr::int_lit(10),
                Expr::int_lit(0),
            ],
        },
        Span::dummy(),
    );

    assert!(expr_effect(&expr).may_throw);
    assert!(expr_is_observable(&expr));

    let statement = Stmt::new(StmtKind::ExprStmt(expr), Span::dummy());
    assert_eq!(
        prune_constant_control_flow(vec![statement.clone()]),
        vec![statement.clone()]
    );
    assert_eq!(eliminate_dead_code(vec![statement.clone()]), vec![statement]);
}

/// Verifies `sleep()`/`usleep()` keep their catchable negative-duration `ValueError` visible to
/// try/catch pruning: C `sleep()`/`usleep()` take unsigned parameters, so the lowering raises
/// PHP's `ValueError` for a negative duration, and the call must stay throwing and observable —
/// otherwise dead-code elimination would drop the diagnostic and try/catch pruning would remove
/// the `try` that must catch it.
#[test]
fn test_effect_analysis_preserves_sleep_usleep_throwing_metadata() {
    for (name, arg) in [("sleep", -1), ("usleep", -5)] {
        let expr = Expr::new(
            ExprKind::FunctionCall {
                name: Name::from(name),
                args: vec![Expr::int_lit(arg)],
            },
            Span::dummy(),
        );

        assert!(expr_effect(&expr).may_throw, "{name}");
        assert!(expr_is_observable(&expr), "{name}");

        let statement = Stmt::new(StmtKind::ExprStmt(expr), Span::dummy());
        assert_eq!(
            prune_constant_control_flow(vec![statement.clone()]),
            vec![statement.clone()],
            "{name}"
        );
        assert_eq!(eliminate_dead_code(vec![statement.clone()]), vec![statement], "{name}");
    }
}

/// Verifies callback builtins combine a known callback summary with intrinsic array work.
#[test]
fn test_effect_analysis_refines_builtin_with_known_pure_callback() {
    let callback = Expr::new(
        ExprKind::FirstClassCallable(CallableTarget::Function(Name::from("strlen"))),
        Span::dummy(),
    );
    let expr = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from("array_map"),
            args: vec![
                callback,
                Expr::new(
                    ExprKind::ArrayLiteral(vec![Expr::string_lit("a")]),
                    Span::dummy(),
                ),
            ],
        },
        Span::dummy(),
    );

    assert!(!expr_has_side_effects(&expr));
    assert!(!expr_effect(&expr).may_throw);
    assert!(!expr_is_observable(&expr));
}

/// Verifies that a user-defined function whose body consists solely of a pure
/// builtin call (`strlen`) is classified as `Effect::PURE`.
#[test]
fn test_program_function_effects_recognize_pure_user_functions() {
    let program = vec![Stmt::new(
        StmtKind::FunctionDecl {
            name: "len3".to_string(),
            type_params: Vec::new(),
            params: Vec::new(),
            param_attributes: Vec::new(),
            variadic: None,
            variadic_by_ref: false,
            variadic_type: None,
            return_type: None,
            by_ref_return: false,
            body: vec![Stmt::new(
                StmtKind::Return(Some(Expr::new(
                    ExprKind::FunctionCall {
                        name: Name::from("strlen"),
                        args: vec![Expr::string_lit("abc")],
                    },
                    Span::dummy(),
                ))),
                Span::dummy(),
            )],
        },
        Span::dummy(),
    )];

    let (function_effects, _, _) = compute_program_callable_effects(&program);

    assert_eq!(function_effects.get("len3"), Some(&Effect::PURE));
}

/// Verifies that a wrapper function calling a function that throws is classified
/// as `PURE` with `side_effects` and `may_throw` — the throw does not make the
/// wrapper non-pure, but it does propagate the exception potential.
#[test]
fn test_program_function_effects_propagate_throwing_calls() {
    let program = vec![
        Stmt::new(
            StmtKind::FunctionDecl {
                name: "boom".to_string(),
                type_params: Vec::new(),
                params: Vec::new(),
                param_attributes: Vec::new(),
                variadic: None,
                variadic_by_ref: false,
                variadic_type: None,
                return_type: None,
                by_ref_return: false,
                body: vec![Stmt::new(
                    StmtKind::Throw(Expr::new(
                        ExprKind::NewObject {
                            class_name: Name::from("Exception"),
                            args: Vec::new(),
                        },
                        Span::dummy(),
                    )),
                    Span::dummy(),
                )],
            },
            Span::dummy(),
        ),
        Stmt::new(
            StmtKind::FunctionDecl {
                name: "wrapper".to_string(),
                type_params: Vec::new(),
                params: Vec::new(),
                param_attributes: Vec::new(),
                variadic: None,
                variadic_by_ref: false,
                variadic_type: None,
                return_type: None,
                by_ref_return: false,
                body: vec![Stmt::new(
                    StmtKind::Return(Some(Expr::new(
                        ExprKind::FunctionCall {
                            name: Name::from("boom"),
                            args: Vec::new(),
                        },
                        Span::dummy(),
                    ))),
                    Span::dummy(),
                )],
            },
            Span::dummy(),
        ),
    ];

    let (function_effects, _, _) = compute_program_callable_effects(&program);

    assert_eq!(
        function_effects.get("wrapper"),
        Some(&Effect::PURE.with_side_effects().with_may_throw())
    );
}

/// Declared dynamic int returns can throw, while inferred and native int returns stay pure.
#[test]
fn test_function_effects_keep_declared_int_return_verification() {
    let tokens = crate::lexer::tokenize("<?php function checked(mixed $input): int { return $input; } function inferred(mixed $input) { return $input; } function nativeInt(int $input): int { return $input; } function changed(int $input, mixed $replacement): int { $input = $replacement; return $input; } function relay(int $input): int { return NATIVEINT($input); } function strlen(mixed $input): mixed { return $input; } function shadowed(mixed $input): int { return STRLEN($input); }").unwrap();
    let program = crate::parser::parse(&tokens).unwrap();
    let (effects, _, _) = compute_program_callable_effects(&program);
    assert!(effects["checked"].may_throw);
    assert!(effects["changed"].may_throw);
    assert_eq!(effects["inferred"], Effect::PURE);
    assert_eq!(effects["nativeInt"], Effect::PURE);
    assert_eq!(effects["relay"], Effect::PURE);
    assert!(effects["shadowed"].may_throw);
}

/// Static publication preserves cleanup callbacks even when its initializer is a pure scalar.
#[test]
fn test_effect_analysis_preserves_static_binding_exception_boundaries() {
    let source = "<?php class StaticEffectOwner { public function __destruct() { \
        throw new RuntimeException('retired'); } } $value=new StaticEffectOwner(); \
        try { static $value=1; } catch (Throwable $error) { echo 'caught'; } finally { echo 'done'; }";
    let program = crate::parser::parse(&crate::lexer::tokenize(source).unwrap()).unwrap();
    let StmtKind::Try { try_body, .. } = &program.last().unwrap().kind else { panic!("static try fixture"); };
    let effect = stmt_effect(&try_body[0]);
    assert!(effect.may_throw && effect.has_side_effects && effect.writes_globals);
    for optimized in [prune_constant_control_flow(program.clone()), eliminate_dead_code(program)] {
        assert!(optimized.iter().any(|statement| matches!(&statement.kind,
            StmtKind::Try { catches, finally_body: Some(_), .. } if !catches.is_empty())),
            "{optimized:?}");
    }
}

/// Reference formation survives DCE, while deferred body effects remain separate from creation.
#[test]
fn test_reference_capture_creation_survives_dead_expression_elimination() {
    for (capture, observable) in [("&$missing", true), ("$existing", false)] {
        let source = format!("<?php (function() use ({capture}) {{ echo 'deferred'; throw new Exception(); }});");
        let program = crate::parser::parse(&crate::lexer::tokenize(&source).unwrap()).unwrap();
        let StmtKind::ExprStmt(expr) = &program[0].kind else { panic!("expected closure creation") };
        let effect = expr_effect(expr);
        assert_eq!(effect.has_side_effects, observable);
        assert!(!effect.may_throw, "a deferred body cannot throw at creation");
        let optimized = eliminate_dead_code(program);
        assert_eq!(optimized.iter().any(|statement| matches!(statement.kind, StmtKind::ExprStmt(_))), observable);
    }
}

/// Caller reference formation stays observable even when a declared callable body does nothing.
#[test]
fn test_reference_parameter_bindings_are_observable_for_empty_bodies() {
    let source = "<?php function refEmpty(mixed &$value):void {} function valueEmpty(mixed $value):void {} class RefEffectHost {public static function stat(mixed &$value):void {} public function inst(mixed &$value):void {}}";
    let program = crate::parser::parse(&crate::lexer::tokenize(source).unwrap()).unwrap();
    let (functions, statics, methods) = compute_program_callable_effects(&program);
    assert!(functions["refEmpty"].has_side_effects);
    assert!(!functions["refEmpty"].may_throw);
    assert_eq!(functions["valueEmpty"], Effect::PURE);
    assert!(statics["RefEffectHost::stat"].has_side_effects);
    assert!(methods["RefEffectHost::inst"].has_side_effects);
    for (signature, observable) in [("mixed &$value", true), ("mixed $value", false)] {
        let source = format!("<?php $callback=function({signature}):void {{}};");
        let program = crate::parser::parse(&crate::lexer::tokenize(&source).unwrap()).unwrap();
        let StmtKind::Assign { value, .. } = &program[0].kind else { panic!("expected closure assignment") };
        let effect = crate::optimize::effects::expr_call_effect(value);
        assert_eq!(effect.has_side_effects, observable);
        assert!(!effect.may_throw);
    }
}
