//! Purpose:
//! Builds the hidden accessors of the `pgsql.*` INI settings as AST.
//!
//! Called from:
//! - `super::ini::declarations()`.
//!
//! Key details:
//! - `tests/fixtures/preludes/pgsql_ini.php` is the commented PHP reference: a parity test keeps both equal.

use crate::parser::ast::{BinOp, CastType, Program, Stmt, TypeExpr};
use crate::source::SourceMode;
use crate::synthetic_class::*;

/// Builds function `__elephc_pg_ini_index`.
fn decl_fn_elephc_pg_ini_index() -> Stmt {
    function("__elephc_pg_ini_index")
        .param("option", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_switch(e_var("option"), vec![
                (vec![e_str("pgsql.allow_persistent")], vec![
                    s_return(e_int(0)),
                ]),
                (vec![e_str("pgsql.max_links")], vec![
                    s_return(e_int(1)),
                ]),
                (vec![e_str("pgsql.max_persistent")], vec![
                    s_return(e_int(2)),
                ]),
                (vec![e_str("pgsql.auto_reset_persistent")], vec![
                    s_return(e_int(3)),
                ]),
                (vec![e_str("pgsql.ignore_notice")], vec![
                    s_return(e_int(4)),
                ]),
                (vec![e_str("pgsql.log_notice")], vec![
                    s_return(e_int(5)),
                ]),
            ], None),
            s_return(e_neg(e_int(1))),
        ])
        .build()
}

/// Builds function `__elephc_pg_ini_set`.
fn decl_fn_elephc_pg_ini_set() -> Stmt {
    function("__elephc_pg_ini_set")
        .param("index", TypeExpr::Int)
        .param("value", t_mixed())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_var("index"), BinOp::Lt, e_int(4)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("old", e_call("elephc_pg_ini_value", vec![e_var("index"), e_int(0)])),
            s_expr(e_call("elephc_pg_ini_change", vec![e_var("index"), e_cast(CastType::String, e_var("value"))])),
            s_return(e_var("old")),
        ])
        .build()
}

/// Builds function `__elephc_pg_ini_all`.
fn decl_fn_elephc_pg_ini_all() -> Stmt {
    function("__elephc_pg_ini_all")
        .param("details", TypeExpr::Bool)
        .returns(t_array())
        .body(vec![
            s_assign("out", e_array(vec![])),
            s_foreach(e_array(vec![e_str("pgsql.allow_persistent"), e_str("pgsql.auto_reset_persistent"), e_str("pgsql.ignore_notice"), e_str("pgsql.log_notice"), e_str("pgsql.max_links"), e_str("pgsql.max_persistent")]), None, "name", vec![
                s_assign("index", e_call("__elephc_pg_ini_index", vec![e_var("name")])),
                s_assign("value", e_call("elephc_pg_ini_value", vec![e_var("index"), e_int(0)])),
                s_if(
                    e_var("details"),
                    vec![
                        s_array_assign("out", e_var("name"), e_array_assoc(vec![(e_str("global_value"), e_call("elephc_pg_ini_value", vec![e_var("index"), e_int(1)])), (e_str("local_value"), e_var("value")), (e_str("access"), e_ternary(e_binop(e_var("index"), BinOp::Lt, e_int(4)), e_int(4), e_int(7)))])),
                    ],
                    vec![],
                    Some(vec![
                    s_array_assign("out", e_var("name"), e_var("value")),
                ]),
                ),
            ]),
            s_return(e_var("out")),
        ])
        .build()
}

/// Builds function `__elephc_pg_emit_notices`.
fn decl_fn_elephc_pg_emit_notices() -> Stmt {
    function("__elephc_pg_emit_notices")
        .param("function", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_while(e_bool(true), vec![
                s_assign("notice", e_call("elephc_pg_log_next", vec![])),
                s_if(
                    e_binop(e_var("notice"), BinOp::StrictEq, e_null()),
                    vec![
                        s_return_void(),
                    ],
                    vec![],
                    None,
                ),
                s_expr(e_call("__elephc_builtin_notice", vec![e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): ")), BinOp::Concat, e_var("notice"))])),
            ]),
        ])
        .build()
}

/// Builds these declarations in the order of the reference.
pub(super) fn declarations() -> Program {
    prelude_declarations(SourceMode::Internal, || {
        vec![
            decl_fn_elephc_pg_ini_index(),
            decl_fn_elephc_pg_ini_set(),
            decl_fn_elephc_pg_ini_all(),
            decl_fn_elephc_pg_emit_notices(),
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
            include_str!("../../tests/fixtures/preludes/pgsql_ini.php"),
            SourceMode::Internal,
        );
    }
}
