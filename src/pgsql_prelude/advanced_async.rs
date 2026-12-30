//! Purpose:
//! Builds PostgreSQL's asynchronous result and socket functions as AST.
//!
//! Called from:
//! - `super::advanced::declarations()`.
//!
//! Key details:
//! - `tests/fixtures/preludes/pgsql_advanced_async.php` is the commented PHP reference: a parity test keeps both equal.

use crate::parser::ast::{BinOp, CastType, Program, Stmt, TypeExpr};
use crate::source::SourceMode;
use crate::synthetic_class::*;

/// Builds function `__elephc_pg_sent`.
fn decl_fn_elephc_pg_sent() -> Stmt {
    function("__elephc_pg_sent")
        .param("status", TypeExpr::Int)
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::Bool]))
        .body(vec![
            s_if(
                e_binop(e_var("status"), BinOp::StrictEq, e_int(0)),
                vec![
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("status"), BinOp::StrictEq, e_int(1)),
                vec![
                    s_return(e_int(0)),
                ],
                vec![],
                None,
            ),
            s_return(e_bool(false)),
        ])
        .build()
}

/// Builds function `pg_send_query`.
fn decl_fn_pg_send_query() -> Stmt {
    function("pg_send_query")
        .param("connection", t_class("PgSql\\Connection"))
        .param("query", TypeExpr::Str)
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::Bool]))
        .body(vec![
            s_return(e_call("__elephc_pg_sent", vec![e_call("elephc_pg_send", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_int(0), e_str(""), e_var("query"), e_str("")])])),
        ])
        .build()
}

/// Builds function `pg_send_query_params`.
fn decl_fn_pg_send_query_params() -> Stmt {
    function("pg_send_query_params")
        .param("connection", t_class("PgSql\\Connection"))
        .param("query", TypeExpr::Str)
        .param("params", t_array())
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::Bool]))
        .body(vec![
            s_return(e_call("__elephc_pg_sent", vec![e_call("elephc_pg_send", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_int(1), e_str(""), e_var("query"), e_call("__elephc_pg_parameter_frame", vec![e_var("params")])])])),
        ])
        .build()
}

/// Builds function `pg_send_prepare`.
fn decl_fn_pg_send_prepare() -> Stmt {
    function("pg_send_prepare")
        .param("connection", t_class("PgSql\\Connection"))
        .param("statement_name", TypeExpr::Str)
        .param("query", TypeExpr::Str)
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::Bool]))
        .body(vec![
            s_return(e_call("__elephc_pg_sent", vec![e_call("elephc_pg_send", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_int(2), e_var("statement_name"), e_var("query"), e_str("")])])),
        ])
        .build()
}

/// Builds function `pg_send_execute`.
fn decl_fn_pg_send_execute() -> Stmt {
    function("pg_send_execute")
        .param("connection", t_class("PgSql\\Connection"))
        .param("statement_name", TypeExpr::Str)
        .param("params", t_array())
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::Bool]))
        .body(vec![
            s_return(e_call("__elephc_pg_sent", vec![e_call("elephc_pg_send", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_int(3), e_var("statement_name"), e_str(""), e_call("__elephc_pg_parameter_frame", vec![e_var("params")])])])),
        ])
        .build()
}

/// Builds function `pg_get_result`.
fn decl_fn_pg_get_result() -> Stmt {
    function("pg_get_result")
        .param("connection", t_class("PgSql\\Connection"))
        .returns(t_union(vec![t_class("PgSql\\Result"), TypeExpr::False]))
        .body(vec![
            s_assign("id", e_call("elephc_pg_next_result", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![])])),
            s_if(
                e_binop(e_var("id"), BinOp::StrictEq, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_static_call("PgSql\\Result", "__elephc_from_handle", vec![e_var("id")])),
        ])
        .build()
}

/// Builds function `pg_get_notify`.
fn decl_fn_pg_get_notify() -> Stmt {
    function("pg_get_notify")
        .param("connection", t_class("PgSql\\Connection"))
        .param_default("mode", TypeExpr::Int, e_const("PGSQL_ASSOC"))
        .returns(t_union(vec![t_array(), TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_binop(e_var("mode"), BinOp::Lt, e_int(1)), BinOp::Or, e_binop(e_var("mode"), BinOp::Gt, e_int(3))),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("pg_get_notify(): Argument #2 ($mode) must be one of PGSQL_ASSOC, PGSQL_NUM, or PGSQL_BOTH")])),
                ],
                vec![],
                None,
            ),
            s_assign("pid", e_call("elephc_pg_notify", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![])])),
            s_if(
                e_binop(e_var("pid"), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("message", e_call("elephc_pg_notify_text", vec![e_int(0)])),
            s_assign("payload", e_call("elephc_pg_notify_text", vec![e_int(1)])),
            s_assign("result", e_array(vec![])),
            s_if(
                e_binop(e_var("mode"), BinOp::BitAnd, e_int(2)),
                vec![
                    s_array_assign("result", e_int(0), e_var("message")),
                    s_array_assign("result", e_int(1), e_var("pid")),
                    s_array_assign("result", e_int(2), e_var("payload")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("mode"), BinOp::BitAnd, e_int(1)),
                vec![
                    s_array_assign("result", e_str("message"), e_var("message")),
                    s_array_assign("result", e_str("pid"), e_var("pid")),
                    s_array_assign("result", e_str("payload"), e_var("payload")),
                ],
                vec![],
                None,
            ),
            s_return(e_var("result")),
        ])
        .build()
}

/// Builds function `pg_get_pid`.
fn decl_fn_pg_get_pid() -> Stmt {
    function("pg_get_pid")
        .param("connection", t_class("PgSql\\Connection"))
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_call("elephc_pg_async_state", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_int(4), e_int(0)])),
        ])
        .build()
}

/// Builds function `pg_consume_input`.
fn decl_fn_pg_consume_input() -> Stmt {
    function("pg_consume_input")
        .param("connection", t_class("PgSql\\Connection"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_call("elephc_pg_async_state", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_int(0), e_int(0)]), BinOp::Gt, e_int(0))),
        ])
        .build()
}

/// Builds function `pg_connection_busy`.
fn decl_fn_pg_connection_busy() -> Stmt {
    function("pg_connection_busy")
        .param("connection", t_class("PgSql\\Connection"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_call("elephc_pg_async_state", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_int(1), e_int(0)]), BinOp::Gt, e_int(0))),
        ])
        .build()
}

/// Builds function `pg_cancel_query`.
fn decl_fn_pg_cancel_query() -> Stmt {
    function("pg_cancel_query")
        .param("connection", t_class("PgSql\\Connection"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_call("elephc_pg_async_state", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_int(3), e_int(0)]), BinOp::Gt, e_int(0))),
        ])
        .build()
}

/// Builds function `pg_flush`.
fn decl_fn_pg_flush() -> Stmt {
    function("pg_flush")
        .param("connection", t_class("PgSql\\Connection"))
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::Bool]))
        .body(vec![
            s_return(e_call("__elephc_pg_sent", vec![e_call("elephc_pg_async_state", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_int(2), e_int(0)])])),
        ])
        .build()
}

/// Builds function `pg_set_chunked_rows_size`.
fn decl_fn_pg_set_chunked_rows_size() -> Stmt {
    function("pg_set_chunked_rows_size")
        .param("connection", t_class("PgSql\\Connection"))
        .param("size", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_binop(e_var("size"), BinOp::Lt, e_int(1)), BinOp::Or, e_binop(e_var("size"), BinOp::Gt, e_int(2147483647))),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("pg_set_chunked_rows_size(): Argument #2 ($size) must be between 1 and 2147483647")])),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_call("elephc_pg_async_state", vec![e_method_call(e_var("connection"), "__elephc_handle", vec![]), e_int(5), e_var("size")]), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}

/// Builds class `__ElephcPgSocketStream`.
fn decl_class_elephcpgsocketstream() -> Stmt {
    class("__ElephcPgSocketStream")
        .final_()
        .untyped_prop("context", None)
        .private_prop("key", TypeExpr::Int, Some(e_int(0)))
        .private_prop("ticket", TypeExpr::Int, Some(e_int(0)))
        .private_static_prop("next", TypeExpr::Int, Some(e_int(0)))
        .private_static_prop("pending", TypeExpr::Str, Some(e_str("")))
        .private_static_prop("owners", t_array(), Some(e_array(vec![])))
        .private_static_prop("ids", t_array(), Some(e_array(vec![])))
        .method(
            method("open")
                .static_()
                .param("key", TypeExpr::Int)
                .returns(t_mixed())
                .body(vec![
                    s_self_static_prop_assign("next", e_binop(e_self_static_prop("next"), BinOp::Add, e_int(1))),
                    s_assign("ticket", e_self_static_prop("next")),
                    s_assign("path", e_binop(e_binop(e_binop(e_str("elephc-pg-socket://"), BinOp::Concat, e_var("key")), BinOp::Concat, e_str("/")), BinOp::Concat, e_var("ticket"))),
                    s_self_static_prop_assign("pending", e_var("path")),
                    s_try(vec![
                        s_assign("stream", e_call("fopen", vec![e_var("path"), e_str("r")])),
                    ], vec![
                    ], Some(vec![
                        s_self_static_prop_assign("pending", e_str("")),
                    ])),
                    s_if(
                        e_binop(e_var("stream"), BinOp::StrictEq, e_bool(false)),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("id", e_call("get_resource_id", vec![e_var("stream")])),
                    s_self_static_prop_array_assign("owners", e_var("id"), e_var("key")),
                    s_self_static_prop_array_assign("ids", e_var("ticket"), e_var("id")),
                    s_return(e_var("stream")),
                ]),
        )
        .method(
            method("descriptor")
                .static_()
                .param("id", TypeExpr::Int)
                .returns(TypeExpr::Int)
                .body(vec![
                    s_assign("key", e_null_coalesce(e_index(e_self_static_prop("owners"), e_var("id")), e_int(0))),
                    s_if(
                        e_binop(e_var("key"), BinOp::StrictEq, e_int(0)),
                        vec![
                            s_return(e_neg(e_int(1))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_call("elephc_pg_async_state", vec![e_var("key"), e_int(6), e_int(0)])),
                ]),
        )
        .method(
            method("stream_open")
                .param("path", TypeExpr::Str)
                .param("_mode", TypeExpr::Str)
                .param("_options", TypeExpr::Int)
                .param_by_ref("opened_path", Some(t_nullable(TypeExpr::Str)))
                .keep_unread_params()
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_binop(e_var("path"), BinOp::StrictNotEq, e_self_static_prop("pending")),
                        vec![
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("parts", e_call("explode", vec![e_str("/"), e_call("substr", vec![e_var("path"), e_int(19)])])),
                    s_prop_assign(e_this(), "key", e_cast(CastType::Int, e_index(e_var("parts"), e_int(0)))),
                    s_prop_assign(e_this(), "ticket", e_cast(CastType::Int, e_index(e_var("parts"), e_int(1)))),
                    s_return(e_binop(e_call("elephc_pg_async_state", vec![e_this_prop("key"), e_int(6), e_int(0)]), BinOp::GtEq, e_int(0))),
                ]),
        )
        .method(
            method("stream_close")
                .returns(TypeExpr::Void)
                .body(vec![
                    s_assign("id", e_null_coalesce(e_index(e_self_static_prop("ids"), e_this_prop("ticket")), e_int(0))),
                    s_expr(e_call("unset", vec![e_index(e_self_static_prop("ids"), e_this_prop("ticket"))])),
                    s_expr(e_call("unset", vec![e_index(e_self_static_prop("owners"), e_var("id"))])),
                ]),
        )
        .method(
            method("stream_cast")
                .param("_cast_as", TypeExpr::Int)
                .keep_unread_params()
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_call("elephc_pg_async_state", vec![e_this_prop("key"), e_int(6), e_int(0)])),
                ]),
        )
        .method(
            method("stream_eof")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_bool(true)),
                ]),
        )
        .method(
            method("stream_read")
                .param("_count", TypeExpr::Int)
                .keep_unread_params()
                .body(vec![
                    s_return(e_bool(false)),
                ]),
        )
        .method(
            method("stream_write")
                .param("_data", TypeExpr::Str)
                .keep_unread_params()
                .body(vec![
                    s_return(e_bool(false)),
                ]),
        )
        .method(
            method("stream_set_option")
                .param("option", TypeExpr::Int)
                .param("arg1", TypeExpr::Int)
                .param("_arg2", TypeExpr::Int)
                .keep_unread_params()
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_binop(e_var("option"), BinOp::StrictEq, e_const("STREAM_OPTION_BLOCKING")), BinOp::And, e_binop(e_call("elephc_pg_async_state", vec![e_this_prop("key"), e_int(7), e_cast(CastType::Int, e_var("arg1"))]), BinOp::StrictEq, e_int(1)))),
                ]),
        )
        .build()
}

/// Builds function `pg_socket`.
fn decl_fn_pg_socket() -> Stmt {
    function("pg_socket")
        .param("connection", t_class("PgSql\\Connection"))
        .returns(t_mixed())
        .body(vec![
            s_assign("key", e_method_call(e_var("connection"), "__elephc_handle", vec![])),
            s_if(
                e_binop(e_call("elephc_pg_async_state", vec![e_var("key"), e_int(6), e_int(0)]), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_not(e_call("in_array", vec![e_str("elephc-pg-socket"), e_call("stream_get_wrappers", vec![]), e_bool(true)])),
                vec![
                    s_expr(e_call("stream_wrapper_register", vec![e_str("elephc-pg-socket"), e_str("__ElephcPgSocketStream")])),
                ],
                vec![],
                None,
            ),
            s_return(e_static_call("__ElephcPgSocketStream", "open", vec![e_var("key")])),
        ])
        .build()
}

/// Builds function `__elephc_pg_descriptor`.
fn decl_fn_elephc_pg_descriptor() -> Stmt {
    function("__elephc_pg_descriptor")
        .param("stream", t_mixed())
        .param_default("socket_only", TypeExpr::Bool, e_bool(false))
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_binop(e_not(e_call("is_resource", vec![e_var("stream")])), BinOp::Or, e_binop(e_call("get_resource_type", vec![e_var("stream")]), BinOp::StrictNotEq, e_str("stream"))),
                vec![
                    s_return(e_neg(e_int(1))),
                ],
                vec![],
                None,
            ),
            s_assign("box", e_call("__elephc_zval_pack", vec![e_var("stream")])),
            s_assign("fd", e_call("elephc_pg_descriptor", vec![e_var("box"), e_cast(CastType::Int, e_var("socket_only"))])),
            s_expr(e_call("__elephc_zval_free", vec![e_var("box")])),
            s_return(e_var("fd")),
        ])
        .build()
}

/// Builds function `pg_socket_poll`.
fn decl_fn_pg_socket_poll() -> Stmt {
    function("pg_socket_poll")
        .param("socket", t_mixed())
        .param("read", TypeExpr::Int)
        .param("write", TypeExpr::Int)
        .param_default("timeout", TypeExpr::Int, e_neg(e_int(1)))
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("fd", e_call("__elephc_pg_descriptor", vec![e_var("socket"), e_bool(true)])),
            s_if(
                e_binop(e_binop(e_var("fd"), BinOp::Lt, e_int(0)), BinOp::And, e_call("is_resource", vec![e_var("socket")])),
                vec![
                    s_assign("fd", e_static_call("__ElephcPgSocketStream", "descriptor", vec![e_call("get_resource_id", vec![e_var("socket")])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("fd"), BinOp::Lt, e_int(0)),
                vec![
                    s_throw(e_new("TypeError", vec![e_str("pg_socket_poll(): Argument #1 ($socket) invalid resource socket")])),
                ],
                vec![],
                None,
            ),
            s_return(e_call("elephc_pg_poll", vec![e_var("fd"), e_var("read"), e_var("write"), e_var("timeout")])),
        ])
        .build()
}

/// Builds function `pg_trace`.
fn decl_fn_pg_trace() -> Stmt {
    function("pg_trace")
        .param("filename", TypeExpr::Str)
        .param_default("mode", TypeExpr::Str, e_str("w"))
        .param_default("connection", t_nullable(t_class("PgSql\\Connection")), e_null())
        .param_default("trace_mode", TypeExpr::Int, e_int(0))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("conn", e_call("__elephc_pg_link", vec![e_var("connection"), e_function_name()])),
            s_if(
                e_binop(e_binop(e_var("trace_mode"), BinOp::Gt, e_int(0)), BinOp::And, e_not(e_binop(e_var("trace_mode"), BinOp::BitAnd, e_int(3)))),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("pg_trace(): Argument #4 ($trace_mode) must be PGSQL_TRACE_SUPPRESS_TIMESTAMPS and/or PGSQL_TRACE_REGRESS_MODE")])),
                ],
                vec![],
                None,
            ),
            s_assign("stream", e_call("fopen", vec![e_var("filename"), e_var("mode")])),
            s_if(
                e_binop(e_var("stream"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("fd", e_call("__elephc_pg_descriptor", vec![e_var("stream")])),
            s_assign("success", e_binop(e_binop(e_var("fd"), BinOp::GtEq, e_int(0)), BinOp::And, e_binop(e_call("elephc_pg_trace", vec![e_method_call(e_var("conn"), "__elephc_handle", vec![]), e_var("fd"), e_var("trace_mode"), e_var("mode")]), BinOp::StrictEq, e_int(1)))),
            s_expr(e_call("fclose", vec![e_var("stream")])),
            s_return(e_var("success")),
        ])
        .build()
}

/// Builds function `pg_untrace`.
fn decl_fn_pg_untrace() -> Stmt {
    function("pg_untrace")
        .param_default("connection", t_nullable(t_class("PgSql\\Connection")), e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("conn", e_call("__elephc_pg_link", vec![e_var("connection"), e_function_name()])),
            s_expr(e_call("elephc_pg_trace", vec![e_method_call(e_var("conn"), "__elephc_handle", vec![]), e_neg(e_int(1)), e_int(0), e_str("")])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Builds these declarations in the order of the reference.
pub(super) fn declarations() -> Program {
    prelude_declarations(SourceMode::Internal, || {
        vec![
            decl_fn_elephc_pg_sent(),
            decl_fn_pg_send_query(),
            decl_fn_pg_send_query_params(),
            decl_fn_pg_send_prepare(),
            decl_fn_pg_send_execute(),
            decl_fn_pg_get_result(),
            decl_fn_pg_get_notify(),
            decl_fn_pg_get_pid(),
            decl_fn_pg_consume_input(),
            decl_fn_pg_connection_busy(),
            decl_fn_pg_cancel_query(),
            decl_fn_pg_flush(),
            decl_fn_pg_set_chunked_rows_size(),
            decl_class_elephcpgsocketstream(),
            decl_fn_pg_socket(),
            decl_fn_elephc_pg_descriptor(),
            decl_fn_pg_socket_poll(),
            decl_fn_pg_trace(),
            decl_fn_pg_untrace(),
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
            include_str!("../../tests/fixtures/preludes/pgsql_advanced_async.php"),
            SourceMode::Internal,
        );
    }
}
