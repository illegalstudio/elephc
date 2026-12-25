//! Purpose:
//! Builds PostgreSQL's large-object functions as AST.
//!
//! Called from:
//! - `super::advanced::declarations()`.
//!
//! Key details:
//! - `tests/fixtures/preludes/pgsql_advanced_lob.php` is the commented PHP reference: a parity test keeps both equal.

use crate::parser::ast::{BinOp, CastType, Program, Stmt, TypeExpr};
use crate::source::SourceMode;
use crate::synthetic_class::*;

/// Builds function `__elephc_pg_oid`.
fn decl_fn_elephc_pg_oid() -> Stmt {
    function("__elephc_pg_oid")
        .param("oid", t_mixed())
        .param("allow_zero", TypeExpr::Bool)
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_call("is_string", vec![e_var("oid")]),
                vec![
                    s_assign("value", e_ternary(e_binop(e_call("strpos", vec![e_var("oid"), e_str("\0")]), BinOp::StrictEq, e_bool(false)), e_call("elephc_pg_lob_parse_oid", vec![e_var("oid")]), e_neg(e_int(1)))),
                    s_if(
                        e_binop(e_var("value"), BinOp::Lt, e_int(0)),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("Invalid OID value passed")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("value")),
                ],
                vec![
                (e_not(e_call("is_int", vec![e_var("oid")])), vec![
                    s_if(
                        e_call("is_object", vec![e_var("oid")]),
                        vec![
                            s_assign("type", e_call("get_class", vec![e_var("oid")])),
                        ],
                        vec![
                        (e_binop(e_var("oid"), BinOp::StrictEq, e_bool(true)), vec![
                            s_assign("type", e_str("true")),
                        ]),
                        (e_binop(e_var("oid"), BinOp::StrictEq, e_bool(false)), vec![
                            s_assign("type", e_str("false")),
                        ]),
                        (e_binop(e_var("oid"), BinOp::StrictEq, e_null()), vec![
                            s_assign("type", e_str("null")),
                        ]),
                        (e_call("is_float", vec![e_var("oid")]), vec![
                            s_assign("type", e_str("float")),
                        ]),
                    ],
                        Some(vec![
                        s_assign("type", e_call("gettype", vec![e_var("oid")])),
                    ]),
                    ),
                    s_throw(e_new("TypeError", vec![e_binop(e_binop(e_str("OID value must be of type string|int, "), BinOp::Concat, e_var("type")), BinOp::Concat, e_str(" given"))])),
                ]),
            ],
                None,
            ),
            s_assign("value", e_cast(CastType::Int, e_var("oid"))),
            s_if(
                e_binop(e_binop(e_var("value"), BinOp::Lt, e_int(0)), BinOp::Or, e_binop(e_not(e_var("allow_zero")), BinOp::And, e_binop(e_var("value"), BinOp::StrictEq, e_int(0)))),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("Invalid OID value passed")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("value")),
        ])
        .build()
}

/// Builds function `pg_lo_create`.
fn decl_fn_pg_lo_create() -> Stmt {
    function("pg_lo_create")
        .param_default("connection", t_mixed(), e_null())
        .param_default("oid", t_mixed(), e_null())
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_if(
                e_instance_of(e_var("connection"), "PgSql\\Connection"),
                vec![
                    s_assign("conn", e_call("__elephc_pg_link", vec![e_var("connection"), e_function_name()])),
                ],
                vec![],
                Some(vec![
                s_assign("oid", e_var("connection")),
                s_assign("conn", e_call("__elephc_pg_link", vec![e_null(), e_function_name()])),
            ]),
            ),
            s_assign("value", e_ternary(e_binop(e_var("oid"), BinOp::StrictEq, e_null()), e_int(0), e_call("__elephc_pg_oid", vec![e_var("oid"), e_bool(true)]))),
            s_assign("created", e_call("elephc_pg_lob_oid", vec![e_method_call(e_var("conn"), "__elephc_handle", vec![]), e_var("value"), e_int(0)])),
            s_if(
                e_binop(e_var("created"), BinOp::StrictEq, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_function_name(), BinOp::Concat, e_str("(): Unable to create PostgreSQL large object"))])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_var("created")),
        ])
        .build()
}

/// Builds function `pg_lo_unlink`.
fn decl_fn_pg_lo_unlink() -> Stmt {
    function("pg_lo_unlink")
        .param("connection", t_mixed())
        .param_default("oid", t_mixed(), e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_instance_of(e_var("connection"), "PgSql\\Connection"),
                vec![
                    s_assign("conn", e_call("__elephc_pg_link", vec![e_var("connection"), e_function_name()])),
                ],
                vec![],
                Some(vec![
                s_assign("oid", e_var("connection")),
                s_assign("conn", e_call("__elephc_pg_link", vec![e_null(), e_function_name()])),
            ]),
            ),
            s_assign("value", e_call("__elephc_pg_oid", vec![e_var("oid"), e_bool(false)])),
            s_if(
                e_binop(e_call("elephc_pg_lob_oid", vec![e_method_call(e_var("conn"), "__elephc_handle", vec![]), e_var("value"), e_int(1)]), BinOp::StrictEq, e_int(1)),
                vec![
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_function_name(), BinOp::Concat, e_str("(): Unable to delete PostgreSQL large object ")), BinOp::Concat, e_var("value"))])),
            s_return(e_bool(false)),
        ])
        .build()
}

/// Builds function `pg_lo_open`.
fn decl_fn_pg_lo_open() -> Stmt {
    function("pg_lo_open")
        .param("connection", t_mixed())
        .param_default("oid", t_mixed(), e_null())
        .param_default("mode", TypeExpr::Str, e_str(""))
        .returns(t_union(vec![t_class("PgSql\\Lob"), TypeExpr::False]))
        .body(vec![
            s_if(
                e_instance_of(e_var("connection"), "PgSql\\Connection"),
                vec![
                    s_assign("conn", e_call("__elephc_pg_link", vec![e_var("connection"), e_function_name()])),
                ],
                vec![],
                Some(vec![
                s_assign("mode", e_cast(CastType::String, e_var("oid"))),
                s_assign("oid", e_var("connection")),
                s_assign("conn", e_call("__elephc_pg_link", vec![e_null(), e_function_name()])),
            ]),
            ),
            s_assign("value", e_call("__elephc_pg_oid", vec![e_var("oid"), e_bool(false)])),
            s_if(
                e_binop(e_var("mode"), BinOp::StrictEq, e_str("r")),
                vec![
                    s_assign("bits", e_int(1)),
                ],
                vec![
                (e_binop(e_var("mode"), BinOp::StrictEq, e_str("w")), vec![
                    s_assign("bits", e_int(2)),
                ]),
                (e_binop(e_binop(e_var("mode"), BinOp::StrictEq, e_str("r+")), BinOp::Or, e_binop(e_var("mode"), BinOp::StrictEq, e_str("w+"))), vec![
                    s_assign("bits", e_int(3)),
                ]),
            ],
                Some(vec![
                s_throw(e_new("ValueError", vec![e_str("Mode must be one of 'r', 'r+', 'w', or 'w+'")])),
            ]),
            ),
            s_assign("id", e_call("elephc_pg_lob_open", vec![e_method_call(e_var("conn"), "__elephc_handle", vec![]), e_var("value"), e_var("bits"), e_cast(CastType::Int, e_binop(e_index(e_var("mode"), e_int(0)), BinOp::StrictEq, e_str("w")))])),
            s_if(
                e_binop(e_var("id"), BinOp::StrictEq, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_static_call("PgSql\\Lob", "__elephc_from_handle", vec![e_var("id")])),
        ])
        .build()
}

/// Builds function `pg_lo_close`.
fn decl_fn_pg_lo_close() -> Stmt {
    function("pg_lo_close")
        .param("lob", t_class("PgSql\\Lob"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("closed", e_binop(e_call("elephc_pg_lob_position", vec![e_method_call(e_var("lob"), "__elephc_handle", vec![]), e_int(0), e_int(0), e_int(0)]), BinOp::StrictEq, e_int(0))),
            s_expr(e_method_call(e_var("lob"), "__elephc_release", vec![])),
            s_return(e_var("closed")),
        ])
        .build()
}

/// Builds function `pg_lo_read`.
fn decl_fn_pg_lo_read() -> Stmt {
    function("pg_lo_read")
        .param("lob", t_class("PgSql\\Lob"))
        .param_default("length", TypeExpr::Int, e_int(8192))
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_var("length"), BinOp::Lt, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("pg_lo_read(): Argument #2 ($length) must be greater or equal than 0")])),
                ],
                vec![],
                None,
            ),
            s_assign("hex", e_call("elephc_pg_lob_read", vec![e_method_call(e_var("lob"), "__elephc_handle", vec![]), e_var("length")])),
            s_if(
                e_binop(e_var("hex"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_call("hex2bin", vec![e_var("hex")])),
        ])
        .build()
}

/// Builds function `pg_lo_write`.
fn decl_fn_pg_lo_write() -> Stmt {
    function("pg_lo_write")
        .param("lob", t_class("PgSql\\Lob"))
        .param("data", TypeExpr::Str)
        .param_default("length", t_nullable(TypeExpr::Int), e_null())
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80500)), BinOp::And, e_binop(e_call("strpos", vec![e_var("data"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false))),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("pg_lo_write(): Argument #2 ($data) must not contain any null bytes")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("length"), BinOp::StrictNotEq, e_null()),
                vec![
                    s_if(
                        e_binop(e_var("length"), BinOp::Lt, e_int(0)),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("pg_lo_write(): Argument #3 ($length) must be greater than or equal to 0")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("length"), BinOp::Gt, e_call("strlen", vec![e_var("data")])),
                        vec![
                            s_throw(e_new("ValueError", vec![e_str("pg_lo_write(): Argument #3 ($length) must be less than or equal to the length of argument #2 ($buf)")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("data", e_call("substr", vec![e_var("data"), e_int(0), e_var("length")])),
                ],
                vec![],
                None,
            ),
            s_assign("written", e_call("elephc_pg_lob_write", vec![e_method_call(e_var("lob"), "__elephc_handle", vec![]), e_call("bin2hex", vec![e_var("data")])])),
            s_if(
                e_binop(e_var("written"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_var("written")),
        ])
        .build()
}

/// Builds function `pg_lo_read_all`.
fn decl_fn_pg_lo_read_all() -> Stmt {
    function("pg_lo_read_all")
        .param("lob", t_class("PgSql\\Lob"))
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("total", e_int(0)),
            s_while(e_bool(true), vec![
                s_assign("chunk", e_call("pg_lo_read", vec![e_var("lob")])),
                s_if(
                    e_binop(e_binop(e_var("chunk"), BinOp::StrictEq, e_bool(false)), BinOp::Or, e_binop(e_var("chunk"), BinOp::StrictEq, e_str(""))),
                    vec![
                        s_return(e_var("total")),
                    ],
                    vec![],
                    None,
                ),
                s_echo(e_var("chunk")),
                s_assign("total", e_binop(e_var("total"), BinOp::Add, e_call("strlen", vec![e_var("chunk")]))),
            ]),
        ])
        .build()
}

/// Builds function `pg_lo_seek`.
fn decl_fn_pg_lo_seek() -> Stmt {
    function("pg_lo_seek")
        .param("lob", t_class("PgSql\\Lob"))
        .param("offset", TypeExpr::Int)
        .param_default("whence", TypeExpr::Int, e_const("SEEK_CUR"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_binop(e_var("whence"), BinOp::Lt, e_int(0)), BinOp::Or, e_binop(e_var("whence"), BinOp::Gt, e_int(2))),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("pg_lo_seek(): Argument #3 ($whence) must be one of PGSQL_SEEK_SET, PGSQL_SEEK_CUR, or PGSQL_SEEK_END")])),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_call("elephc_pg_lob_position", vec![e_method_call(e_var("lob"), "__elephc_handle", vec![]), e_int(1), e_var("offset"), e_var("whence")]), BinOp::GtEq, e_int(0))),
        ])
        .build()
}

/// Builds function `pg_lo_tell`.
fn decl_fn_pg_lo_tell() -> Stmt {
    function("pg_lo_tell")
        .param("lob", t_class("PgSql\\Lob"))
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_call("elephc_pg_lob_position", vec![e_method_call(e_var("lob"), "__elephc_handle", vec![]), e_int(2), e_int(0), e_int(0)])),
        ])
        .build()
}

/// Builds function `pg_lo_truncate`.
fn decl_fn_pg_lo_truncate() -> Stmt {
    function("pg_lo_truncate")
        .param("lob", t_class("PgSql\\Lob"))
        .param("size", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_call("elephc_pg_lob_position", vec![e_method_call(e_var("lob"), "__elephc_handle", vec![]), e_int(3), e_var("size"), e_int(0)]), BinOp::StrictEq, e_int(0))),
        ])
        .build()
}

/// Builds function `pg_lo_import`.
fn decl_fn_pg_lo_import() -> Stmt {
    function("pg_lo_import")
        .param("connection", t_mixed())
        .param_default("filename", t_mixed(), e_null())
        .param_default("oid", t_mixed(), e_null())
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_if(
                e_instance_of(e_var("connection"), "PgSql\\Connection"),
                vec![
                    s_assign("conn", e_call("__elephc_pg_link", vec![e_var("connection"), e_function_name()])),
                ],
                vec![],
                Some(vec![
                s_assign("oid", e_var("filename")),
                s_assign("filename", e_var("connection")),
                s_assign("conn", e_call("__elephc_pg_link", vec![e_null(), e_function_name()])),
            ]),
            ),
            s_assign("value", e_ternary(e_binop(e_var("oid"), BinOp::StrictEq, e_null()), e_int(0), e_call("__elephc_pg_oid", vec![e_var("oid"), e_bool(true)]))),
            s_assign("file", e_call("fopen", vec![e_cast(CastType::String, e_var("filename")), e_str("rb")])),
            s_if(
                e_binop(e_var("file"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_try(vec![
                s_assign("created", e_call("elephc_pg_lob_oid", vec![e_method_call(e_var("conn"), "__elephc_handle", vec![]), e_var("value"), e_int(0)])),
                s_if(
                    e_binop(e_var("created"), BinOp::StrictEq, e_int(0)),
                    vec![
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_assign("lob", e_call("pg_lo_open", vec![e_var("conn"), e_var("created"), e_str("w")])),
                s_if(
                    e_binop(e_var("lob"), BinOp::StrictEq, e_bool(false)),
                    vec![
                        s_expr(e_call("pg_lo_unlink", vec![e_var("conn"), e_var("created")])),
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_assign("done", e_bool(false)),
                s_try(vec![
                    s_while(e_not(e_call("feof", vec![e_var("file")])), vec![
                        s_assign("chunk", e_call("fread", vec![e_var("file"), e_int(8192)])),
                        s_if(
                            e_binop(e_binop(e_var("chunk"), BinOp::StrictEq, e_bool(false)), BinOp::Or, e_binop(e_call("elephc_pg_lob_write", vec![e_method_call(e_var("lob"), "__elephc_handle", vec![]), e_call("bin2hex", vec![e_var("chunk")])]), BinOp::StrictNotEq, e_call("strlen", vec![e_var("chunk")]))),
                            vec![
                                s_return(e_bool(false)),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_assign("done", e_bool(true)),
                ], vec![
                ], Some(vec![
                    s_expr(e_call("pg_lo_close", vec![e_var("lob")])),
                    s_if(
                        e_not(e_var("done")),
                        vec![
                            s_expr(e_call("pg_lo_unlink", vec![e_var("conn"), e_var("created")])),
                        ],
                        vec![],
                        None,
                    ),
                ])),
                s_return(e_var("created")),
            ], vec![
            ], Some(vec![
                s_expr(e_call("fclose", vec![e_var("file")])),
            ])),
        ])
        .build()
}

/// Builds function `pg_lo_export`.
fn decl_fn_pg_lo_export() -> Stmt {
    function("pg_lo_export")
        .param("connection", t_mixed())
        .param_default("oid", t_mixed(), e_null())
        .param_default("filename", t_mixed(), e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_instance_of(e_var("connection"), "PgSql\\Connection"),
                vec![
                    s_assign("conn", e_call("__elephc_pg_link", vec![e_var("connection"), e_function_name()])),
                ],
                vec![],
                Some(vec![
                s_assign("filename", e_var("oid")),
                s_assign("oid", e_var("connection")),
                s_assign("conn", e_call("__elephc_pg_link", vec![e_null(), e_function_name()])),
            ]),
            ),
            s_assign("lob", e_call("pg_lo_open", vec![e_var("conn"), e_var("oid"), e_str("r")])),
            s_if(
                e_binop(e_var("lob"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_try(vec![
                s_assign("file", e_call("fopen", vec![e_cast(CastType::String, e_var("filename")), e_str("wb")])),
                s_if(
                    e_binop(e_var("file"), BinOp::StrictEq, e_bool(false)),
                    vec![
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_try(vec![
                    s_while(e_bool(true), vec![
                        s_assign("chunk", e_call("pg_lo_read", vec![e_var("lob")])),
                        s_if(
                            e_binop(e_var("chunk"), BinOp::StrictEq, e_bool(false)),
                            vec![
                                s_return(e_bool(false)),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_binop(e_var("chunk"), BinOp::StrictEq, e_str("")),
                            vec![
                                s_return(e_bool(true)),
                            ],
                            vec![],
                            None,
                        ),
                        s_if(
                            e_binop(e_call("fwrite", vec![e_var("file"), e_var("chunk")]), BinOp::StrictNotEq, e_call("strlen", vec![e_var("chunk")])),
                            vec![
                                s_return(e_bool(false)),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                ], vec![
                ], Some(vec![
                    s_expr(e_call("fclose", vec![e_var("file")])),
                ])),
            ], vec![
            ], Some(vec![
                s_expr(e_call("pg_lo_close", vec![e_var("lob")])),
            ])),
        ])
        .build()
}

/// Builds these declarations in the order of the reference.
pub(super) fn declarations() -> Program {
    prelude_declarations(SourceMode::Internal, || {
        vec![
            decl_fn_elephc_pg_oid(),
            decl_fn_pg_lo_create(),
            decl_fn_pg_lo_unlink(),
            decl_fn_pg_lo_open(),
            decl_fn_pg_lo_close(),
            decl_fn_pg_lo_read(),
            decl_fn_pg_lo_write(),
            decl_fn_pg_lo_read_all(),
            decl_fn_pg_lo_seek(),
            decl_fn_pg_lo_tell(),
            decl_fn_pg_lo_truncate(),
            decl_fn_pg_lo_import(),
            decl_fn_pg_lo_export(),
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
            include_str!("../../tests/fixtures/preludes/pgsql_advanced_lob.php"),
            SourceMode::Internal,
        );
    }
}
