//! Purpose:
//! Builds PostgreSQL's COPY functions as AST.
//!
//! Called from:
//! - `super::advanced::declarations()`.
//!
//! Key details:
//! - `tests/fixtures/preludes/pgsql_advanced_copy.php` is the commented PHP reference: a parity test keeps both equal.

use crate::parser::ast::{BinOp, CastType, Program, Stmt, TypeExpr};
use crate::source::SourceMode;
use crate::synthetic_class::*;

/// Builds function `pg_put_copy_data`.
fn decl_fn_pg_put_copy_data() -> Stmt {
    function("pg_put_copy_data")
        .param("connection", t_class("PgSql\\Connection"))
        .param("cmd", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_call("elephc_pg_copy_write", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_call("bin2hex", vec![e_var("cmd")]), e_int(0)])),
        ])
        .build()
}

/// Builds function `pg_put_copy_end`.
fn decl_fn_pg_put_copy_end() -> Stmt {
    function("pg_put_copy_end")
        .param("connection", t_class("PgSql\\Connection"))
        .param_default("error", t_nullable(TypeExpr::Str), e_null())
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_call("elephc_pg_copy_end", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_var("error"), e_int(0)])),
        ])
        .build()
}

/// Builds function `pg_put_line`.
fn decl_fn_pg_put_line() -> Stmt {
    function("pg_put_line")
        .param("connection", t_mixed())
        .param_default("query", TypeExpr::Str, e_str(""))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_instance_of(e_var("connection"), "PgSql\\Connection"),
                vec![
                    s_assign("conn", e_call("__elephc_pg_link", vec![e_var("connection"), e_function_name()])),
                ],
                vec![],
                Some(vec![
                s_assign("query", e_cast(CastType::String, e_var("connection"))),
                s_assign("conn", e_call("__elephc_pg_link", vec![e_null(), e_function_name()])),
            ]),
            ),
            s_return(e_binop(e_call("elephc_pg_copy_write", vec![e_method_call(e_var("conn"), "__elephc_handle", vec![]), e_var("query"), e_int(1)]), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}

/// Builds function `pg_end_copy`.
fn decl_fn_pg_end_copy() -> Stmt {
    function("pg_end_copy")
        .param_default("connection", t_nullable(t_class("PgSql\\Connection")), e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("conn", e_call("__elephc_pg_link", vec![e_var("connection"), e_function_name()])),
            s_return(e_binop(e_call("elephc_pg_copy_end", vec![e_method_call(e_var("conn"), "__elephc_handle", vec![]), e_null(), e_int(1)]), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}

/// Builds function `__elephc_pg_begin_copy`.
fn decl_fn_elephc_pg_begin_copy() -> Stmt {
    function("__elephc_pg_begin_copy")
        .param("connection", t_class("PgSql\\Connection"))
        .param("table", TypeExpr::Str)
        .param("separator", TypeExpr::Str)
        .param("null_as", TypeExpr::Str)
        .param("incoming", TypeExpr::Bool)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("strlen", vec![e_var("separator")]), BinOp::StrictNotEq, e_int(1)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("COPY separator must be one character")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_binop(e_call("strpos", vec![e_var("table"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false)), BinOp::Or, e_binop(e_call("strpos", vec![e_var("null_as"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false))), BinOp::Or, e_binop(e_var("separator"), BinOp::StrictEq, e_str("\0"))),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("COPY arguments must not contain any null bytes")])),
                ],
                vec![],
                None,
            ),
            s_assign("direction", e_ternary(e_var("incoming"), e_str(" FROM STDIN"), e_str(" TO STDOUT"))),
            s_assign("delim", e_call("pg_escape_literal", vec![e_var("connection"), e_var("separator")])),
            s_assign("decoded", e_call("elephc_pg_copy_marker", vec![e_var("null_as")])),
            s_if(
                e_binop(e_var("decoded"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("marker", e_call("pg_escape_literal", vec![e_var("connection"), e_var("decoded")])),
            s_if(
                e_binop(e_binop(e_var("marker"), BinOp::StrictEq, e_bool(false)), BinOp::Or, e_binop(e_var("delim"), BinOp::StrictEq, e_bool(false))),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("sql", e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("COPY "), BinOp::Concat, e_var("table")), BinOp::Concat, e_var("direction")), BinOp::Concat, e_str(" DELIMITER ")), BinOp::Concat, e_var("delim")), BinOp::Concat, e_str(" NULL AS ")), BinOp::Concat, e_var("marker"))),
            s_return(e_binop(e_call("elephc_pg_copy_start", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_var("sql"), e_cast(CastType::Int, e_var("incoming"))]), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}

/// Builds function `pg_copy_to`.
fn decl_fn_pg_copy_to() -> Stmt {
    function("pg_copy_to")
        .param("connection", t_class("PgSql\\Connection"))
        .param("table_name", TypeExpr::Str)
        .param_default("separator", TypeExpr::Str, e_str("\t"))
        .param_default("null_as", TypeExpr::Str, e_str("\\\\N"))
        .returns(t_union(vec![t_array(), TypeExpr::False]))
        .body(vec![
            s_if(
                e_not(e_call("__elephc_pg_begin_copy", vec![e_var("connection"), e_var("table_name"), e_var("separator"), e_var("null_as"), e_bool(false)])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("rows", e_array(vec![])),
            s_assign("key", e_method_call(e_var("connection"), "__elephc_handle", vec![])),
            s_while(e_bool(true), vec![
                s_assign("hex", e_call("elephc_pg_copy_read", vec![e_var("key")])),
                s_if(
                    e_binop(e_var("hex"), BinOp::StrictEq, e_null()),
                    vec![
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("hex"), BinOp::StrictEq, e_str("")),
                    vec![
                        s_return(e_var("rows")),
                    ],
                    vec![],
                    None,
                ),
                s_array_push("rows", e_call("hex2bin", vec![e_var("hex")])),
            ]),
        ])
        .build()
}

/// Builds function `pg_copy_from`.
fn decl_fn_pg_copy_from() -> Stmt {
    function("pg_copy_from")
        .param("connection", t_class("PgSql\\Connection"))
        .param("table_name", TypeExpr::Str)
        .param("rows", TypeExpr::Iterable)
        .param_default("separator", TypeExpr::Str, e_str("\t"))
        .param_default("null_as", TypeExpr::Str, e_str("\\\\N"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_not(e_call("__elephc_pg_begin_copy", vec![e_var("connection"), e_var("table_name"), e_var("separator"), e_var("null_as"), e_bool(true)])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("key", e_method_call(e_var("connection"), "__elephc_handle", vec![])),
            s_assign("complete", e_bool(false)),
            s_try(vec![
                s_foreach(e_var("rows"), None, "value", vec![
                    s_assign("row", e_cast(CastType::String, e_var("value"))),
                    s_if(
                        e_binop(e_binop(e_var("row"), BinOp::StrictNotEq, e_str("")), BinOp::And, e_not(e_call("str_ends_with", vec![e_var("row"), e_str("\n")]))),
                        vec![
                            s_assign("row", e_binop(e_var("row"), BinOp::Concat, e_str("\n"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_call("elephc_pg_copy_write", vec![e_var("key"), e_call("bin2hex", vec![e_var("row")]), e_int(0)]), BinOp::StrictNotEq, e_int(1)),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                ]),
                s_assign("complete", e_bool(true)),
            ], vec![
            ], Some(vec![
                s_if(
                    e_not(e_var("complete")),
                    vec![
                        s_expr(e_call("elephc_pg_copy_end", vec![e_var("key"), e_str("COPY input interrupted"), e_int(2)])),
                    ],
                    vec![],
                    None,
                ),
            ])),
            s_return(e_binop(e_call("elephc_pg_copy_end", vec![e_var("key"), e_null(), e_int(2)]), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}

/// Builds these declarations in the order of the reference.
pub(super) fn declarations() -> Program {
    prelude_declarations(SourceMode::Internal, || {
        vec![
            decl_fn_pg_put_copy_data(),
            decl_fn_pg_put_copy_end(),
            decl_fn_pg_put_line(),
            decl_fn_pg_end_copy(),
            decl_fn_elephc_pg_begin_copy(),
            decl_fn_pg_copy_to(),
            decl_fn_pg_copy_from(),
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
            include_str!("../../tests/fixtures/preludes/pgsql_advanced_copy.php"),
            SourceMode::Internal,
        );
    }
}
