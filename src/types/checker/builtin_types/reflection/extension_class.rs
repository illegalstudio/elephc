//! Purpose:
//! Builds the synthetic ReflectionExtension checker surface.
//!
//! Called from:
//! - The Reflection checker metadata facade and injection table.
//!
//! Key details:
//! - Codegen fills the private metadata slots; the public methods only read them.

use super::*;

/// Builds the `ReflectionExtension` shell with its metadata-backed accessors.
pub(super) fn builtin_reflection_extension() -> FlattenedClass {
    let dummy_span = crate::span::Span::dummy();
    let mut methods = vec![
        builtin_reflection_owner_constructor_method(vec![(
            "name",
            Some(TypeExpr::Str),
            None,
            false,
        )]),
        builtin_reflection_class_string_method("getName", "__name"),
        builtin_reflection_class_string_method("getVersion", "__version"),
        builtin_reflection_class_array_method(
            "getClassNames",
            "__class_names",
            string_array_type(),
        ),
        builtin_reflection_class_array_method("getClasses", "__classes", array_type()),
        builtin_reflection_class_array_method("getFunctions", "__functions", array_type()),
        builtin_reflection_extension_dependencies_method(),
        builtin_reflection_class_bool_method("isPersistent", "__is_persistent"),
        builtin_reflection_class_bool_method("isTemporary", "__is_temporary"),
        builtin_reflection_class_string_method("__toString", "__string"),
    ];
    methods.push(ClassMethod {
        type_params: Vec::new(),
        name: "info".to_string(),
        visibility: Visibility::Public,
        is_static: false,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: Vec::new(),
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(TypeExpr::Void),
        by_ref_return: false,
        body: vec![Stmt::new(
            StmtKind::Echo(Expr::new(
                ExprKind::StringLiteral(
                    "Reflection\n\nReflection support => enabled\n".to_string(),
                ),
                dummy_span,
            )),
            dummy_span,
        )],
        span: dummy_span,
        attributes: Vec::new(),
    });
    FlattenedClass {
        name: "ReflectionExtension".to_string(),
        span: dummy_span,
        extends: None,
        implements: vec!["Stringable".to_string(), "Reflector".to_string()],
        is_abstract: false,
        is_final: false,
        is_readonly_class: false,
        properties: vec![
            builtin_property("name", Visibility::Public, Some(TypeExpr::Str), empty_string()),
            builtin_property("__name", Visibility::Private, Some(TypeExpr::Str), empty_string()),
            builtin_property(
                "__class_names",
                Visibility::Private,
                Some(string_array_type()),
                empty_array(),
            ),
            builtin_property(
                "__classes",
                Visibility::Private,
                Some(array_type()),
                empty_array(),
            ),
            builtin_property(
                "__functions",
                Visibility::Private,
                Some(array_type()),
                empty_array(),
            ),

            builtin_property("__version", Visibility::Private, Some(TypeExpr::Str), empty_string()),
            builtin_property(
                "__is_persistent",
                Visibility::Private,
                Some(TypeExpr::Bool),
                true_bool(),
            ),
            builtin_property(
                "__is_temporary",
                Visibility::Private,
                Some(TypeExpr::Bool),
                false_bool(),
            ),
            builtin_property("__string", Visibility::Private, Some(TypeExpr::Str), empty_string()),
            builtin_property("__attrs", Visibility::Private, Some(array_type()), empty_array()),
        ],
        methods,
        attributes: Vec::new(),
        constants: Vec::new(),
        used_traits: Vec::new(),
        trait_aliases: Vec::new(),
    }
}


/// Builds `ReflectionExtension::getDependencies()` with php-src's standard dependencies.
fn builtin_reflection_extension_dependencies_method() -> ClassMethod {
    let span = crate::span::Span::dummy();
    let this = || Expr::new(ExprKind::This, span);
    let name = Expr::new(
        ExprKind::PropertyAccess {
            object: Box::new(this()),
            property: "name".to_string(),
        },
        span,
    );
    let standard = Expr::new(
        ExprKind::StringLiteral("standard".to_string()),
        span,
    );
    let dependencies = Expr::new(
        ExprKind::ArrayLiteralAssoc(vec![
            (
                Expr::new(ExprKind::StringLiteral("uri".to_string()), span),
                Expr::new(ExprKind::StringLiteral("Required".to_string()), span),
            ),
            (
                Expr::new(ExprKind::StringLiteral("session".to_string()), span),
                Expr::new(ExprKind::StringLiteral("Optional".to_string()), span),
            ),
        ]),
        span,
    );
    ClassMethod {
        type_params: Vec::new(),
        name: "getDependencies".to_string(),
        visibility: Visibility::Public,
        is_static: false,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: Vec::new(),
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(array_type()),
        by_ref_return: false,
        body: vec![
            Stmt::new(
                StmtKind::If {
                    condition: Expr::new(
                        ExprKind::BinaryOp {
                            left: Box::new(name),
                            op: BinOp::StrictEq,
                            right: Box::new(standard),
                        },
                        span,
                    ),
                    then_body: vec![Stmt::new(StmtKind::Return(Some(dependencies)), span)],
                    elseif_clauses: Vec::new(),
                    else_body: None,
                },
                span,
            ),
            Stmt::new(StmtKind::Return(Some(empty_array().expect("empty array"))), span),
        ],
        span,
        attributes: Vec::new(),
    }
}
