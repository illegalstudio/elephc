//! Purpose:
//! Regression tests for the `writes_globals` effect bit: callables that
//! declare `global` or invoke warning handlers must be flagged, warning-free
//! builtins stay precise, and pure builtins must stay free of by-ref params.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - `writes_globals` feeds top-level propagation invalidation only; it must
//!   not change `is_observable`, so DCE decisions stay identical.

use super::*;

/// Builds a zero-parameter `FunctionDecl` statement with the given body.
fn function_decl(name: &str, body: Vec<Stmt>) -> Stmt {
    Stmt::new(
        StmtKind::FunctionDecl {
            name: name.to_string(),
            type_params: Vec::new(),
            params: Vec::new(),
            param_attributes: Vec::new(),
            variadic: None,
            variadic_by_ref: false,
            variadic_type: None,
            return_type: None,
            by_ref_return: false,
            body,
        },
        Span::dummy(),
    )
}

/// A body declaring `global $g;` and assigning it is flagged `writes_globals`.
#[test]
fn test_global_declaring_function_writes_globals() {
    let program = vec![function_decl(
        "f",
        vec![
            Stmt::new(
                StmtKind::Global {
                    vars: vec!["g".to_string()],
                },
                Span::dummy(),
            ),
            Stmt::assign("g", Expr::int_lit(1)),
        ],
    )];

    let (function_effects, _, _) = compute_program_callable_effects(&program);

    assert!(
        function_effects.get("f").unwrap().writes_globals,
        "a body declaring `global` must be flagged writes_globals"
    );
}

/// A body holding only `global $g;` is observable: the declaration creates the global, so a
/// call to it must not be removed.
#[test]
fn test_bare_global_declaration_is_observable() {
    let program = vec![function_decl(
        "f",
        vec![Stmt::new(
            StmtKind::Global {
                vars: vec!["g".to_string()],
            },
            Span::dummy(),
        )],
    )];

    let (function_effects, _, _) = compute_program_callable_effects(&program);

    assert!(
        function_effects.get("f").unwrap().has_side_effects,
        "a bare `global` declaration creates the global and must stay observable"
    );
}

/// The flag propagates transitively: a wrapper calling a global-writing
/// function is itself flagged.
#[test]
fn test_writes_globals_propagates_through_calls() {
    let program = vec![
        function_decl(
            "f",
            vec![
                Stmt::new(
                    StmtKind::Global {
                        vars: vec!["g".to_string()],
                    },
                    Span::dummy(),
                ),
                Stmt::assign("g", Expr::int_lit(1)),
            ],
        ),
        function_decl(
            "h",
            vec![Stmt::new(
                StmtKind::ExprStmt(Expr::new(
                    ExprKind::FunctionCall {
                        name: Name::from("f"),
                        args: Vec::new(),
                    },
                    Span::dummy(),
                )),
                Span::dummy(),
            )],
        ),
    ];

    let (function_effects, _, _) = compute_program_callable_effects(&program);

    assert!(
        function_effects.get("h").unwrap().writes_globals,
        "writes_globals must propagate through direct calls"
    );
}

/// A pure body — and a body calling only a known builtin — is not flagged.
#[test]
fn test_builtin_only_function_does_not_write_globals() {
    let program = vec![function_decl(
        "len",
        vec![Stmt::new(
            StmtKind::Return(Some(Expr::new(
                ExprKind::FunctionCall {
                    name: Name::from("strlen"),
                    args: vec![Expr::string_lit("abc")],
                },
                Span::dummy(),
            ))),
            Span::dummy(),
        )],
    )];

    let (function_effects, _, _) = compute_program_callable_effects(&program);

    assert!(
        !function_effects.get("len").unwrap().writes_globals,
        "warning-free strlen does not write PHP globals"
    );
}

/// A call to an unknown symbol stays conservative: flagged.
#[test]
fn test_unknown_callee_conservatively_writes_globals() {
    let expr = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from("totally_unknown_symbol"),
            args: Vec::new(),
        },
        Span::dummy(),
    );

    assert!(
        expr_effect(&expr).writes_globals,
        "unknown callees must stay conservative for globals"
    );
}

/// A warning-capable builtin can invoke an error handler that writes globals or throws.
#[test]
fn test_warning_builtin_call_can_write_globals_through_handler() {
    let expr = Expr::new(
        ExprKind::FunctionCall {
            name: Name::from("sort"),
            args: vec![Expr::var("a")],
        },
        Span::dummy(),
    );

    assert!(
        expr_effect(&expr).writes_globals,
        "warning handlers can write PHP globals even for registry builtins"
    );
    assert!(expr_effect(&expr).may_throw);
}

/// Every builtin with static pure/non-throwing semantics must be by-value only:
/// `propagate_args` substitution into pure calls relies on it.
#[test]
fn test_pure_builtin_semantics_have_no_by_ref_params() {
    for name in crate::builtins::registry::names() {
        let Some(def) = crate::builtins::registry::lookup(name) else {
            continue;
        };
        if !matches!(
            def.spec.semantics.effects,
            crate::builtins::semantics::BuiltinEffects::Static(effects) if effects.is_empty()
        ) {
            continue;
        }
        assert!(
            def.ref_params.iter().all(|by_ref| !by_ref),
            "pure-non-throwing builtin `{name}` must not take by-ref parameters"
        );
    }
}
