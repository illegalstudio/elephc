//! Purpose:
//! Builds `ReflectionEnum` case-lookup methods.
//!
//! Called from:
//! - `builtin_reflection_enum_class()` alongside the inherited ReflectionClass surface.
//!
//! Key details:
//! - `__case_names` and `__cases` are populated in declaration order in codegen, so the
//!   names array is the index of the matching case object.

use super::*;

/// Builds `ReflectionEnum::getCases(): array` from the retained case objects.
pub(super) fn builtin_reflection_enum_get_cases_method() -> ClassMethod {
    builtin_reflection_class_array_method("getCases", "__cases", array_type())
}

/// Builds `ReflectionEnum::hasCase(string $name): bool`.
pub(super) fn builtin_reflection_enum_has_case_method() -> ClassMethod {
    let span = crate::span::Span::dummy();
    ClassMethod {
        type_params: Vec::new(),
        name: "hasCase".to_string(),
        visibility: Visibility::Public,
        is_static: false,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: vec![("name".to_string(), Some(TypeExpr::Str), None, false)],
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(bool_type()),
        by_ref_return: false,
        body: vec![Stmt::new(
            StmtKind::Return(Some(function_call(
                "in_array",
                vec![
                    variable_expr("name", span),
                    reflection_this_property("__case_names", span),
                    Expr::new(ExprKind::BoolLiteral(true), span),
                ],
                span,
            ))),
            span,
        )],
        span,
        attributes: Vec::new(),
    }
}

/// Builds `ReflectionEnum::getCase(string $name): ReflectionEnumUnitCase`.
///
/// php-src throws `ReflectionException: Case Enum::Name does not exist` for an unknown case.
pub(super) fn builtin_reflection_enum_get_case_method() -> ClassMethod {
    let span = crate::span::Span::dummy();
    let index = variable_expr("index", span);
    let missing = binary_expr(
        index.clone(),
        BinOp::StrictEq,
        Expr::new(ExprKind::BoolLiteral(false), span),
        span,
    );
    let prefix = concat_expr(
        string_lit("Case ", span),
        method_call_expr(Expr::new(ExprKind::This, span), "getName", Vec::new(), span),
        span,
    );
    let message = concat_expr(
        concat_expr(prefix, string_lit("::", span), span),
        concat_expr(
            variable_expr("name", span),
            string_lit(" does not exist", span),
            span,
        ),
        span,
    );
    ClassMethod {
        type_params: Vec::new(),
        name: "getCase".to_string(),
        visibility: Visibility::Public,
        is_static: false,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: vec![("name".to_string(), Some(TypeExpr::Str), None, false)],
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(mixed_type()),
        by_ref_return: false,
        body: vec![
            Stmt::new(
                StmtKind::Assign {
                    name: "index".to_string(),
                    value: function_call(
                        "array_search",
                        vec![
                            variable_expr("name", span),
                            reflection_this_property("__case_names", span),
                            Expr::new(ExprKind::BoolLiteral(true), span),
                        ],
                        span,
                    ),
                },
                span,
            ),
            Stmt::new(
                StmtKind::If {
                    condition: missing,
                    then_body: vec![throw_new_reflection_exception(message, span)],
                    elseif_clauses: Vec::new(),
                    else_body: None,
                },
                span,
            ),
            Stmt::new(
                StmtKind::Return(Some(Expr::new(
                    ExprKind::ArrayAccess {
                        array: Box::new(reflection_this_property("__cases", span)),
                        index: Box::new(index),
                    },
                    span,
                ))),
                span,
            ),
        ],
        span,
        attributes: Vec::new(),
    }
}
