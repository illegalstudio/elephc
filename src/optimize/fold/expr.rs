//! Purpose:
//! Implements constant-folding support for expr expressions.
//! Evaluates compile-time scalar cases that are safe to replace with literal AST nodes.
//!
//! Called from:
//! - `crate::optimize::fold`
//!
//! Key details:
//! - Folding must respect PHP coercions, truthiness, numeric edge cases, and runtime error boundaries.

use super::super::*;
use super::super::{fold_block, try_prune_match_expr};
use super::casts::try_fold_cast;
use super::ops::{
    try_fold_array_access, try_fold_binary_op, try_fold_bit_not, try_fold_negate, try_fold_not,
    try_fold_null_coalesce, try_fold_short_ternary, try_fold_ternary,
};
use std::cell::{Cell, RefCell};

thread_local! {
    /// Local read substitutions active while a literal-foreach body is being folded.
    ///
    /// A loop with both a key and a value nests one substitution inside the other, and a read
    /// has to see the innermost scope that names it: the key must not hide the value.
    static VARIABLE_SUBSTITUTIONS: RefCell<Vec<(String, Expr)>> = const { RefCell::new(Vec::new()) };
    /// Variable watched by the literal-foreach reflection probe.
    static REFLECTION_PROBE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Whether the watched variable reached a Reflection constructor argument.
    static REFLECTION_MATCH: Cell<bool> = const { Cell::new(false) };
}

/// Runs `fold` with reads of `name` replaced by `replacement`.
///
/// The literal-foreach unroller substitutes the loop variable before the checker sees the
/// body, which is what turns `new ReflectionFunction($fn)` into a statically-known target.
/// The thread-local keeps every existing `fold_expr` call site unchanged; the guard clears it
/// even if a fold panics.
pub(in crate::optimize) fn with_variable_substitution<R>(
    name: &str,
    replacement: &Expr,
    fold: impl FnOnce() -> R,
) -> R {
    struct PopSubstitution;
    impl Drop for PopSubstitution {
        /// Removes this scope's substitution, revealing the enclosing one again.
        fn drop(&mut self) {
            VARIABLE_SUBSTITUTIONS.with(|slot| {
                slot.borrow_mut().pop();
            });
        }
    }
    VARIABLE_SUBSTITUTIONS.with(|slot| {
        slot.borrow_mut()
            .push((name.to_string(), replacement.clone()));
    });
    let _pop = PopSubstitution;
    fold()
}

/// Normalizes one literal array-key expression to the int-or-string key PHP stores.
///
/// Returns the literal the loop variable observes and whether it is an integer, so the
/// literal-foreach unroller can also track PHP's next auto index. Delegates key identity to the
/// shared `fold::array_key` rule, which is the single compile-time twin of the runtime hash
/// table's conversions.
///
/// Lossy float keys decline because the shared rule refuses to fold a conversion PHP 8.5
/// deprecates; an unrolled loop has no array creation left to warn from. A `null` key still
/// normalizes to `""`, matching the compiler's existing handling of the same literal outside a
/// loop.
pub(in crate::optimize) fn normalized_literal_array_key(expr: &Expr) -> Option<(Expr, bool)> {
    let value = super::scalar_value(expr)?;
    match super::array_key::php_array_key(&value)? {
        super::array_key::PhpArrayKey::Int(value) => Some((
            Expr::new(ExprKind::IntLiteral(value), expr.span),
            true,
        )),
        super::array_key::PhpArrayKey::Str(value) => Some((
            Expr::new(ExprKind::StringLiteral(value), expr.span),
            false,
        )),
    }
}

/// Returns whether a simple loop body constructs a Reflection object from the loop variable.
///
/// The unroller is intentionally limited to this shape: arbitrary literal loops must keep
/// their ordinary iterator lowering, while `new ReflectionFunction($name)` and its siblings
/// need a literal constructor target before the checker runs.
pub(in crate::optimize) fn body_mentions_reflection_constructor(body: &[Stmt], variable: &str) -> bool {
    REFLECTION_MATCH.with(|flag| flag.set(false));
    REFLECTION_PROBE.with(|probe| *probe.borrow_mut() = Some(variable.to_string()));
    for statement in body {
        let _ = fold_stmt(statement.clone());
    }
    REFLECTION_PROBE.with(|probe| *probe.borrow_mut() = None);
    REFLECTION_MATCH.with(Cell::get)
}

/// Folds default expressions in function parameters.
/// Returns a new parameter list with each parameter's default expression folded.
pub(in crate::optimize) fn fold_params(
    params: Vec<(
        String,
        Option<crate::parser::ast::TypeExpr>,
        Option<Expr>,
        bool,
    )>,
) -> Vec<(
    String,
    Option<crate::parser::ast::TypeExpr>,
    Option<Expr>,
    bool,
)> {
    params
        .into_iter()
        .map(|(name, type_expr, default, is_ref)| (name, type_expr, default.map(fold_parameter_default), is_ref))
        .collect()
}

thread_local! {
    /// Set while a parameter default is folded (see [`fold_parameter_default`]).
    static FOLDING_PARAMETER_DEFAULT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Folds a parameter default as php-src's `zend_eval_const_expr` does: a conditional whose
/// condition does not fold keeps its branches as written. Whether a branch was folded decides
/// whether its value is an interned or immutable literal, which `RECV_INIT` caches, or one
/// built on each call (`crate::ir_lower::initializer_reads::parameter_default_is_refcounted`).
fn fold_parameter_default(default: Expr) -> Expr {
    let previous = FOLDING_PARAMETER_DEFAULT.with(|flag| flag.replace(true));
    let folded = fold_expr(default);
    FOLDING_PARAMETER_DEFAULT.with(|flag| flag.set(previous));
    folded
}

/// Reports whether a conditional with folded condition `condition` keeps its branches as
/// written: inside a parameter default, when the condition is not a literal.
fn keeps_conditional_branches(condition: &Expr) -> bool {
    FOLDING_PARAMETER_DEFAULT.with(|flag| flag.get()) && super::scalar::scalar_value(condition).is_none()
}

/// Folds default expressions in a class property declaration.
pub(in crate::optimize) fn fold_property(property: ClassProperty) -> ClassProperty {
    ClassProperty {
        name: property.name,
        visibility: property.visibility,
        set_visibility: property.set_visibility,
        type_expr: property.type_expr,
        hooks: property.hooks,
        readonly: property.readonly,
        is_final: property.is_final,
        is_static: property.is_static,
        is_abstract: property.is_abstract,
        by_ref: property.by_ref,
        is_promoted: property.is_promoted,
        default: property.default.map(fold_expr),
        span: property.span,
        attributes: property.attributes,
    }
}

/// Folds default expressions and block body in a class method declaration.
pub(in crate::optimize) fn fold_method(method: ClassMethod) -> ClassMethod {
    let body = super::super::target_guards::fold_callable_body(
        method.body,
        method.params.iter().filter(|(_, _, _, by_ref)| *by_ref)
            .map(|(name, _, _, _)| name.as_str()),
    );
    ClassMethod {
        name: method.name,
        // A REBUILD. Folding rewrites a body, never a declaration's type parameters.
        type_params: method.type_params,
        visibility: method.visibility,
        is_static: method.is_static,
        is_abstract: method.is_abstract,
        is_final: method.is_final,
        has_body: method.has_body,
        params: fold_params(method.params),
        param_attributes: method.param_attributes,
        variadic: method.variadic,
        variadic_by_ref: method.variadic_by_ref,
        variadic_type: method.variadic_type,
        return_type: method.return_type,
        by_ref_return: method.by_ref_return,
        body,
        span: method.span,
        attributes: method.attributes,
    }
}

/// Folds the optional value expression in an enum case declaration.
pub(in crate::optimize) fn fold_enum_case(case: EnumCaseDecl) -> EnumCaseDecl {
    EnumCaseDecl {
        name: case.name,
        value: case.value.map(fold_expr),
        span: case.span,
        attributes: case.attributes,
    }
}

/// Recursively folds constant expressions in an AST expression.
///
/// Dispatches each `ExprKind` variant to the appropriate helper under `ops`,
/// `casts`, `pipes`, or `inline_closure`. Returns the folded expression, or
/// falls back to the original node when no fold is applicable. Division by
/// zero, overflow, and other PHP-runtime behaviors are intentionally left as
/// runtime decisions — this function only folds when the result is an
/// unambiguous PHP equivalent.
pub(in crate::optimize) fn fold_expr(expr: Expr) -> Expr {
    let span = expr.span;
    let kind = match expr.kind {
        kind @ ExprKind::Runtime(_) => kind,
        ExprKind::Reference(inner) => ExprKind::Reference(Box::new(fold_expr(*inner))),
        // `IncludeValue` is a transient parser node fully expanded by the resolver;
        // it can never reach this pass.
        ExprKind::IncludeValue { .. } => {
            unreachable!("ExprKind::IncludeValue must be expanded by the resolver")
        }
        ExprKind::StringLiteral(value) => ExprKind::StringLiteral(value),
        ExprKind::IntLiteral(value) => ExprKind::IntLiteral(value),
        ExprKind::FloatLiteral(value) => ExprKind::FloatLiteral(value),
        ExprKind::Variable(name) => {
            let replacement = VARIABLE_SUBSTITUTIONS.with(|slot| {
                slot.borrow()
                    .iter()
                    .rev()
                    .find(|(target, _)| name == *target)
                    .map(|(_, replacement)| replacement.kind.clone())
            });
            replacement.unwrap_or(ExprKind::Variable(name))
        }
        ExprKind::BinaryOp { left, op, right } => {
            let left = fold_expr(*left);
            let right = fold_expr(*right);
            try_fold_binary_op(&op, &left, &right).unwrap_or_else(|| ExprKind::BinaryOp {
                left: Box::new(left),
                op,
                right: Box::new(right),
            })
        }
        ExprKind::InstanceOf { value, target } => ExprKind::InstanceOf {
            value: Box::new(fold_expr(*value)),
            target: fold_instanceof_target(target),
        },
        ExprKind::BoolLiteral(value) => ExprKind::BoolLiteral(value),
        ExprKind::Null => ExprKind::Null,
        ExprKind::Negate(inner) => {
            let inner = fold_expr(*inner);
            try_fold_negate(&inner).unwrap_or_else(|| ExprKind::Negate(Box::new(inner)))
        }
        ExprKind::Not(inner) => {
            let inner = fold_expr(*inner);
            try_fold_not(&inner).unwrap_or_else(|| ExprKind::Not(Box::new(inner)))
        }
        ExprKind::BitNot(inner) => {
            let inner = fold_expr(*inner);
            try_fold_bit_not(&inner).unwrap_or_else(|| ExprKind::BitNot(Box::new(inner)))
        }
        ExprKind::Throw(inner) => ExprKind::Throw(Box::new(fold_expr(*inner))),
        ExprKind::Clone(inner) => ExprKind::Clone(Box::new(fold_expr(*inner))),
        ExprKind::ErrorSuppress(inner) => ExprKind::ErrorSuppress(Box::new(fold_expr(*inner))),
        ExprKind::Print(inner) => ExprKind::Print(Box::new(fold_expr(*inner))),
        ExprKind::NullCoalesce { value, default } => {
            let value = fold_expr(*value);
            if keeps_conditional_branches(&value) {
                return Expr::new(ExprKind::NullCoalesce { value: Box::new(value), default }, span);
            }
            let default = fold_expr(*default);
            try_fold_null_coalesce(&value, &default).unwrap_or_else(|| ExprKind::NullCoalesce {
                value: Box::new(value),
                default: Box::new(default),
            })
        }
        ExprKind::Pipe { value, callable } => {
            let value = fold_expr(*value);
            let callable = fold_expr(*callable);
            super::pipes::try_fold_pure_pipe(&value, &callable)
                .or_else(|| super::inline_closure::try_inline_closure_pipe(&value, &callable))
                .unwrap_or_else(|| ExprKind::Pipe {
                    value: Box::new(value),
                    callable: Box::new(callable),
                })
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            conditional_value_temp,
        } => {
            let target = Box::new(fold_expr(*target));
            let value = Box::new(fold_expr(*value));
            let result_target = result_target
                .map(|inner| Box::new(fold_expr(*inner)))
                .filter(|inner| inner.kind != target.kind);
            ExprKind::Assignment {
                target,
                value,
                result_target,
                prelude: fold_block(prelude),
                conditional_value_temp,
            }
        }
        ExprKind::PreIncrement(name) => ExprKind::PreIncrement(name),
        ExprKind::PostIncrement(name) => ExprKind::PostIncrement(name),
        ExprKind::PreDecrement(name) => ExprKind::PreDecrement(name),
        ExprKind::PostDecrement(name) => ExprKind::PostDecrement(name),
        ExprKind::FunctionCall { name, args } => {
            let args = args.into_iter().map(fold_expr).collect::<Vec<_>>();
            // `array_values(array_intersect($assoc, ...))` only needs the intersection's
            // VALUES. Feeding each operand's values to the intersection lets it use the
            // indexed Mixed/string path; the outer call still renumbers the sparse result
            // keys, so values and order are unchanged.
            if name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("array_values")
                && args.len() == 1
            {
                if let ExprKind::FunctionCall {
                    name: inner_name,
                    args: inner_args,
                } = &args[0].kind
                {
                    let inner_is_intersect = inner_name
                        .as_canonical()
                        .trim_start_matches('\\')
                        .eq_ignore_ascii_case("array_intersect");
                    let first_is_values = matches!(
                        inner_args.first().map(|arg| &arg.kind),
                        Some(ExprKind::FunctionCall { name, .. })
                            if name
                                .as_canonical()
                                .trim_start_matches('\\')
                                .eq_ignore_ascii_case("array_values")
                    );
                    if inner_is_intersect && inner_args.len() >= 2 && !first_is_values
                        && inner_args.iter().all(|arg| {
                            !matches!(
                                arg.kind,
                                ExprKind::Spread(_) | ExprKind::NamedArg { .. }
                            )
                        })
                    {
                        let mut rewritten = inner_args.clone();
                        for operand in &mut rewritten {
                            if !matches!(
                                operand.kind,
                                ExprKind::FunctionCall { ref name, .. }
                                    if name
                                        .as_canonical()
                                        .trim_start_matches('\\')
                                        .eq_ignore_ascii_case("array_values")
                            ) {
                                *operand = Expr::new(
                                    ExprKind::FunctionCall {
                                        name: crate::names::Name::unqualified("array_values"),
                                        args: vec![operand.clone()],
                                    },
                                    operand.span,
                                );
                            }
                        }
                        let inner = Expr::new(
                            ExprKind::FunctionCall {
                                name: inner_name.clone(),
                                args: rewritten,
                            },
                            args[0].span,
                        );
                        return Expr::new(
                            ExprKind::FunctionCall {
                                name,
                                args: vec![inner],
                            },
                            span,
                        );
                    }
                }
            }
            // The runtime `strtotime` parser does not know tzdb abbreviations and cannot
            // combine a textual date with a trailing numeric offset. A literal argument can
            // be split here: parse the zone-free text and apply the fixed offset.
            if name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("strtotime")
                && args.len() <= 2
            {
                if let Some(Expr {
                    kind: ExprKind::StringLiteral(literal),
                    span: arg_span,
                }) = args.first()
                {
                    if let Some(zone) = crate::date_time_zone::split_fixed_zone(literal) {
                        let mut call_args = vec![
                            Expr::new(ExprKind::StringLiteral(zone.stripped), *arg_span),
                            Expr::new(ExprKind::IntLiteral(zone.offset), span),
                        ];
                        if let Some(base) = args.get(1) {
                            call_args.push(base.clone());
                        }
                        return Expr::new(
                            ExprKind::StaticMethodCall {
                                receiver: crate::parser::ast::StaticReceiver::Named(
                                    crate::names::Name::unqualified("DateTime"),
                                ),
                                method: "__elephc_strtotime_zone".to_string(),
                                args: call_args,
                            },
                            span,
                        );
                    }
                }
            }
            // `str_replace([literal, ...], 'replacement', $subject)` is a chain of scalar
            // replacements. Folding it before lowering keeps the runtime's string-only
            // helper while matching PHP's array-search form for the common literal case.
            if name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("str_replace")
                && args.len() == 3
            {
                if let (
                    ExprKind::ArrayLiteral(items),
                    ExprKind::StringLiteral(replacement),
                ) = (&args[0].kind, &args[1].kind)
                {
                    if !items.is_empty()
                        && items.iter().all(|item| matches!(item.kind, ExprKind::StringLiteral(_)))
                    {
                        let mut subject = args[2].clone();
                        // PHP applies search entries left to right. Wrapping forward puts the
                        // first entry innermost, so it runs first; reversing applied the last
                        // entry before it and changed overlapping replacements.
                        for item in items.iter() {
                            subject = Expr::new(
                                ExprKind::FunctionCall {
                                    name: name.clone(),
                                    args: vec![
                                        item.clone(),
                                        Expr::new(
                                            ExprKind::StringLiteral(replacement.clone()),
                                            args[1].span,
                                        ),
                                        subject,
                                    ],
                                },
                                span,
                            );
                        }
                        return fold_expr(subject);
                    }
                }
            }
            // `array_intersect([...], [...])` over two literal arrays can be computed at
            // compile time. PHP preserves the first array's keys, including sparse integer
            // and string keys that the indexed runtime helper would renumber.
            if name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("array_intersect")
                && args.len() == 2
            {
                if let Some(folded) =
                    fold_literal_array_intersect(&args[0], &args[1], span)
                {
                    return fold_expr(folded);
                }
            }
            // Numeric HTML character references decode to UTF-8 at compile time. Only a
            // literal call whose entities are all numeric is folded; named entities and
            // non-UTF-8 encodings keep the runtime decoder's full table.
            if name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("html_entity_decode")
            {
                if let Some(decoded) = fold_numeric_html_entities(&args) {
                    return Expr::new(ExprKind::StringLiteral(decoded), span);
                }
            }
            if let Some(rebound) = namespace_fallbacks::resolve_call(&name, &args, span) {
                return fold_expr(rebound);
            }
            if let Some(folded) = try_fold_scalar_builtin(&name, &args) {
                return fold_expr(Expr::new(folded, span));
            }
            // `get_extension_funcs('intl')` enumerates the extension's compiled surface. The
            // contract owns that list, so a literal request folds to the same names the linked
            // bridge exposes; the literal-foreach unroller can then resolve each iteration.
            if name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("get_extension_funcs")
                && args.len() == 1
            {
                if let ExprKind::StringLiteral(extension) = &args[0].kind {
                    if extension.eq_ignore_ascii_case("intl") {
                        let names = elephc_builtin_contract::contracts()
                            .iter()
                            .filter(|contract| {
                                contract.module == elephc_builtin_contract::PhpModule::Intl
                                    && !contract.internal
                                    && !contract.extension
                            })
                            .map(|contract| Expr::new(
                                ExprKind::StringLiteral(contract.name.to_string()),
                                span,
                            ))
                            .collect();
                        return Expr::new(ExprKind::ArrayLiteral(names), span);
                    }
                }
            }
            // `range('A', 'D')` over two single-byte literals is the common enumeration idiom.
            // Folding it before the checker lets a literal-foreach unroller see the elements;
            // every other range shape keeps the runtime implementation.
            if name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("range")
                && args.len() == 2
            {
                if let Some(values) = fold_literal_range(&args[0], &args[1]) {
                    return Expr::new(ExprKind::ArrayLiteral(values), span);
                }
            }
            if name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("range")
            {
                if let Some(items) = fold_string_range(&args, span) {
                    return Expr::new(ExprKind::ArrayLiteral(items), span);
                }
            }
            if let Some(folded) = fold_known_class_constant_defined(&name, &args) {
                folded
            } else if name
                .as_canonical()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("function_exists")
            {
                if let ([Expr { kind: ExprKind::StringLiteral(candidate), .. }], Some(target)) =
                    (args.as_slice(), active_fold_target())
                {
                    let candidate = candidate.trim_start_matches('\\');
                    let date_alias = crate::name_resolver::is_global_date_procedural_alias(candidate);
                    if crate::builtins::registry::lookup(candidate).is_some() || date_alias {
                        let user_function = active_fold_user_function_exists(candidate);
                        let profile_builtin = crate::types::checker::builtins::is_php_visible_builtin_function_for_profile(
                            candidate,
                            crate::strict_php::is_enabled(),
                        );
                        if user_function || profile_builtin || date_alias {
                            let target_builtin = crate::types::checker::builtins::is_php_visible_builtin_function_for_target(
                                candidate,
                                crate::strict_php::is_enabled(),
                                target,
                            );
                            if user_function || target_builtin || date_alias || active_target_guard_condition() {
                                ExprKind::BoolLiteral(user_function || target_builtin || date_alias)
                            } else {
                                ExprKind::FunctionCall { name, args }
                            }
                        } else {
                            ExprKind::FunctionCall { name, args }
                        }
                    } else {
                        ExprKind::FunctionCall { name, args }
                    }
                } else {
                    ExprKind::FunctionCall { name, args }
                }
            } else {
                ExprKind::FunctionCall { name, args }
            }
        }
        ExprKind::ArrayLiteral(items) => {
            ExprKind::ArrayLiteral(items.into_iter().map(fold_expr).collect())
        }
        ExprKind::ArrayLiteralAssoc(items) => ExprKind::ArrayLiteralAssoc(
            items
                .into_iter()
                .map(|(key, value)| (fold_expr(key), fold_expr(value)))
                .collect(),
        ),
        ExprKind::ArrayReference(value) => {
            ExprKind::ArrayReference(Box::new(fold_expr(*value)))
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            let literal = ExprKind::ArrayLiteralMixed(entries.into_iter()
                .map(|entry| entry.map_exprs(fold_expr)).collect());
            crate::types::fold_spreadless_mixed_array_literal(
                &literal, crate::codegen_support::compile_php_version(),
            ).unwrap_or(literal)
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            let subject = fold_expr(*subject);
            let arms = arms
                .into_iter()
                .map(|(patterns, value)| {
                    (
                        patterns.into_iter().map(fold_expr).collect(),
                        fold_expr(value),
                    )
                })
                .collect();
            let default = default.map(|expr| Box::new(fold_expr(*expr)));
            try_prune_match_expr(subject, arms, default)
        }
        ExprKind::ArrayAccess { array, index } => {
            let array = fold_expr(*array);
            let index = fold_expr(*index);
            try_fold_array_access(&array, &index).unwrap_or_else(|| ExprKind::ArrayAccess {
                array: Box::new(array),
                index: Box::new(index),
            })
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            let condition = fold_expr(*condition);
            if keeps_conditional_branches(&condition) {
                return Expr::new(ExprKind::Ternary { condition: Box::new(condition), then_expr, else_expr }, span);
            }
            let then_expr = fold_expr(*then_expr);
            let else_expr = fold_expr(*else_expr);
            try_fold_ternary(&condition, &then_expr, &else_expr).unwrap_or_else(|| {
                ExprKind::Ternary {
                    condition: Box::new(condition),
                    then_expr: Box::new(then_expr),
                    else_expr: Box::new(else_expr),
                }
            })
        }
        ExprKind::ShortTernary { value, default } => {
            let value = fold_expr(*value);
            if keeps_conditional_branches(&value) {
                return Expr::new(ExprKind::ShortTernary { value: Box::new(value), default }, span);
            }
            let default = fold_expr(*default);
            try_fold_short_ternary(&value, &default).unwrap_or_else(|| ExprKind::ShortTernary {
                value: Box::new(value),
                default: Box::new(default),
            })
        }
        ExprKind::Cast { target, expr } => {
            let expr = fold_expr(*expr);
            try_fold_cast(&target, &expr).unwrap_or_else(|| ExprKind::Cast {
                target,
                expr: Box::new(expr),
            })
        }
        ExprKind::Closure {
            params,
            param_attributes,
            variadic,
            variadic_by_ref,
            variadic_type,
            return_type,
            body,
            is_arrow,
            is_static,
            captures,
            capture_refs,
            by_ref_return,
        } => {
            // A closure parameter shadows the unrolled loop variable. Do not substitute the
            // loop literal inside a body where a parameter reuses that name; the body's read
            // must stay the parameter. Captures without a matching parameter keep the
            // substitution, so arrow functions and `use` captures still fold correctly.
            let shadowed = VARIABLE_SUBSTITUTIONS.with(|slot| {
                let slot = slot.borrow();
                params.iter().any(|(name, _, _, _)| {
                    slot.iter().any(|(target, _)| target == name)
                })
            });
            let saved = shadowed.then(|| {
                VARIABLE_SUBSTITUTIONS.with(|slot| std::mem::take(&mut *slot.borrow_mut()))
            });
            let body = super::super::target_guards::fold_callable_body(
                body,
                params.iter().filter(|(_, _, _, by_ref)| *by_ref)
                    .map(|(name, _, _, _)| name.as_str())
                    .chain(capture_refs.iter().map(String::as_str)),
            );
            if let Some(saved) = saved {
                VARIABLE_SUBSTITUTIONS.with(|slot| *slot.borrow_mut() = saved);
            }
            ExprKind::Closure {
                params: fold_params(params),
                param_attributes,
                variadic,
                variadic_by_ref,
                variadic_type,
                return_type,
                body,
                is_arrow,
                is_static,
                captures,
                capture_refs,
                by_ref_return,
            }
        },
        ExprKind::NamedArg { name, value } => ExprKind::NamedArg {
            name,
            value: Box::new(fold_expr(*value)),
        },
        ExprKind::Spread(inner) => ExprKind::Spread(Box::new(fold_expr(*inner))),
        ExprKind::ClosureCall { var, args } => ExprKind::ClosureCall {
            var,
            args: args.into_iter().map(fold_expr).collect(),
        },
        ExprKind::ExprCall { callee, args } => ExprKind::ExprCall {
            callee: Box::new(fold_expr(*callee)),
            args: args.into_iter().map(fold_expr).collect(),
        },
        ExprKind::ConstRef(name) => match (
            name.trim_start_matches('\\'),
            active_fold_target(),
        ) {
            ("PHP_OS", Some(target)) => {
                ExprKind::StringLiteral(target.platform.php_os_name().to_string())
            }
            ("PHP_OS_FAMILY", Some(target)) => {
                ExprKind::StringLiteral(target.platform.php_os_family_name().to_string())
            }
            // The version surface is fixed by the compile profile, so a version guard
            // (`if (\PHP_VERSION_ID < 80200) { require … } else { require … }`) is decided here,
            // before `crate::conditional_classes` counts the class-likes each branch declares.
            // A parameter default keeps the name as written: php -n prints
            // `$a = [1, E_WARNING, PHP_VERSION]` in `ReflectionParameter::__toString()`.
            (
                "PHP_VERSION" | "PHP_VERSION_ID" | "PHP_MAJOR_VERSION" | "PHP_MINOR_VERSION"
                | "PHP_RELEASE_VERSION",
                Some(_),
            ) if !FOLDING_PARAMETER_DEFAULT.with(|flag| flag.get()) => {
                php_version_constant_literal(name.trim_start_matches('\\'))
            }
            _ => ExprKind::ConstRef(name),
        },
        ExprKind::NewObject { class_name, args } => {
            REFLECTION_PROBE.with(|probe| {
                if let Some(target) = probe.borrow().as_ref() {
                    let key = class_name.as_str().trim_start_matches('\\').to_ascii_lowercase();
                    if matches!(key.as_str(), "reflectionfunction" | "reflectionmethod" | "reflectionclass")
                        && args.iter().any(|arg| {
                            matches!(&arg.kind, ExprKind::Variable(name) if name == target)
                        })
                    {
                        REFLECTION_MATCH.with(|flag| flag.set(true));
                    }
                }
            });
            ExprKind::NewObject {
                class_name,
                args: args.into_iter().map(fold_expr).collect(),
            }
        }
        ExprKind::NewGeneric { class_type, args } => ExprKind::NewGeneric {
            class_type,
            args: args.into_iter().map(fold_expr).collect(),
        },
        ExprKind::NewDynamic { name_expr, args } => ExprKind::NewDynamic {
            name_expr: Box::new(fold_expr(*name_expr)),
            args: args.into_iter().map(fold_expr).collect(),
        },
        ExprKind::NewDynamicObject {
            class_name,
            fallback_class,
            required_parent,
            args,
        } => ExprKind::NewDynamicObject {
            class_name: Box::new(fold_expr(*class_name)),
            fallback_class,
            required_parent,
            args: args.into_iter().map(fold_expr).collect(),
        },
        ExprKind::PropertyAccess { object, property } => ExprKind::PropertyAccess {
            object: Box::new(fold_expr(*object)),
            property,
        },
        ExprKind::DynamicPropertyAccess { object, property } => ExprKind::DynamicPropertyAccess {
            object: Box::new(fold_expr(*object)),
            property: Box::new(fold_expr(*property)),
        },
        ExprKind::DynamicStaticPropertyAccess { receiver, property } => {
            ExprKind::DynamicStaticPropertyAccess {
                receiver,
                property: Box::new(fold_expr(*property)),
            }
        }
        ExprKind::NullsafePropertyAccess { object, property } => ExprKind::NullsafePropertyAccess {
            object: Box::new(fold_expr(*object)),
            property,
        },
        ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            ExprKind::NullsafeDynamicPropertyAccess {
                object: Box::new(fold_expr(*object)),
                property: Box::new(fold_expr(*property)),
            }
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            let receiver = match receiver {
                crate::parser::ast::StaticReceiver::Dynamic(class_expr) => {
                    let class_expr = fold_expr(*class_expr);
                    if let ExprKind::StringLiteral(class_name) = &class_expr.kind {
                        let parts = class_name
                            .trim_start_matches('\\')
                            .split('\\')
                            .map(str::to_string)
                            .collect();
                        crate::parser::ast::StaticReceiver::Named(
                            crate::names::Name::from_parts(
                                crate::names::NameKind::FullyQualified,
                                parts,
                            ),
                        )
                    } else {
                        crate::parser::ast::StaticReceiver::Dynamic(Box::new(class_expr))
                    }
                }
                receiver => receiver,
            };
            ExprKind::StaticPropertyAccess { receiver, property }
        }
        ExprKind::MethodCall {
            object,
            method,
            args,
        } => ExprKind::MethodCall {
            object: Box::new(fold_expr(*object)),
            method,
            args: args.into_iter().map(fold_expr).collect(),
        },
        ExprKind::NullsafeMethodCall {
            object,
            method,
            args,
        } => ExprKind::NullsafeMethodCall {
            object: Box::new(fold_expr(*object)),
            method,
            args: args.into_iter().map(fold_expr).collect(),
        },
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => ExprKind::NullsafeDynamicMethodCall {
            object: Box::new(fold_expr(*object)),
            method: Box::new(fold_expr(*method)),
            args: args.into_iter().map(fold_expr).collect(),
        },
        ExprKind::StaticMethodCall {
            receiver,
            method,
            args,
        } => ExprKind::StaticMethodCall {
            receiver,
            method,
            args: args.into_iter().map(fold_expr).collect(),
        },
        ExprKind::FirstClassCallable(target) => {
            ExprKind::FirstClassCallable(fold_callable_target(target))
        }
        ExprKind::This => ExprKind::This,
        ExprKind::PtrCast { target_type, expr } => ExprKind::PtrCast {
            target_type,
            expr: Box::new(fold_expr(*expr)),
        },
        ExprKind::BufferNew { element_type, len } => ExprKind::BufferNew {
            element_type,
            len: Box::new(fold_expr(*len)),
        },
        // Namespace resolution has already fixed a named receiver's spelling. Lexical
        // and late-static class names still depend on their declaration or runtime scope.
        ExprKind::ClassConstant { receiver: crate::parser::ast::StaticReceiver::Named(name) } => {
            ExprKind::StringLiteral(crate::names::class_name_literal(name.as_str()))
        }
        ExprKind::ClassConstant { receiver } => ExprKind::ClassConstant { receiver },
        ExprKind::ObjectClassName { object } => ExprKind::ObjectClassName {
            object: Box::new(fold_expr(*object)),
        },
        ExprKind::ScopedConstantAccess { receiver, name } => {
            ExprKind::ScopedConstantAccess { receiver, name }
        }
        ExprKind::DynamicScopedConstantAccess { receiver, name } => {
            ExprKind::DynamicScopedConstantAccess {
                receiver: Box::new(fold_expr(*receiver)),
                name,
            }
        }
        ExprKind::NewScopedObject { receiver, args } => ExprKind::NewScopedObject {
            receiver,
            args: args.into_iter().map(fold_expr).collect(),
        },
        ExprKind::Yield { key, value } => ExprKind::Yield {
            key: key.map(|k| Box::new(fold_expr(*k))),
            value: value.map(|v| Box::new(fold_expr(*v))),
        },
        ExprKind::YieldFrom(inner) => ExprKind::YieldFrom(Box::new(fold_expr(*inner))),
        ExprKind::MagicConstant(_) => {
            unreachable!("MagicConstant must be lowered before optimizer passes")
        }
    };
    Expr { kind, span }
}

/// Returns the literal a version constant has under the compile profile, the same values
/// `codegen_support::prescan::collect_constants` bakes.
fn php_version_constant_literal(name: &str) -> ExprKind {
    let version = crate::codegen_support::compile_php_version();
    match name {
        "PHP_VERSION" => ExprKind::StringLiteral(version.reported_version_string()),
        "PHP_VERSION_ID" => ExprKind::IntLiteral(i64::from(version.reported_version_id())),
        "PHP_MAJOR_VERSION" => ExprKind::IntLiteral(i64::from(version.major())),
        "PHP_MINOR_VERSION" => ExprKind::IntLiteral(i64::from(version.minor())),
        _ => ExprKind::IntLiteral(i64::from(version.reported_release())),
    }
}

/// Folds the target of an instanceof expression, recursing into the expression form.
fn fold_instanceof_target(target: InstanceOfTarget) -> InstanceOfTarget {
    match target {
        InstanceOfTarget::Name(name) => InstanceOfTarget::Name(name),
        // Folding runs BEFORE instantiation, so the arguments have to survive it untouched.
        InstanceOfTarget::Generic(class_type) => InstanceOfTarget::Generic(class_type),
        InstanceOfTarget::Expr(expr) => InstanceOfTarget::Expr(Box::new(fold_expr(*expr))),
    }
}


/// Resolves the common `ENT_*` flag combinations to their integer mask.
///
/// A constant reference still names its flag before constant folding runs; resolving the
/// supported names here lets the numeric-reference fold reason about quote policies.
fn html_entity_flag_value(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::IntLiteral(flags) => Some(*flags),
        ExprKind::ConstRef(name) => match name.as_str().trim_start_matches('\\') {
            "ENT_QUOTES" => Some(3),
            "ENT_SUBSTITUTE" => Some(8),
            "ENT_HTML401" => Some(0),
            "ENT_NOQUOTES" => Some(0),
            "ENT_COMPAT" => Some(2),
            _ => None,
        },
        ExprKind::BinaryOp {
            left,
            op: BinOp::BitOr,
            right,
        } => Some(html_entity_flag_value(left)? | html_entity_flag_value(right)?),
        _ => None,
    }
}

/// Which numeric quote references `html_entity_decode()` may decode at compile time.
#[derive(Clone, Copy)]
enum HtmlQuotePolicy {
    /// `ENT_QUOTES` (3) or the default combination (11): decode both quotes.
    All,
    /// `ENT_COMPAT` (2): decode double quotes only.
    DoubleOnly,
    /// `ENT_NOQUOTES` (0): decode neither quote.
    None,
}

/// Resolves the quote policy of a literal `html_entity_decode()` call.
///
/// The returned policy only authorizes folding when every numeric reference in the input is
/// allowed by it; a quote reference outside the policy makes the fold return `None` and the
/// checker refuses the unsupported flag value.
fn html_quote_policy(flags: Option<&Expr>) -> Option<HtmlQuotePolicy> {
    let Some(flags) = flags else { return Some(HtmlQuotePolicy::All); };
    match html_entity_flag_value(flags)? {
        3 | 11 => Some(HtmlQuotePolicy::All),
        2 => Some(HtmlQuotePolicy::DoubleOnly),
        0 => Some(HtmlQuotePolicy::None),
        _ => None,
    }
}

/// Decodes a literal `html_entity_decode()` argument that contains only numeric references.
///
/// Returns `None` when any argument is not a literal, the encoding is not UTF-8, the input
/// contains a named entity, or a reference is malformed/out of range: the runtime decoder owns
/// those cases. A quote reference the flags suppress stays verbatim while the remaining
/// references still decode, so a mixed literal keeps PHP's per-reference policy. At least one
/// reference must decode, so ordinary literal strings stay untouched.
fn fold_numeric_html_entities(args: &[Expr]) -> Option<String> {
    let ExprKind::StringLiteral(input) = &args.first()?.kind else {
        return None;
    };
    let quote_policy = html_quote_policy(args.get(1))?;
    if let Some(encoding) = args.get(2) {
        let ExprKind::StringLiteral(encoding) = &encoding.kind else {
            return None;
        };
        if !matches!(encoding.to_ascii_uppercase().as_str(), "UTF-8" | "UTF8") {
            return None;
        }
    }
    let mut output = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    let mut decoded_any = false;
    while let Some((reference_start, character)) = chars.next() {
        if character != '&' {
            output.push(character);
            continue;
        }
        let Some((_, '#')) = chars.peek().copied() else {
            return None;
        };
        chars.next();
        let hex = matches!(chars.peek().map(|(_, c)| *c), Some('x' | 'X'));
        if hex {
            chars.next();
        }
        let mut value: u32 = 0;
        let mut digits = 0usize;
        while let Some((_, digit)) = chars.peek().copied() {
            let digit_value = if hex {
                digit.to_digit(16)
            } else {
                digit.to_digit(10)
            };
            let Some(digit_value) = digit_value else { break };
            value = value.checked_mul(if hex { 16 } else { 10 })?.checked_add(digit_value)?;
            digits += 1;
            chars.next();
        }
        if digits == 0 || !matches!(chars.next(), Some((_, ';'))) {
            return None;
        }
        if value == 0 || value > 0x10FFFF || (0xD800..=0xDFFF).contains(&value) {
            return None;
        }
        let kept_by_quote_policy = match quote_policy {
            HtmlQuotePolicy::All => false,
            HtmlQuotePolicy::DoubleOnly => value == 0x27,
            HtmlQuotePolicy::None => value == 0x27 || value == 0x22,
        };
        if kept_by_quote_policy {
            // A quote policy only suppresses that reference; it does not suppress the other
            // references in the same literal. Keep the disallowed spelling verbatim so the
            // fold can still decode the rest. Declining the whole literal instead left the
            // entire input to the runtime decoder, which does not decode numeric references.
            let reference_end = chars.peek().map_or(input.len(), |(offset, _)| *offset);
            output.push_str(&input[reference_start..reference_end]);
            continue;
        }
        output.push(char::from_u32(value)?);
        decoded_any = true;
    }
    decoded_any.then_some(output)
}

/// Folds the target of a first-class callable, recursing into object expressions.
fn fold_callable_target(target: CallableTarget) -> CallableTarget {
    match target {
        CallableTarget::Function(name) => CallableTarget::Function(namespace_fallbacks::resolve_name(name)),
        CallableTarget::StaticMethod { receiver, method } => {
            CallableTarget::StaticMethod { receiver, method }
        }
        CallableTarget::Method { object, method } => CallableTarget::Method {
            object: Box::new(fold_expr(*object)),
            method,
        },
    }
}

/// Folds a one-argument `intval`/`floatval`/`strval` call over a scalar literal.
///
/// The cast-fold helpers already reproduce PHP's numeric-prefix, overflow and scalar coercion
/// rules, so a literal argument takes exactly the result the runtime cast would produce. A user
/// function shadowing the global name, a namespaced call, or an explicit base argument keeps the
/// call for runtime evaluation.
fn try_fold_scalar_builtin(name: &Name, args: &[Expr]) -> Option<ExprKind> {
    let canonical = crate::names::php_symbol_key(name.as_canonical().trim_start_matches('\\'));
    if active_fold_user_function_exists(&canonical) {
        return None;
    }
    if let Some(folded) = try_fold_explicit_encoding_literal(&canonical, args) {
        return Some(folded);
    }
    // `token_name()` only maps the stable tokenizer constant catalog. A literal identifier or
    // the matching `T_*` constant is therefore a compile-time lookup; punctuation and unknown
    // ids keep PHP's "UNKNOWN". Resolving `ConstRef` here also catches `token_name(T_ECHO)`,
    // whose constant is not lowered to an integer until after the first fold pass.
    if canonical == "token_name" && args.len() == 1 {
        let id = match &args[0].kind {
            ExprKind::IntLiteral(id) => Some(*id),
            ExprKind::ConstRef(name) => {
                token_constant_value(name.as_canonical().trim_start_matches('\\'))
            }
            _ => None,
        };
        if let Some(id) = id {
            let name = token_constant_name(id).unwrap_or("UNKNOWN");
            return Some(ExprKind::StringLiteral(name.to_string()));
        }
    }
    // A callback that always returns the same replacement is equivalent to the string form
    // when the closure has no captures or side effects and the replacement contains no
    // backreference syntax. Reusing `mb_ereg_replace()` also selects its native fast path.
    if canonical == "mb_ereg_replace_callback"
        && matches!(args.len(), 3 | 4)
        && !active_fold_user_function_exists("mb_ereg_replace")
    {
        if let Some(replacement) = constant_callback_replacement(&args[1]) {
            let mut rewritten = vec![
                args[0].clone(),
                Expr::new(ExprKind::StringLiteral(replacement.to_string()), args[1].span),
                args[2].clone(),
            ];
            if let Some(options) = args.get(3) {
                rewritten.push(options.clone());
            }
            return Some(ExprKind::FunctionCall {
                name: crate::names::Name::unqualified("mb_ereg_replace"),
                args: rewritten,
            });
        }
    }
    if args.len() != 1 {
        return None;
    }
    let target = match canonical.as_str() {
        "intval" => CastType::Int,
        "floatval" => CastType::Float,
        "strval" => CastType::String,
        _ => return None,
    };
    super::casts::try_fold_cast(&target, &args[0])
}

/// Returns the constant string returned by a capture-free, side-effect-free callback.
///
/// Backslashes and dollar signs are rejected because `mb_ereg_replace()` interprets them as
/// replacement backreferences, while the callback returns them literally.
fn constant_callback_replacement(callback: &Expr) -> Option<&str> {
    let ExprKind::Closure {
        body,
        captures,
        capture_refs,
        by_ref_return,
        ..
    } = &callback.kind
    else {
        return None;
    };
    if !captures.is_empty() || !capture_refs.is_empty() || *by_ref_return {
        return None;
    }
    let [
        crate::parser::ast::Stmt {
            kind: crate::parser::ast::StmtKind::Return(Some(value)),
            ..
        },
    ] = body.as_slice()
    else {
        return None;
    };
    let ExprKind::StringLiteral(replacement) = &value.kind else {
        return None;
    };
    if replacement.contains('\\') || replacement.contains('$') {
        return None;
    }
    Some(replacement)
}

/// Folds literal iconv positions only when their explicit encoding proves byte equivalence.
///
/// Mbstring regex and MIME calls read request encoding settings. Literal arguments do not
/// make those calls constant, so they must retain their runtime state and validation.
fn try_fold_explicit_encoding_literal(canonical: &str, args: &[Expr]) -> Option<ExprKind> {
    let string = |index: usize| match args.get(index)?.kind {
        ExprKind::StringLiteral(ref value) => Some(value.as_str()),
        _ => None,
    };
    let int = |index: usize| match args.get(index)?.kind {
        ExprKind::IntLiteral(value) => Some(value),
        _ => None,
    };
    match canonical {
        // `iconv_strpos()` counts characters, so only ASCII operands keep the byte index equal
        // to the PHP-visible result. A literal zero offset avoids PHP's negative-offset and
        // out-of-range diagnostics; a miss stays on the runtime path so `false` is exact.
        "iconv_strpos" if args.len() == 4 => {
            let haystack = string(0)?;
            let needle = string(1)?;
            if int(2)? != 0
                || !string(3)?.eq_ignore_ascii_case("UTF-8")
                || !haystack.is_ascii()
                || !needle.is_ascii()
                || needle.is_empty()
            {
                return None;
            }
            haystack
                .find(needle)
                .map(|position| ExprKind::IntLiteral(position as i64))
        }
        // `iconv_strrpos()` has no offset; the same ASCII and encoding restrictions apply.
        "iconv_strrpos" if args.len() == 3 => {
            let haystack = string(0)?;
            let needle = string(1)?;
            if !string(2)?.eq_ignore_ascii_case("UTF-8")
                || !haystack.is_ascii()
                || !needle.is_ascii()
                || needle.is_empty()
            {
                return None;
            }
            haystack
                .rfind(needle)
                .map(|position| ExprKind::IntLiteral(position as i64))
        }
        _ => None,
    }
}

/// Decodes one RFC 2047 UTF-8 base64 encoded word, or returns `None` for any other form.
pub(crate) fn decode_mime_b_word(encoded: &str) -> Option<String> {
    const PREFIX: &str = "=?UTF-8?B?";
    if encoded.len() < PREFIX.len() + 2 { return None; }
    if !encoded.is_char_boundary(PREFIX.len()) || !encoded.is_char_boundary(encoded.len() - 2) {
        return None;
    }
    if !encoded[..PREFIX.len()].eq_ignore_ascii_case(PREFIX) || !encoded[encoded.len() - 2..].eq_ignore_ascii_case("?=") {
        return None;
    }
    let payload = &encoded[PREFIX.len()..encoded.len() - 2];
    let bytes = decode_base64(payload)?;
    String::from_utf8(bytes).ok()
}

/// Decodes canonical base64 without whitespace, rejecting malformed padding.
fn decode_base64(payload: &str) -> Option<Vec<u8>> {
    let bytes = payload.as_bytes();
    if bytes.is_empty() || bytes.len() % 4 != 0 { return None; }
    let mut output = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let mut values = [0u8; 4];
        let mut padding = 0usize;
        for (index, &byte) in chunk.iter().enumerate() {
            values[index] = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => { padding += 1; 0 }
                _ => return None,
            };
            if byte == b'=' && index < 2 { return None; }
        }
        // Interior padding is decoded leniently by iconv; per-quantum decoding is not equivalent.
        if padding > 0 && index + 1 != bytes.len() / 4 { return None; }
        if padding == 2 && (chunk[2] != b'=' || chunk[3] != b'=') { return None; }
        if padding == 1 && chunk[3] != b'=' { return None; }
        output.push((values[0] << 2) | (values[1] >> 4));
        if padding < 2 { output.push((values[1] << 4) | (values[2] >> 2)); }
        if padding < 1 { output.push((values[2] << 6) | values[3]); }
    }
    Some(output)
}

/// Resolves a tokenizer constant name to its integer id in the shared contract catalog.
fn token_constant_value(name: &str) -> Option<i64> {
    use elephc_builtin_contract::{ConstValue, PhpModule};
    elephc_builtin_contract::constants()
        .iter()
        .find_map(|constant| {
            if constant.module != PhpModule::Tokenizer || constant.name != name {
                return None;
            }
            match constant.value {
                ConstValue::Int(value) => Some(value),
                _ => None,
            }
        })
}

/// Returns the canonical tokenizer name for a literal token id, matching the engine's last-wins
/// catalog insertion order and excluding the historical PAAMAYIM alias.
fn token_constant_name(id: i64) -> Option<&'static str> {
    use elephc_builtin_contract::{ConstValue, PhpModule};
    elephc_builtin_contract::constants()
        .iter()
        .rev()
        .find_map(|constant| {
            if constant.module != PhpModule::Tokenizer
                || !constant.name.starts_with("T_")
                || constant.name == "T_PAAMAYIM_NEKUDOTAYIM"
            {
                return None;
            }
            match constant.value {
                ConstValue::Int(value) if value == id => Some(constant.name),
                _ => None,
            }
        })
}

/// Folds `range()` over two integer or two single-byte string literals.
///
/// Only the two-argument form with the implicit step is handled: its values are exactly the
/// inclusive ascending or descending sequence, so the folded literal array is PHP-equivalent.
fn fold_literal_range(start: &Expr, end: &Expr) -> Option<Vec<Expr>> {
    match (&start.kind, &end.kind) {
        (ExprKind::IntLiteral(first), ExprKind::IntLiteral(last)) => {
            let step = if first <= last { 1 } else { -1 };
            let mut values = Vec::new();
            let mut current = *first;
            loop {
                values.push(Expr::new(ExprKind::IntLiteral(current), start.span));
                if current == *last {
                    break;
                }
                // Only the tiny literal ranges used by enum-style loops are worth folding;
                // a large range must stay a runtime allocation instead of inflating the AST.
                if values.len() > 256 {
                    return None;
                }
                current = current.checked_add(step)?;
            }
            Some(values)
        }
        (ExprKind::StringLiteral(first), ExprKind::StringLiteral(last))
            if first.len() == 1 && last.len() == 1 =>
        {
            let first = first.as_bytes()[0];
            let last = last.as_bytes()[0];
            let step: i16 = if first <= last { 1 } else { -1 };
            let mut values = Vec::new();
            let mut current = i16::from(first);
            loop {
                values.push(Expr::new(
                    ExprKind::StringLiteral(char::from(current as u8).to_string()),
                    start.span,
                ));
                if current == i16::from(last) {
                    break;
                }
                if values.len() > 256 {
                    return None;
                }
                current += step;
            }
            Some(values)
        }
        _ => None,
    }
}

/// Folds `array_intersect($first, $second)` when both arrays and all compared values are
/// literal scalars, preserving the first array's keys.
///
/// PHP compares `array_intersect` values by their string rendering. A float, nested array,
/// object, or any non-literal value keeps the runtime path because its rendering is either
/// precision-sensitive or has observable side effects.
fn fold_literal_array_intersect(
    first: &Expr,
    second: &Expr,
    span: crate::span::Span,
) -> Option<Expr> {
    let first_entries = literal_array_entries(first)?;
    let second_entries = literal_array_entries(second)?;
    let mut wanted: Vec<String> = Vec::new();
    for (_, value) in &second_entries {
        let text = literal_array_value_string(value)?;
        if !wanted.contains(&text) {
            wanted.push(text);
        }
    }
    let mut result = Vec::new();
    for (key, value) in first_entries {
        let text = literal_array_value_string(&value)?;
        if wanted.contains(&text) {
            result.push((key, value));
        }
    }
    Some(Expr::new(ExprKind::ArrayLiteralAssoc(result), span))
}

/// Returns the explicit `(key, value)` pairs of a literal array, or `None` for a shape the
/// fold cannot enumerate (a spread, a reference element, or a non-literal array).
fn literal_array_entries(expr: &Expr) -> Option<Vec<(Expr, Expr)>> {
    match &expr.kind {
        ExprKind::ArrayLiteral(items) => Some(
            items
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    (
                        Expr::new(ExprKind::IntLiteral(index as i64), value.span),
                        value.clone(),
                    )
                })
                .collect(),
        ),
        ExprKind::ArrayLiteralAssoc(pairs) => Some(pairs.clone()),
        ExprKind::ArrayLiteralMixed(entries) => {
            // PHP's next auto-index is one past the largest integer key seen so far, not a
            // simple counter: `[5 => 'a', 'b']` stores the second value at key 6.
            let mut next_key: Option<i64> = None;
            let mut pairs = Vec::with_capacity(entries.len());
            for entry in entries {
                match entry {
                    crate::parser::ast::ArrayEntry::Keyed(key, value) => {
                        if let Some((normalized, true)) = normalized_literal_array_key(key) {
                            if let ExprKind::IntLiteral(index) = normalized.kind {
                                if index == i64::MAX {
                                    return None;
                                }
                                let candidate = index + 1;
                                next_key = Some(next_key.map_or(candidate, |current| current.max(candidate)));
                            }
                        }
                        pairs.push((key.clone(), value.clone()));
                    }
                    crate::parser::ast::ArrayEntry::Value(value) => {
                        let index = next_key.unwrap_or(0);
                        if index == i64::MAX {
                            return None;
                        }
                        pairs.push((
                            Expr::new(ExprKind::IntLiteral(index), value.span),
                            value.clone(),
                        ));
                        next_key = Some(index + 1);
                    }
                    crate::parser::ast::ArrayEntry::Spread(_)
                    | crate::parser::ast::ArrayEntry::Reference(_)
                    | crate::parser::ast::ArrayEntry::KeyReference(_, _) => return None,
                }
            }
            Some(pairs)
        }
        _ => None,
    }
}

/// Returns the PHP string rendering of one literal scalar, or `None` for a value whose
/// rendering the fold cannot reproduce exactly.
fn literal_array_value_string(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::StringLiteral(value) => Some(value.clone()),
        ExprKind::IntLiteral(value) => Some(value.to_string()),
        ExprKind::BoolLiteral(value) => Some(if *value { "1" } else { "" }.to_string()),
        ExprKind::Null => Some(String::new()),
        ExprKind::Negate(inner) => match &inner.kind {
            ExprKind::IntLiteral(value) => Some(value.checked_neg()?.to_string()),
            _ => None,
        },
        _ => None,
    }
}

/// Folds `range()` over two single-byte string endpoints.
///
/// Only the single-byte ASCII form php-src treats as a character range is folded; multi-byte
/// endpoints keep the runtime call so their coercion and increment rules stay in one place.
/// A step larger than the spanned distance is also left to runtime, because PHP raises a
/// `ValueError` there instead of returning the start element.
fn fold_string_range(args: &[Expr], span: Span) -> Option<Vec<Expr>> {
    if !(2..=3).contains(&args.len()) {
        return None;
    }
    let start = match &args[0].kind {
        ExprKind::StringLiteral(text) if text.chars().count() == 1 => text.chars().next()? as i64,
        _ => return None,
    };
    let end = match &args[1].kind {
        ExprKind::StringLiteral(text) if text.chars().count() == 1 => text.chars().next()? as i64,
        _ => return None,
    };
    let step = match args.get(2) {
        None => 1,
        Some(Expr {
            kind: ExprKind::IntLiteral(value),
            ..
        }) if *value > 0 => *value,
        _ => return None,
    };
    if !(0x20..=0x7e).contains(&start) || !(0x20..=0x7e).contains(&end) {
        return None;
    }
    // PHP rejects a step larger than the spanned distance; folding it would return the start
    // element and swallow the ValueError.
    if step > (end - start).abs() {
        return None;
    }
    let step = step as usize;
    let values: Vec<i64> = if start <= end {
        (start..=end).step_by(step).collect()
    } else {
        (end..=start).rev().step_by(step).collect()
    };
    values
        .into_iter()
        .map(|value| {
            let text = char::from_u32(value as u32)?.to_string();
            Some(Expr::new(ExprKind::StringLiteral(text), span))
        })
        .collect()
}
