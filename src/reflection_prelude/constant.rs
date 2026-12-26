//! Purpose:
//! Builds `ReflectionConstant` and the lookup functions derived from the program's constants.
//!
//! Called from:
//! - `crate::reflection_prelude::inject_if_used()`.
//!
//! Key details:
//! - `name` keeps the spelling given to the constructor; `getName()` answers the registered
//!   name, as php-src does for a leading separator or a differently cased namespace.
//! - A constant the program does not declare is internal, hence `persistent` in the dump.

use super::*;
use crate::parser::ast::{BinOp, Expr};

const FILE_OF: &str = "__elephc_refl_constant_file";
const ATTRIBUTES_OF: &str = "__elephc_refl_constant_attributes";
const DEPRECATED: &str = "__elephc_refl_constant_deprecated";
const EXTENSION_OF: &str = "__elephc_refl_constant_extension";

/// Builds the class followed by its lookup functions.
///
/// `extensions` adds the constant-to-module table, which only the extension getters read.
pub(super) fn declarations(constants: &[UserConstant], extensions: bool) -> Program {
    let mut attributed: Vec<(String, Vec<AttributeGroup>)> = constants
        .iter()
        .filter(|constant| !constant.attributes.is_empty())
        .map(|constant| (constant.name.clone(), constant.attributes.clone()))
        .collect();
    attributed.extend(internal_deprecations());
    let deprecated = attributed
        .iter()
        .filter(|(_, groups)| groups.iter().any(|group| group.attributes.iter().any(is_deprecated)))
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();

    let mut out = vec![class_declaration()];
    out.push(file_function(constants));
    out.push(
        function(DEPRECATED)
            .param("name", TypeExpr::Str)
            .returns(TypeExpr::Bool)
            .returning(one_of("name", &deprecated))
            .build(),
    );
    let mut arms = Vec::new();
    for (index, (name, groups)) in attributed.iter().enumerate() {
        let holder = format!("{CONSTANT_ATTRIBUTE_PREFIX}{index}");
        arms.push(s_if(
            same(e_var("name"), e_str(name)),
            vec![s_return(e_method_call(
                e_new_fq("ReflectionFunction", vec![e_str(&holder)]),
                "getAttributes",
                vec![],
            ))],
            vec![],
            None,
        ));
        let mut declaration = function(&holder).returns(TypeExpr::Void).body(vec![]).build();
        declaration.attributes = groups.clone();
        out.push(declaration);
    }
    arms.push(s_return(e_array(vec![])));
    out.push(function(ATTRIBUTES_OF).param("name", TypeExpr::Str).returns(t_array()).body(arms).build());
    out.push(extension_function(extensions));
    out
}

/// Returns whether an attribute is PHP's own `#[Deprecated]`.
fn is_deprecated(attribute: &crate::parser::ast::Attribute) -> bool {
    attribute.name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("Deprecated")
}

/// Rebuilds the `#[Deprecated]` arguments of the constants php-src deprecates.
fn internal_deprecations() -> Vec<(String, Vec<AttributeGroup>)> {
    elephc_builtin_contract::constants()
        .iter()
        .filter_map(|constant| {
            let row = elephc_builtin_contract::global_constant_deprecation(constant.name)?;
            if !row.applies_to(crate::codegen_support::compile_php_version()) {
                return None;
            }
            let (_, detail) = row.message.split_once(" is deprecated since ")?;
            let (since, message) = detail.split_once(", ").unwrap_or((detail, ""));
            let named = |name: &str, value: &str| {
                Expr::new(
                    ExprKind::NamedArg { name: name.to_string(), value: Box::new(e_str(value)) },
                    crate::span::Span::dummy(),
                )
            };
            let mut args = vec![named("since", since)];
            if !message.is_empty() {
                args.push(named("message", message));
            }
            Some((constant.name.to_string(), vec![attr("Deprecated", args)]))
        })
        .collect()
}

/// Builds `$left === $right`.
fn same(left: Expr, right: Expr) -> Expr {
    e_binop(left, BinOp::StrictEq, right)
}

/// Builds a strict membership test of `$var` in `names`.
fn one_of(var: &str, names: &[&str]) -> Expr {
    if names.is_empty() {
        return e_bool(false);
    }
    e_call("in_array", vec![e_var(var), e_array(names.iter().map(|name| e_str(name)).collect()), e_bool(true)])
}

/// Maps a user constant to its declaring file, and every other name to `false`.
fn file_function(constants: &[UserConstant]) -> Stmt {
    let mut body = Vec::new();
    let mut files: Vec<(&Option<String>, Vec<&str>)> = Vec::new();
    for constant in constants {
        match files.iter_mut().find(|(file, _)| *file == &constant.file) {
            Some((_, names)) => names.push(&constant.name),
            None => files.push((&constant.file, vec![&constant.name])),
        }
    }
    for (file, names) in files {
        let path = match file {
            Some(file) => e_str(file),
            None => e_cast(
                crate::parser::ast::CastType::String,
                e_index(e_call("get_included_files", vec![]), e_int(0)),
            ),
        };
        body.push(s_if(one_of("name", &names), vec![s_return(path)], vec![], None));
    }
    body.push(s_return(e_bool(false)));
    function(FILE_OF)
        .param("name", TypeExpr::Str)
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::Bool]))
        .body(body)
        .build()
}

/// Maps an internal constant to the registered name of its module, `''` when unknown.
///
/// Names are packed into one string per module so the table stays a handful of literals.
fn extension_function(emit: bool) -> Stmt {
    let mut modules: std::collections::BTreeMap<&str, String> = std::collections::BTreeMap::new();
    if emit {
        for constant in elephc_builtin_contract::constants() {
            if constant.module.is_php() {
                modules.entry(constant.module.registered_name()).or_insert_with(|| ",".to_string())
                    .push_str(&format!("{},", constant.name));
            }
        }
    }
    let mut body = vec![s_assign("name", e_concat_all(vec![e_str(","), e_var("name"), e_str(",")]))];
    for (module, names) in modules {
        body.push(s_if(
            e_binop(
                e_call("strpos", vec![e_str(&names), e_var("name")]),
                BinOp::StrictNotEq,
                e_bool(false),
            ),
            vec![s_return(e_str(module))],
            vec![],
            None,
        ));
    }
    body.push(s_return(e_str("")));
    function(EXTENSION_OF).param("name", TypeExpr::Str).returns(TypeExpr::Str).body(body).build()
}

/// Builds the constructor: normalize the name, find the constant, keep its value.
fn constructor() -> MethodBuilder {
    method("__construct").param("name", TypeExpr::Str).body(vec![
        s_assign(
            "key",
            e_ternary(
                same(e_call("substr", vec![e_var("name"), e_int(0), e_int(1)]), e_str("\\")),
                e_call("substr", vec![e_var("name"), e_int(1)]),
                e_var("name"),
            ),
        ),
        s_assign("all", e_call("get_defined_constants", vec![])),
        s_assign("split", e_call("strrpos", vec![e_var("key"), e_str("\\")])),
        // Only the namespace part of a constant name ignores case.
        s_if(
            e_binop(e_var("split"), BinOp::StrictNotEq, e_bool(false)),
            vec![
                s_assign("space", e_call("substr", vec![e_var("key"), e_int(0), e_var("split")])),
                s_assign("short", e_call("substr", vec![e_var("key"), e_var("split")])),
                s_foreach(
                    e_call("array_keys", vec![e_var("all")]),
                    None,
                    "candidate",
                    vec![
                        s_assign("at", e_call("strrpos", vec![e_var("candidate"), e_str("\\")])),
                        s_if(
                            e_binop(
                                e_binop(e_var("at"), BinOp::StrictEq, e_var("split")),
                                BinOp::And,
                                e_binop(
                                    same(e_call("substr", vec![e_var("candidate"), e_var("at")]), e_var("short")),
                                    BinOp::And,
                                    same(
                                        e_call("strcasecmp", vec![
                                            e_call("substr", vec![e_var("candidate"), e_int(0), e_var("at")]),
                                            e_var("space"),
                                        ]),
                                        e_int(0),
                                    ),
                                ),
                            ),
                            vec![s_assign("key", e_var("candidate")), s_break(1)],
                            vec![],
                            None,
                        ),
                    ],
                ),
            ],
            vec![],
            None,
        ),
        s_if(
            e_not(e_call("array_key_exists", vec![e_var("key"), e_var("all")])),
            vec![s_throw(e_new_fq(
                "ReflectionException",
                vec![e_concat_all(vec![e_str("Constant \""), e_var("name"), e_str("\" does not exist")])],
            ))],
            vec![],
            None,
        ),
        s_prop_assign(e_this(), "name", e_var("name")),
        s_prop_assign(e_this(), "__key", e_var("key")),
        s_prop_assign(e_this(), "__value", e_index(e_var("all"), e_var("key"))),
    ])
}

/// Builds `getNamespaceName()` (`before`) or `getShortName()` over the registered name.
fn name_part(method_name: &str, before: bool) -> MethodBuilder {
    let found = if before {
        e_call("substr", vec![e_this_prop("__key"), e_int(0), e_var("at")])
    } else {
        e_call("substr", vec![e_this_prop("__key"), e_binop(e_var("at"), BinOp::Add, e_int(1))])
    };
    method(method_name).returns(TypeExpr::Str).body(vec![
        s_assign("at", e_call("strrpos", vec![e_this_prop("__key"), e_str("\\")])),
        s_return(e_ternary(
            same(e_var("at"), e_bool(false)),
            if before { e_str("") } else { e_this_prop("__key") },
            found,
        )),
    ])
}

/// Builds `__toString()` after php-src's `_const_string()`.
fn to_string_method() -> MethodBuilder {
    let scalar = |value: Expr| e_cast(crate::parser::ast::CastType::String, value);
    method("__toString").returns(TypeExpr::Str).body(vec![
        s_assign("value", e_this_prop("__value")),
        s_assign("persistent", same(e_call(FILE_OF, vec![e_this_prop("__key")]), e_bool(false))),
        s_assign("deprecated", e_call(DEPRECATED, vec![e_this_prop("__key")])),
        s_assign("flags", e_ternary(e_var("persistent"), e_str("persistent"), e_str(""))),
        s_if(
            e_var("deprecated"),
            vec![s_assign(
                "flags",
                e_ternary(e_var("persistent"), e_str("persistent, deprecated"), e_str("deprecated")),
            )],
            vec![],
            None,
        ),
        s_assign(
            "type",
            e_ternary(
                e_call("is_object", vec![e_var("value")]),
                e_str("object"),
                e_call("get_debug_type", vec![e_var("value")]),
            ),
        ),
        s_return(e_concat_all(vec![
            e_str("Constant [ "),
            e_ternary(
                same(e_var("flags"), e_str("")),
                e_str(""),
                e_concat_all(vec![e_str("<"), e_var("flags"), e_str("> ")]),
            ),
            e_var("type"),
            e_str(" "),
            e_this_prop("__key"),
            e_str(" ] { "),
            e_ternary(e_call("is_array", vec![e_var("value")]), e_str("Array"), scalar(e_var("value"))),
            e_str(" }\n"),
        ])),
    ])
}

/// Builds the `ReflectionConstant` declaration.
fn class_declaration() -> Stmt {
    class("ReflectionConstant")
        .implements("Reflector")
        .prop("name", TypeExpr::Str, None)
        .private_prop("__key", TypeExpr::Str, Some(e_str("")))
        .private_prop("__value", t_mixed(), Some(e_null()))
        .method(constructor())
        .method(method("getName").returns(TypeExpr::Str).returning(e_this_prop("__key")))
        .method(name_part("getNamespaceName", true))
        .method(name_part("getShortName", false))
        .method(method("getValue").returns(t_mixed()).returning(e_this_prop("__value")))
        .method(method("isDeprecated").returns(TypeExpr::Bool)
            .returning(e_call(DEPRECATED, vec![e_this_prop("__key")])))
        .method(method("getFileName").returns(t_union(vec![TypeExpr::Str, TypeExpr::Bool]))
            .returning(e_call(FILE_OF, vec![e_this_prop("__key")])))
        .method(method("getExtension").returns(t_nullable(t_class("ReflectionExtension"))).body(vec![
            s_assign("name", e_method_call(e_this(), "getExtensionName", vec![])),
            s_return(e_ternary(
                e_call("is_string", vec![e_var("name")]),
                e_new_fq("ReflectionExtension", vec![e_cast(crate::parser::ast::CastType::String, e_var("name"))]),
                e_null(),
            )),
        ]))
        .method(method("getExtensionName").returns(t_union(vec![TypeExpr::Str, TypeExpr::Bool])).body(vec![
            s_if(
                e_binop(e_call(FILE_OF, vec![e_this_prop("__key")]), BinOp::StrictNotEq, e_bool(false)),
                vec![s_return(e_bool(false))],
                vec![],
                None,
            ),
            s_assign("name", e_call(EXTENSION_OF, vec![e_this_prop("__key")])),
            s_return(e_ternary(same(e_var("name"), e_str("")), e_bool(false), e_var("name"))),
        ]))
        .method(to_string_method())
        .method(method("getAttributes")
            .param_default("name", t_nullable(TypeExpr::Str), e_null())
            .param_default("flags", TypeExpr::Int, e_int(0))
            .returns(t_array())
            .body(vec![
                s_assign("all", e_call(ATTRIBUTES_OF, vec![e_this_prop("__key")])),
                s_if(same(e_var("name"), e_null()), vec![s_return(e_var("all"))], vec![], None),
                s_assign("found", e_array(vec![])),
                s_foreach(e_var("all"), None, "attribute", vec![s_if(
                    e_ternary(
                        e_binop(e_binop(e_var("flags"), BinOp::BitAnd, e_int(2)), BinOp::StrictEq, e_int(0)),
                        same(e_call("strcasecmp", vec![
                            e_method_call(e_var("attribute"), "getName", vec![]),
                            e_cast(crate::parser::ast::CastType::String, e_var("name")),
                        ]), e_int(0)),
                        e_call("is_a", vec![
                            e_method_call(e_var("attribute"), "getName", vec![]),
                            e_cast(crate::parser::ast::CastType::String, e_var("name")),
                            e_bool(true),
                        ]),
                    ),
                    vec![s_array_push("found", e_var("attribute"))],
                    vec![],
                    None,
                )]),
                s_return(e_var("found")),
            ]))
        .build()
}
