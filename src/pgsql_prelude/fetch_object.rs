//! Purpose:
//! Builds `pg_fetch_object()` and its class checks as AST.
//!
//! Called from:
//! - `super::build::declarations()`.
//!
//! Key details:
//! - `tests/fixtures/preludes/pgsql_fetch_object.php` is the commented PHP reference: a parity test keeps both equal.

use crate::parser::ast::{BinOp, CastType, Program, Stmt, TypeExpr};
use crate::source::SourceMode;
use crate::synthetic_class::*;

/// Builds function `pg_fetch_object`.
fn decl_fn_pg_fetch_object() -> Stmt {
    function("pg_fetch_object")
        .param("result", t_class("PgSql\\Result"))
        .param_default("row", t_nullable(TypeExpr::Int), e_null())
        .param_default("class", TypeExpr::Str, e_str("stdClass"))
        .param_default("constructor_args", t_array(), e_array(vec![]))
        .returns(t_union(vec![t_class("object"), TypeExpr::False]))
        .body(vec![
            s_assign("interface", e_str("")),
            s_assign("known", e_binop(e_call("strtolower", vec![e_var("class")]), BinOp::StrictEq, e_str("stdclass"))),
            s_if(
                e_not(e_var("known")),
                vec![
                    s_foreach(e_call("get_declared_classes", vec![]), None, "name", vec![
                        s_if(
                            e_binop(e_call("strcasecmp", vec![e_var("name"), e_var("class")]), BinOp::StrictEq, e_int(0)),
                            vec![
                                s_assign("class", e_var("name")),
                                s_assign("known", e_bool(true)),
                                s_break(1),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                ],
                vec![],
                None,
            ),
            s_if(
                e_not(e_var("known")),
                vec![
                    s_foreach(e_call("get_declared_interfaces", vec![]), None, "name", vec![
                        s_if(
                            e_binop(e_call("strcasecmp", vec![e_var("name"), e_var("class")]), BinOp::StrictEq, e_int(0)),
                            vec![
                                s_assign("interface", e_var("name")),
                                s_assign("known", e_bool(true)),
                                s_break(1),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                ],
                vec![],
                None,
            ),
            s_if(
                e_not(e_var("known")),
                vec![
                    s_assign("runtime", e_call("__elephc_pg_runtime_fetch", vec![e_var("result"), e_var("row"), e_var("class"), e_var("constructor_args")])),
                    s_if(
                        e_binop(e_var("runtime"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_return(e_var("runtime")),
                        ],
                        vec![],
                        None,
                    ),
                    s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("pg_fetch_object(): Argument #3 ($class) must be a valid class name, "), BinOp::Concat, e_var("class")), BinOp::Concat, e_str(" given"))])),
                ],
                vec![],
                None,
            ),
            s_assign("fields", e_call("__elephc_pg_object_row", vec![e_var("result"), e_var("row")])),
            s_if(
                e_binop(e_var("fields"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("interface"), BinOp::StrictNotEq, e_str("")),
                vec![
                    s_throw(e_new("Error", vec![e_binop(e_str("Cannot instantiate interface "), BinOp::Concat, e_var("interface"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_call("strtolower", vec![e_var("class")]), BinOp::StrictEq, e_str("stdclass")),
                vec![
                    s_if(
                        e_call("count", vec![e_var("constructor_args")]),
                        vec![
                            s_assign("message", e_str("pg_fetch_object(): Argument #3 ($class) must be empty when the specified class (stdClass) does not have a constructor")),
                            s_if(
                                e_binop(e_const("PHP_VERSION_ID"), BinOp::Lt, e_int(80300)),
                                vec![
                                    s_throw(e_new("Exception", vec![e_var("message")])),
                                ],
                                vec![],
                                None,
                            ),
                            s_throw(e_new("ValueError", vec![e_var("message")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("object", e_new("stdClass", vec![])),
                    s_foreach(e_var("fields"), Some("name"), "value", vec![
                        s_expr(e_assign(e_dyn_prop(e_var("object"), e_var("name")), e_var("value"))),
                    ]),
                    s_return(e_var("object")),
                ],
                vec![],
                None,
            ),
            s_assign("instance", e_call("__elephc_new_without_constructor", vec![e_var("class")])),
            s_assign("direct", e_not(e_call("method_exists", vec![e_var("class"), e_str("__set")]))),
            s_assign("hasConstructor", e_call("__elephc_class_has_constructor", vec![e_var("class")])),
            s_try(vec![
                s_foreach(e_var("fields"), Some("name"), "value", vec![
                    s_if(
                        e_not(e_call("__elephc_pg_hydrate_property", vec![e_var("instance"), e_cast(CastType::String, e_var("name")), e_var("value"), e_var("direct")])),
                        vec![
                            s_expr(e_assign(e_dyn_prop(e_var("instance"), e_var("name")), e_var("value"))),
                        ],
                        vec![],
                        None,
                    ),
                ]),
            ], vec![
                (vec!["Throwable"], Some("fieldError"), vec![
                    s_if(
                        e_binop(e_binop(e_const("PHP_VERSION_ID"), BinOp::Lt, e_int(80200)), BinOp::And, e_var("hasConstructor")),
                        vec![
                            s_throw(e_new("Exception", vec![e_binop(e_binop(e_str("Could not execute "), BinOp::Concat, e_var("class")), BinOp::Concat, e_str("::__construct()")), e_int(0), e_var("fieldError")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_throw(e_var("fieldError")),
                ]),
            ], None),
            s_if(
                e_var("hasConstructor"),
                vec![
                    s_expr(e_call("call_user_func_array", vec![e_array(vec![e_var("instance"), e_str("__construct")]), e_var("constructor_args")])),
                ],
                vec![
                (e_call("count", vec![e_var("constructor_args")]), vec![
                    s_assign("message", e_binop(e_binop(e_str("pg_fetch_object(): Argument #3 ($class) must be empty when the specified class ("), BinOp::Concat, e_var("class")), BinOp::Concat, e_str(") does not have a constructor"))),
                    s_if(
                        e_binop(e_const("PHP_VERSION_ID"), BinOp::Lt, e_int(80300)),
                        vec![
                            s_throw(e_new("Exception", vec![e_var("message")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_throw(e_new("ValueError", vec![e_var("message")])),
                ]),
            ],
                None,
            ),
            s_return(e_var("instance")),
        ])
        .build()
}

/// Builds function `__elephc_pg_jump_warning`.
fn decl_fn_elephc_pg_jump_warning() -> Stmt {
    function("__elephc_pg_jump_warning")
        .param("result", t_class("PgSql\\Result"))
        .param("row", TypeExpr::Int)
        .param("caller", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("index", e_ternary(e_binop(e_const("PHP_VERSION_ID"), BinOp::Lt, e_int(80100)), e_call("get_resource_id", vec![e_call("__elephc_pg_legacy_handle", vec![e_var("result"), e_int(13)])]), e_call("spl_object_id", vec![e_var("result")]))),
            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_binop(e_binop(e_var("caller"), BinOp::Concat, e_str("(): Unable to jump to row ")), BinOp::Concat, e_var("row")), BinOp::Concat, e_str(" on PostgreSQL result index ")), BinOp::Concat, e_var("index"))])),
        ])
        .build()
}

/// Builds function `__elephc_pg_object_row`.
fn decl_fn_elephc_pg_object_row() -> Stmt {
    function("__elephc_pg_object_row")
        .param("result", t_mixed())
        .param("row", t_nullable(TypeExpr::Int))
        .returns(t_union(vec![t_array(), TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_binop(e_const("PHP_VERSION_ID"), BinOp::Lt, e_int(80100)), BinOp::And, e_call("is_resource", vec![e_var("result")])),
                vec![
                    s_assign("result", e_call("__elephc_pg_legacy_handle", vec![e_var("result"), e_int(0)])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("row"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_var("row"), BinOp::Lt, e_int(0)),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("pg_fetch_object(): Argument #2 ($row) must be greater than or equal to 0")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("row"), BinOp::GtEq, e_call("pg_num_rows", vec![e_var("result")])),
                        vec![
                            s_expr(e_call("__elephc_pg_jump_warning", vec![e_var("result"), e_var("row"), e_str("pg_fetch_object")])),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_call("pg_fetch_assoc", vec![e_var("result"), e_var("row")])),
        ])
        .build()
}

/// Builds these declarations in the order of the reference.
pub(super) fn declarations() -> Program {
    prelude_declarations(SourceMode::Internal, || {
        vec![
            decl_fn_pg_fetch_object(),
            decl_fn_elephc_pg_jump_warning(),
            decl_fn_elephc_pg_object_row(),
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The built declarations are the parse of the PHP reference.
    #[test]
    fn built_declarations_match_the_php_reference() {
        crate::synthetic_class::oracle::assert_matches_php(
            &declarations(),
            include_str!("../../tests/fixtures/preludes/pgsql_fetch_object.php"),
            SourceMode::Internal,
        );
    }
}
