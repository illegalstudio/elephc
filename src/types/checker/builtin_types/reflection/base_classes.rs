//! Purpose:
//! Builds the abstract Reflection base classes and the static `Reflection` utility class.
//!
//! Called from:
//! - `inject_builtin_reflection`, alongside the concrete reflection owner builders.
//!
//! Key details:
//! - Subclasses redeclare most members; these declarations exist so type hints, `instanceof`,
//!   inheritance and the fixed modifier-name table behave like php-src.

use super::*;

/// Builds the `Reflection` utility class holding `getModifierNames()`.
pub(super) fn builtin_reflection_utility_class() -> FlattenedClass {
    FlattenedClass {
        name: "Reflection".to_string(),
        span: dummy(),
        extends: None,
        implements: Vec::new(),
        is_abstract: false,
        is_final: false,
        is_readonly_class: false,
        properties: Vec::new(),
        methods: vec![builtin_reflection_get_modifier_names_method()],
        attributes: Vec::new(),
        constants: Vec::new(),
        used_traits: Vec::new(),
        trait_aliases: Vec::new(),
    }
}

/// Builds `Reflection::getModifierNames(int $modifiers): array` from php-src's flag table.
pub(super) fn builtin_reflection_get_modifier_names_method() -> ClassMethod {
    let span = crate::span::Span::dummy();
    let modifiers = variable_expr("modifiers", span);
    let masked = |mask: i64| {
        binary_expr(
            modifiers.clone(),
            BinOp::BitAnd,
            int_lit(mask).expect("int literal"),
            span,
        )
    };
    let append = |name: &str| {
        Stmt::new(
            StmtKind::ArrayPush {
                array: "names".to_string(),
                value: string_lit(name, span),
            },
            span,
        )
    };
    let when_bit = |mask: i64, name: &str| {
        Stmt::new(
            StmtKind::If {
                condition: binary_expr(masked(mask), BinOp::StrictNotEq, int_lit(0).expect("int literal"), span),
                then_body: vec![append(name)],
                elseif_clauses: Vec::new(),
                else_body: None,
            },
            span,
        )
    };
    let when_mask = |mask: i64, equals: i64, name: &str| {
        Stmt::new(
            StmtKind::If {
                condition: binary_expr(masked(mask), BinOp::StrictEq, int_lit(equals).expect("int literal"), span),
                then_body: vec![append(name)],
                elseif_clauses: Vec::new(),
                else_body: None,
            },
            span,
        )
    };
    ClassMethod {
        type_params: Vec::new(),
        name: "getModifierNames".to_string(),
        visibility: Visibility::Public,
        is_static: true,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: vec![("modifiers".to_string(), Some(TypeExpr::Int), None, false)],
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(array_type()),
        by_ref_return: false,
        body: vec![
            Stmt::new(
                StmtKind::TypedAssign {
                    type_expr: array_type(),
                    name: "names".to_string(),
                    value: Expr::new(ExprKind::ArrayLiteral(Vec::new()), span),
                },
                span,
            ),
            when_bit(64, "abstract"),
            when_bit(32, "final"),
            when_bit(512, "virtual"),
            when_mask(1 | 2 | 4, 1, "public"),
            when_mask(1 | 2 | 4, 2, "protected"),
            when_mask(1 | 2 | 4, 4, "private"),
            when_mask(2048 | 4096, 2048, "protected(set)"),
            when_mask(2048 | 4096, 4096, "private(set)"),
            when_bit(16, "static"),
            when_bit(128, "readonly"),
            when_bit(65536, "readonly"),
            Stmt::new(
                StmtKind::Return(Some(variable_expr("names", span))),
                span,
            ),
        ],
        span,
        attributes: Vec::new(),
    }
}

/// Builds the abstract `ReflectionFunctionAbstract` base shared by functions and methods.
///
/// Concrete classes redeclare these methods with their own slot-backed bodies; the base
/// declarations make `ReflectionFunctionAbstract` usable as a PHP type and keep `instanceof`
/// and inherited-method metadata aligned with php-src.
pub(super) fn builtin_reflection_function_abstract() -> FlattenedClass {
    let span = crate::span::Span::dummy();
    let mut properties = vec![
        builtin_property("name", Visibility::Public, Some(TypeExpr::Str), empty_string()),
        builtin_property("__name", Visibility::Private, Some(TypeExpr::Str), empty_string()),
        builtin_property("__short_name", Visibility::Private, Some(TypeExpr::Str), empty_string()),
        builtin_property("__namespace_name", Visibility::Private, Some(TypeExpr::Str), empty_string()),
        builtin_property("__in_namespace", Visibility::Private, Some(TypeExpr::Bool), false_bool()),
        builtin_property("__is_internal", Visibility::Private, Some(TypeExpr::Bool), false_bool()),
        builtin_property("__is_user_defined", Visibility::Private, Some(TypeExpr::Bool), false_bool()),
        builtin_property("__is_deprecated", Visibility::Private, Some(TypeExpr::Bool), false_bool()),
        builtin_property("__is_closure", Visibility::Private, Some(TypeExpr::Bool), false_bool()),
        builtin_property("__is_generator", Visibility::Private, Some(TypeExpr::Bool), false_bool()),
        builtin_property("__is_static", Visibility::Private, Some(TypeExpr::Bool), false_bool()),
        builtin_property("__returns_reference", Visibility::Private, Some(TypeExpr::Bool), false_bool()),
        builtin_property("__string", Visibility::Private, Some(TypeExpr::Str), empty_string()),
        builtin_property("__attrs", Visibility::Private, Some(array_type()), empty_array()),
        builtin_property("__parameters", Visibility::Private, Some(object_array_type("ReflectionParameter")), empty_array()),
        builtin_property("__required_parameter_count", Visibility::Private, Some(TypeExpr::Int), int_lit(0)),
        builtin_property("__has_return_type", Visibility::Private, Some(TypeExpr::Bool), false_bool()),
        builtin_property("__type", Visibility::Private, Some(mixed_type()), null_expr()),
        builtin_property("__file", Visibility::Private, Some(TypeExpr::Str), empty_string()),
        builtin_property("__start_line", Visibility::Private, Some(TypeExpr::Int), int_lit(0)),
        builtin_property("__end_line", Visibility::Private, Some(TypeExpr::Int), int_lit(0)),
        builtin_property("__doc_comment", Visibility::Private, Some(TypeExpr::Str), empty_string()),
    ];
    properties.push(builtin_property(
        "__extension_name",
        Visibility::Private,
        Some(TypeExpr::Str),
        empty_string(),
    ));
    let mut methods = vec![
        builtin_reflection_private_constructor_method(),
        builtin_reflection_slot_getter("getName", "__name", TypeExpr::Str),
        builtin_reflection_slot_getter("getShortName", "__short_name", TypeExpr::Str),
        builtin_reflection_slot_getter("getNamespaceName", "__namespace_name", TypeExpr::Str),
        builtin_reflection_class_bool_method("inNamespace", "__in_namespace"),
        builtin_reflection_class_bool_method("isInternal", "__is_internal"),
        builtin_reflection_class_bool_method("isUserDefined", "__is_user_defined"),
        builtin_reflection_class_bool_method("isDeprecated", "__is_deprecated"),
        builtin_reflection_class_bool_method("isClosure", "__is_closure"),
        builtin_reflection_class_bool_method("isGenerator", "__is_generator"),
        builtin_reflection_class_bool_method("isStatic", "__is_static"),
        builtin_reflection_class_bool_method("returnsReference", "__returns_reference"),
        builtin_reflection_class_array_method("getParameters", "__parameters", object_array_type("ReflectionParameter")),
        builtin_reflection_parameter_count_method(),
        builtin_reflection_class_int_method(
            "getNumberOfRequiredParameters",
            "__required_parameter_count",
        ),
        builtin_reflection_class_bool_method("hasReturnType", "__has_return_type"),
        builtin_reflection_class_mixed_method("getReturnType", "__type"),
        builtin_reflection_class_string_method("__toString", "__string"),
        builtin_reflection_string_or_false_getter("getFileName", "__file"),
        builtin_reflection_int_or_false_getter("getStartLine", "__start_line"),
        builtin_reflection_int_or_false_getter("getEndLine", "__end_line"),
        builtin_reflection_string_or_false_getter("getDocComment", "__doc_comment"),
        builtin_reflection_string_or_false_getter("getExtensionName", "__extension_name"),
        builtin_reflection_constant_false_bool_method("isVariadic"),
        builtin_reflection_constant_false_bool_method("hasTentativeReturnType"),
        builtin_reflection_constant_null_mixed_method("getTentativeReturnType"),
        builtin_reflection_class_array_method(
            "getStaticVariables",
            "__static_variables",
            array_type(),
        ),
        builtin_reflection_constant_null_mixed_method("getClosureThis"),
        builtin_reflection_constant_null_mixed_method("getClosureScopeClass"),
        builtin_reflection_constant_null_mixed_method("getClosureCalledClass"),
        builtin_reflection_constant_empty_array_method("getClosureUsedVariables"),
    ];
    properties.push(builtin_property(
        "__static_variables",
        Visibility::Private,
        Some(array_type()),
        empty_array(),
    ));
    methods.push(builtin_reflection_owner_get_attributes_method(
        "ReflectionFunctionAbstract",
    ));
    let _ = span;
    FlattenedClass {
        name: "ReflectionFunctionAbstract".to_string(),
        span: dummy(),
        extends: None,
        implements: vec!["Stringable".to_string(), "Reflector".to_string()],
        is_abstract: true,
        is_final: false,
        is_readonly_class: false,
        properties,
        methods,
        attributes: Vec::new(),
        constants: Vec::new(),
        used_traits: Vec::new(),
        trait_aliases: Vec::new(),
    }
}

/// Builds the abstract `ReflectionType` base shared by named, union and intersection types.
pub(super) fn builtin_reflection_type_base() -> FlattenedClass {
    FlattenedClass {
        name: "ReflectionType".to_string(),
        span: dummy(),
        extends: None,
        implements: vec!["Stringable".to_string()],
        is_abstract: true,
        is_final: false,
        is_readonly_class: false,
        properties: vec![
            builtin_property("__allows_null", Visibility::Private, Some(TypeExpr::Bool), false_bool()),
            builtin_property("__string", Visibility::Private, Some(TypeExpr::Str), empty_string()),
        ],
        methods: vec![
            builtin_reflection_private_constructor_method(),
            builtin_reflection_class_bool_method("allowsNull", "__allows_null"),
            builtin_reflection_class_string_method("__toString", "__string"),
        ],
        attributes: Vec::new(),
        constants: Vec::new(),
        used_traits: Vec::new(),
        trait_aliases: Vec::new(),
    }
}
