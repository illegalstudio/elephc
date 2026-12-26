//! Purpose:
//! Prunes constant control-flow statements cases.
//! Rewrites statements or expressions whose compile-time condition is known while preserving required effects.
//!
//! Called from:
//! - `crate::optimize::control::prune`
//!
//! Key details:
//! - Loop exits, empty bodies, and effectful conditions must be handled before removing structural statements.

use super::super::*;
use super::expr::prune_expr;
use super::loop_exit::block_contains_loop_exit;

/// Recursively processes a block of statements, pruning each one and stopping early
/// if a statement has a terminal effect (return, throw, break, etc.) that prevents
/// fallthrough. Preserves effectful statements even when they produce unused results.
pub(crate) fn prune_block(body: Vec<Stmt>) -> Vec<Stmt> {
    let mut pruned = Vec::new();
    for stmt in body {
        let pruned_stmt = prune_stmt(stmt);
        let stops_here = pruned_stmt
            .last()
            .is_some_and(|stmt| !matches!(stmt_terminal_effect(stmt), TerminalEffect::FallsThrough));
        pruned.extend(pruned_stmt);
        if stops_here {
            break;
        }
    }
    pruned
}

/// Puts the attributes written on one statement back on the declaration a pass rebuilt from it.
///
/// Only declarations carry attributes, and rewriting one yields that single declaration.
pub(in crate::optimize) fn restore_declaration_attributes(
    attributes: Vec<crate::parser::ast::AttributeGroup>,
    rebuilt: &mut [Stmt],
) {
    if let (false, [declaration]) = (attributes.is_empty(), rebuilt) {
        declaration.attributes = attributes;
    }
}

/// Rewrites a single statement, recursively pruning expressions and child blocks.
/// For If/While/DoWhile/For/Switch/Try, applies constant folding to conditions and
/// bodies while preserving required side-effect evaluations. Removes effect-free
/// expression statements. Returns a vec to allow statement expansion (e.g., a
/// do-while with false condition becoming just its body).
pub(crate) fn prune_stmt(stmt: Stmt) -> Vec<Stmt> {
    let profile = stmt.profile();
    let attributes = stmt.attributes.clone();
    let mut pruned = crate::source::with_parse_mode(profile, || prune_stmt_in_source_mode(stmt));
    restore_declaration_attributes(attributes, &mut pruned);
    pruned
}

/// Prunes one statement while reconstructed nodes inherit its physical source mode.
fn prune_stmt_in_source_mode(stmt: Stmt) -> Vec<Stmt> {
    let span = stmt.span;
    let source_mode = stmt.source_mode;
    let strict_types = stmt.strict_types;
    match stmt.kind {
        StmtKind::Echo(expr) => vec![Stmt {
            kind: StmtKind::Echo(prune_expr(expr)),
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::Assign { name, value } => vec![Stmt {
            kind: StmtKind::Assign {
                name,
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::RefAssign { target, source } => vec![Stmt {
            kind: StmtKind::RefAssign { target, source },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => prune_if_chain(condition, then_body, elseif_clauses, else_body),
        StmtKind::IfDef {
            symbol,
            then_body,
            else_body,
        } => {
            let then_body = prune_block(then_body);
            let else_body = normalize_optional_block(else_body.map(prune_block));
            if then_body.is_empty() && else_body.is_none() {
                Vec::new()
            } else {
                vec![Stmt {
                    kind: StmtKind::IfDef {
                        symbol,
                        then_body,
                        else_body,
                    },
                    span,
            source_mode,
            strict_types,
                    attributes: Vec::new(),
                }]
            }
        }
        StmtKind::While { condition, body } => {
            let condition = prune_expr(condition);
            match scalar_value(&condition) {
                Some(value) if !value.truthy() => Vec::new(),
                _ => normalize_while_stmt(
                    condition,
                    prune_block(body),
                    span,
                    source_mode,
                    strict_types,
                ),
            }
        }
        StmtKind::DoWhile { body, condition } => {
            let condition = prune_expr(condition);
            // A trailing `continue` reaches the test exactly as falling off the body does, so it
            // is dropped before deciding whether a false test lets the body run inline.
            let body = strip_trailing_terminator(prune_block(body), TailTerminator::LoopContinue);
            match scalar_value(&condition) {
                Some(value) if !value.truthy() && !block_contains_loop_exit(&body) => body,
                _ => normalize_do_while_stmt(body, condition, span, source_mode, strict_types),
            }
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            let init = prune_for_clause(init);
            let condition = condition.map(prune_expr);
            let update = prune_for_clause(update);
            match condition.as_ref().and_then(scalar_value) {
                Some(value) if !value.truthy() => init.map(|stmt| vec![*stmt]).unwrap_or_default(),
                _ => normalize_for_stmt(
                    init,
                    condition,
                    update,
                    prune_block(body),
                    span,
                    source_mode,
                    strict_types,
                ),
            }
        }
        StmtKind::Foreach {
            array,
            key_var,
            value_var,
            value_by_ref,
            body,
        } => vec![Stmt {
            kind: StmtKind::Foreach {
                array: prune_expr(array),
                key_var,
                value_var,
                value_by_ref,
                body: strip_trailing_terminator(prune_block(body), TailTerminator::LoopContinue),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => prune_switch_stmt(subject, cases, default, span, source_mode, strict_types),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            let try_body = prune_block(try_body);
            let catches = normalize_catch_clauses(catches
                .into_iter()
                .map(|catch| crate::parser::ast::CatchClause {
                    exception_type_args: catch.exception_type_args,
                exception_types: catch.exception_types,
                    variable: catch.variable,
                    body: prune_block(catch.body),
                })
                .collect());
            let finally_body = normalize_optional_block(finally_body.map(prune_block));

            if catches.is_empty() && finally_body.is_some() && try_body.len() == 1 {
                if let StmtKind::Try {
                    try_body: inner_try_body,
                    catches: inner_catches,
                    finally_body: None,
                } = &try_body[0].kind
                {
                    return vec![Stmt {
                        kind: StmtKind::Try {
                            try_body: inner_try_body.clone(),
                            catches: inner_catches.clone(),
                            finally_body,
                        },
                        span,
            source_mode,
            strict_types,
                        attributes: Vec::new(),
                    }];
                }
            }

            let (mut hoisted_prefix, try_body) =
                split_hoistable_try_prefix(try_body, finally_body.is_some());

            let mut remaining = if try_body.is_empty() {
                finally_body.unwrap_or_default()
            } else if !block_may_throw(&try_body) {
                if let Some(finally_body) = finally_body {
                    // Flattening `try { B } finally { F }` into `B; F` is only sound when every
                    // path through B reaches its end: a nested `return` / `break` / `continue`
                    // still runs F under PHP, and would skip the inlined copy.
                    if matches!(block_terminal_effect(&try_body), TerminalEffect::FallsThrough)
                        && !block_has_early_exit(&try_body, 0)
                    {
                        let mut stmts = try_body;
                        stmts.extend(finally_body);
                        stmts
                    } else {
                        vec![Stmt {
                            kind: StmtKind::Try {
                                try_body,
                                catches,
                                finally_body: Some(finally_body),
                            },
                            span,
            source_mode,
            strict_types,
                            attributes: Vec::new(),
                        }]
                    }
                } else {
                    try_body
                }
            } else if catches.is_empty() && finally_body.is_none() {
                try_body
            } else {
                vec![Stmt {
                    kind: StmtKind::Try {
                        try_body,
                        catches,
                        finally_body,
                    },
                    span,
            source_mode,
            strict_types,
                    attributes: Vec::new(),
                }]
            };
            hoisted_prefix.append(&mut remaining);
            hoisted_prefix
        }
        StmtKind::NamespaceBlock { name, body } => vec![Stmt {
            kind: StmtKind::NamespaceBlock {
                name,
                body: prune_block(body),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::FunctionDecl {
            by_ref_return,
            name,
            type_params,
            params,
            param_attributes,
            variadic,
            variadic_by_ref,
            variadic_type,
            return_type,
            body,
        } => {
            let reference_parameters = reference_parameter_names(&params, variadic.as_deref(), variadic_by_ref);
            let facts = ReturnBoundaryFacts::new(return_type.as_ref(),
                params.iter().map(|(name, hint, ..)| (name.as_str(), hint.as_ref())), &body);
            vec![Stmt {
                kind: StmtKind::FunctionDecl {
                    by_ref_return, name, type_params, params, param_attributes,
                    variadic, variadic_by_ref, variadic_type, return_type,
                    body: with_return_boundary_facts(Some(&facts), ||
                        with_reference_parameter_scope(by_ref_return, reference_parameters, ||
                            prune_function_body(body, by_ref_return))),
                },
                span, source_mode, strict_types, attributes: Vec::new(),
            }]
        },
        StmtKind::Return(expr) => vec![Stmt {
            kind: StmtKind::Return(expr.map(prune_expr)),
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::ClassDecl {
            generics,
            name,
            extends,
            implements,
            is_abstract,
            is_final,
            is_readonly_class,
            trait_uses,
            properties,
            methods,
        constants,
        } => {
            let parent_name = extends.as_ref().map(|parent| parent.as_str().to_string());
            let methods = methods
                .into_iter()
                .map(|method| prune_method(method, &name, parent_name.as_deref()))
                .collect();
            vec![Stmt {
                kind: StmtKind::ClassDecl {
                    generics,
                    name,
                    extends,
                    implements,
                    is_abstract,
                    is_final,
                    is_readonly_class,
                    trait_uses,
                    properties,
                    methods,
                constants,
                },
                span,
            source_mode,
            strict_types,
                attributes: Vec::new(),
            }]
        }
        StmtKind::ExprStmt(expr) => {
            let expr = prune_expr(expr);
            if expr_is_observable(&expr) {
                vec![Stmt {
                    kind: StmtKind::ExprStmt(expr),
                    span,
            source_mode,
            strict_types,
                    attributes: Vec::new(),
                }]
            } else {
                Vec::new()
            }
        }
        StmtKind::EnumDecl {
            name,
            generics,
            backing_type,
            cases,
            implements,
            trait_uses,
            methods,
            constants,
        } => vec![Stmt {
            kind: StmtKind::EnumDecl {
                name,
                generics,
                backing_type,
                cases,
                implements,
                trait_uses,
                methods: methods.into_iter().map(prune_method_without_context).collect(),
                constants,
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::PackedClassDecl { name, fields } => vec![Stmt {
            kind: StmtKind::PackedClassDecl { name, fields },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::InterfaceDecl {
            generics,
            name,
            extends,
            properties,
            methods,
        constants,
        } => vec![Stmt {
            kind: StmtKind::InterfaceDecl {
                generics,
                name,
                extends,
                properties,
                methods: methods
                    .into_iter()
                    .map(prune_method_without_context)
                    .collect(),
            constants,
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::TraitDecl {
            name,
            generics,
            trait_uses,
            properties,
            methods,
        constants,
        } => vec![Stmt {
            kind: StmtKind::TraitDecl {
                name,
                generics,
                trait_uses,
                properties,
                methods: methods
                    .into_iter()
                    .map(prune_method_without_context)
                    .collect(),
            constants,
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        kind => vec![Stmt { kind, span, source_mode, strict_types, attributes: Vec::new() }],
    }
}

/// Rewrites a class method body with class context set for effect tracking, then
/// applies prune_block to the body. The class_name and parent_name are stored in
/// ClassEffectContext to correctly model inherited member effects.
pub(crate) fn prune_method(
    method: ClassMethod,
    class_name: &str,
    parent_name: Option<&str>,
) -> ClassMethod {
    let context = ClassEffectContext {
        class_name: class_name.to_string(),
        parent_name: parent_name.map(str::to_string),
    };
    let by_ref_return = method.by_ref_return;
    let reference_parameters = reference_parameter_names(&method.params,
        method.variadic.as_deref(), method.variadic_by_ref);
    let return_facts = ReturnBoundaryFacts::new(method.return_type.as_ref(),
        method.params.iter().map(|(name, hint, ..)| (name.as_str(), hint.as_ref())), &method.body);
    ClassMethod {
        body: with_class_effect_context(Some(context), || {
            with_return_boundary_facts(Some(&return_facts), ||
                with_reference_parameter_scope(by_ref_return, reference_parameters, ||
                    prune_function_body(method.body, by_ref_return)))
        }),
        ..method
    }
}

/// Rewrites a class method body without class context, used for interfaces and traits
/// where inherited effects cannot be resolved. Sets ClassEffectContext to None.
pub(crate) fn prune_method_without_context(method: ClassMethod) -> ClassMethod {
    let by_ref_return = method.by_ref_return;
    let reference_parameters = reference_parameter_names(&method.params,
        method.variadic.as_deref(), method.variadic_by_ref);
    let return_facts = ReturnBoundaryFacts::new(method.return_type.as_ref(),
        method.params.iter().map(|(name, hint, ..)| (name.as_str(), hint.as_ref())), &method.body);
    ClassMethod {
        body: with_class_effect_context(None, || with_return_boundary_facts(Some(&return_facts),
            || with_reference_parameter_scope(by_ref_return, reference_parameters, ||
                prune_function_body(method.body, by_ref_return)))),
        ..method
    }
}

/// Prunes a function or method body and drops a redundant trailing `return;`: falling off the
/// end of a body returns `null` exactly as the bare `return` does, so the terminator only adds
/// an extra exit edge for later passes. By-reference-returning functions keep it because PHP
/// reports their implicit `null` differently, and generators keep it so the generator pipeline
/// sees the body it validated.
pub(crate) fn prune_function_body(body: Vec<Stmt>, by_ref_return: bool) -> Vec<Stmt> {
    let body = crate::optimize::generator_bodies::rewrite_preserving_yield(body, prune_block);
    if by_ref_return
        || !tail_carries_terminator(&body, TailTerminator::FunctionReturn)
        || crate::types::checker::yield_validation::body_contains_yield(&body)
    {
        return body;
    }
    strip_trailing_terminator(body, TailTerminator::FunctionReturn)
}

/// Prunes a for-loop clause (init/condition/update) by applying prune_stmt and
/// returning the first resulting statement, or None if the clause was pruned away.
pub(crate) fn prune_for_clause(stmt: Option<Box<Stmt>>) -> Option<Box<Stmt>> {
    let stmt = stmt?;
    prune_stmt(*stmt).into_iter().next().map(Box::new)
}
