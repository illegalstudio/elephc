//! Purpose:
//! Internal helpers of the ftp prelude: the bridge output buffer, queued warnings,
//! argument validation, local file opening, listings, and opening and closing a
//! connection.
//!
//! Called from:
//! - The functions built in `crate::ftp_prelude::build::{functions, transfers,
//!   transfer_functions}`; the helpers reach them as ordinary PHP function calls in the
//!   built AST.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::ftp_prelude::fragments`; the oracle
//!   test compares both node by node.
//! - Local variables are `$_`-prefixed so function locals cannot collide with user
//!   globals in the checker's name-keyed analyses. Parameter names stay as written.
//! - The bridge output buffer is shared by every call on the thread, so a helper copies
//!   it before it drains the warning queue.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Builds `__elephc_ftp_out`.
///
/// Copies $length bytes of the bridge's thread-local output buffer into a PHP string.
/// A negative length is a failed bridge call and reads as the empty string.
pub(super) fn decl_fn_elephc_ftp_out() -> Stmt {
    function("__elephc_ftp_out")
        .param("length", TypeExpr::Int)
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_binop(e_var("length"), BinOp::LtEq, e_int(0)),
                vec![
                    s_return(e_str("")),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_ptr_read_string", vec![e_call("elephc_ftp_out_ptr", vec![]), e_var("length")])),
        ])
        .build()
}

/// Builds `__elephc_ftp_warnings`.
///
/// Raises every warning the bridge queued, the ones php-src raises inside ftp.c,
/// under the PHP function the program called.
pub(super) fn decl_fn_elephc_ftp_warnings() -> Stmt {
    function("__elephc_ftp_warnings")
        .param("function", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("_length", e_call("elephc_ftp_warning_next", vec![])),
            s_while(e_binop(e_var("_length"), BinOp::GtEq, e_int(0)), vec![
                s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): ")), BinOp::Concat, e_call("__elephc_ftp_out", vec![e_var("_length")]))])),
                s_assign("_length", e_call("elephc_ftp_warning_next", vec![])),
            ]),
        ])
        .build()
}

/// Builds `__elephc_ftp_reply_warning`.
///
/// php-src's `if (*ftp->inbuf) php_error_docref(NULL, E_WARNING, "%s", ftp->inbuf)`:
/// the server's last reply text becomes the warning of a failed call.
pub(super) fn decl_fn_elephc_ftp_reply_warning() -> Stmt {
    function("__elephc_ftp_reply_warning")
        .param("handle", TypeExpr::Int)
        .param("function", TypeExpr::Str)
        .param_default("during_exception", TypeExpr::Bool, e_bool(false))
        .param_default("warn_on_empty", TypeExpr::Bool, e_bool(false))
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("_length", e_call("elephc_ftp_response", vec![e_var("handle")])),
            s_if(
                e_binop(
                    e_binop(e_binop(e_var("_length"), BinOp::Gt, e_int(0)), BinOp::Or, e_var("warn_on_empty")),
                    BinOp::And,
                    e_binop(
                        e_not(e_var("during_exception")),
                        BinOp::Or,
                        e_binop(e_call("elephc_runtime_has_warning_handler", vec![]), BinOp::StrictEq, e_int(0)),
                    ),
                ),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): ")), BinOp::Concat, e_call("__elephc_ftp_out", vec![e_var("_length")]))])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Closes a local stream, optionally removes a failed download, and reports the reply.
pub(super) fn decl_fn_elephc_ftp_finish_local_transfer() -> Stmt {
    function("__elephc_ftp_finish_local_transfer")
        .param("stream", t_mixed())
        .param("handle", TypeExpr::Int)
        .param("function", TypeExpr::Str)
        .param("warn", TypeExpr::Bool)
        .param("remove_path", t_nullable(TypeExpr::Str))
        .param("warn_on_empty", TypeExpr::Bool)
        .returns(TypeExpr::Void)
        .body(vec![
            s_try(
                vec![s_try(
                    vec![s_if(
                        e_call("is_resource", vec![e_var("stream")]),
                        vec![s_expr(e_call("fclose", vec![e_var("stream")]))],
                        vec![],
                        None,
                    )],
                    vec![],
                    Some(vec![s_if(
                        e_binop(e_var("remove_path"), BinOp::StrictNotEq, e_null()),
                        vec![s_expr(e_call("elephc_ftp_unlink", vec![e_var("remove_path"), e_call("strlen", vec![e_var("remove_path")])]))],
                        vec![],
                        None,
                    )]),
                )],
                vec![(vec!["\\Throwable"], Some("_close_error"), vec![
                    s_if(
                        e_var("warn"),
                        vec![s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("handle"), e_var("function"), e_bool(true), e_var("warn_on_empty")]))],
                        vec![],
                        None,
                    ),
                    s_throw(e_var("_close_error")),
                ])],
                None,
            ),
            s_if(
                e_var("warn"),
                vec![s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("handle"), e_var("function"), e_bool(false), e_var("warn_on_empty")]))],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Builds `__elephc_ftp_result`.
///
/// Finishes a command whose bridge status is 1 on success: replays queued warnings,
/// and on failure raises the reply text.
pub(super) fn decl_fn_elephc_ftp_result() -> Stmt {
    function("__elephc_ftp_result")
        .param("handle", TypeExpr::Int)
        .param("function", TypeExpr::Str)
        .param("status", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_if(
                e_binop(e_var("status"), BinOp::StrictEq, e_int(1)),
                vec![
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("handle"), e_var("function")])),
            s_return(e_bool(false)),
        ])
        .build()
}

/// Builds `__elephc_ftp_string_result`.
///
/// Finishes a command that left a string of $length bytes in the output buffer, or
/// returned a negative length on failure.
pub(super) fn decl_fn_elephc_ftp_string_result() -> Stmt {
    function("__elephc_ftp_string_result")
        .param("handle", TypeExpr::Int)
        .param("function", TypeExpr::Str)
        .param("length", TypeExpr::Int)
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_assign("_value", e_call("__elephc_ftp_out", vec![e_var("length")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_if(
                e_binop(e_var("length"), BinOp::Lt, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("handle"), e_var("function")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_value")),
        ])
        .build()
}

/// Builds `__elephc_ftp_type_name`.
///
/// Spells a value the way zend_zval_value_name() does in an argument TypeError.
/// PHP 8.3 started naming the two boolean values instead of their type.
pub(super) fn decl_fn_elephc_ftp_type_name() -> Stmt {
    function("__elephc_ftp_type_name")
        .param("value", t_mixed())
        .returns(TypeExpr::Str)
        .body(vec![
            s_if(
                e_call("is_null", vec![e_var("value")]),
                vec![
                    s_return(e_str("null")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_bool", vec![e_var("value")]),
                vec![
                    s_if(
                        e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80300)),
                        vec![
                            s_return(e_ternary(e_var("value"), e_str("true"), e_str("false"))),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_str("bool")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_int", vec![e_var("value")]),
                vec![
                    s_return(e_str("int")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_float", vec![e_var("value")]),
                vec![
                    s_return(e_str("float")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_string", vec![e_var("value")]),
                vec![
                    s_return(e_str("string")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_array", vec![e_var("value")]),
                vec![
                    s_return(e_str("array")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_object", vec![e_var("value")]),
                vec![
                    s_return(e_call("get_class", vec![e_var("value")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_resource", vec![e_var("value")]),
                vec![
                    s_return(e_str("resource")),
                ],
                vec![],
                None,
            ),
            s_return(e_call("gettype", vec![e_var("value")])),
        ])
        .build()
}

/// Builds `__elephc_ftp_connection`.
///
/// Checks the $ftp argument: php-src's "O" parameter of class FTP\Connection.
pub(super) fn decl_fn_elephc_ftp_connection() -> Stmt {
    function("__elephc_ftp_connection")
        .param("ftp", t_mixed())
        .param("function", TypeExpr::Str)
        .returns(t_class("\\FTP\\Connection"))
        .body(vec![
            s_if(
                e_not(e_instance_of(e_var("ftp"), "\\FTP\\Connection")),
                vec![
                    s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #1 ($ftp) must be of type FTP\\Connection, ")), BinOp::Concat, e_call("__elephc_ftp_type_name", vec![e_var("ftp")])), BinOp::Concat, e_str(" given"))])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("ftp")),
        ])
        .build()
}

/// Builds `__elephc_ftp_live_session`.
///
/// php-src's GET_FTPBUF: the session of an open connection.
pub(super) fn decl_fn_elephc_ftp_live_session() -> Stmt {
    function("__elephc_ftp_live_session")
        .param("ftp", t_mixed())
        .param("function", TypeExpr::Str)
        .returns(t_class("\\__elephc_ftp_session"))
        .body(vec![
            s_assign("_connection", e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_var("function")])),
            s_assign("_session", e_prop(e_var("_connection"), "__elephc_session")),
            s_if(
                e_binop(e_prop(e_var("_session"), "handle"), BinOp::StrictEq, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("FTP\\Connection is already closed")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_session")),
        ])
        .build()
}

/// Builds `__elephc_ftp_handle`.
///
/// php-src's GET_FTPBUF, for the functions that only need the bridge handle.
pub(super) fn decl_fn_elephc_ftp_handle() -> Stmt {
    function("__elephc_ftp_handle")
        .param("ftp", t_mixed())
        .param("function", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_prop(e_call("__elephc_ftp_live_session", vec![e_var("ftp"), e_var("function")]), "handle")),
        ])
        .build()
}

/// Builds `__elephc_ftp_path`.
///
/// php-src's "p" parameter: a path must not contain a NUL byte.
pub(super) fn decl_fn_elephc_ftp_path() -> Stmt {
    function("__elephc_ftp_path")
        .param("value", TypeExpr::Str)
        .param("function", TypeExpr::Str)
        .param("argument", TypeExpr::Int)
        .param("name", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_binop(e_call("strpos", vec![e_var("value"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false)),
                vec![
                    s_throw(e_new("ValueError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_var("argument")), BinOp::Concat, e_str(" ($")), BinOp::Concat, e_var("name")), BinOp::Concat, e_str(") must not contain any null bytes"))])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Builds `__elephc_ftp_mode`.
///
/// php-src's XTYPE: the transfer mode is always reported as argument 4.
pub(super) fn decl_fn_elephc_ftp_mode() -> Stmt {
    function("__elephc_ftp_mode")
        .param("mode", TypeExpr::Int)
        .param("function", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_binop(e_binop(e_var("mode"), BinOp::StrictNotEq, e_const("FTP_ASCII")), BinOp::And, e_binop(e_var("mode"), BinOp::StrictNotEq, e_const("FTP_BINARY"))),
                vec![
                    s_throw(e_new("ValueError", vec![e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #4 ($mode) must be either FTP_ASCII or FTP_BINARY"))])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Builds `__elephc_ftp_stream`.
///
/// php-src's PHP_Z_PARAM_STREAM: the argument must be an open stream resource.
pub(super) fn decl_fn_elephc_ftp_stream() -> Stmt {
    function("__elephc_ftp_stream")
        .param("stream", t_mixed())
        .param("function", TypeExpr::Str)
        .param("argument", TypeExpr::Int)
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_not(e_call("is_resource", vec![e_var("stream")])),
                vec![
                    s_throw(e_new("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_var("argument")), BinOp::Concat, e_str(" ($stream) must be of type resource, ")), BinOp::Concat, e_call("__elephc_ftp_type_name", vec![e_var("stream")])), BinOp::Concat, e_str(" given"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_call("get_resource_type", vec![e_var("stream")]), BinOp::StrictNotEq, e_str("stream")),
                vec![
                    s_throw(e_new("TypeError", vec![e_binop(e_var("function"), BinOp::Concat, e_str("(): supplied resource is not a valid stream resource"))])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Builds `__elephc_ftp_open_local`.
///
/// php-src's php_stream_open_wrapper(..., REPORT_ERRORS): opens a local file through
/// the stream wrappers and reports a failure under the ftp function's own name.
/// User wrappers run under the application's error handler. For plain paths, the
/// bridge supplies the C library's reason. PHP 8.6 stopped naming the path.
pub(super) fn decl_fn_elephc_ftp_open_local() -> Stmt {
    function("__elephc_ftp_open_local")
        .param("path", TypeExpr::Str)
        .param("mode", TypeExpr::Str)
        .param("function", TypeExpr::Str)
        .returns(t_mixed())
        .body(vec![
            s_assign("_update", e_binop(e_binop(e_var("mode"), BinOp::StrictEq, e_str("rb+")), BinOp::Or, e_binop(e_var("mode"), BinOp::StrictEq, e_str("rt+")))),
            s_if(
                e_binop(e_call("elephc_stream_path_has_user_wrapper", vec![e_var("path"), e_call("strlen", vec![e_var("path")])]), BinOp::StrictEq, e_int(1)),
                vec![
                    s_assign("_stream", e_call("fopen", vec![e_var("path"), e_var("mode")])),
                ],
                vec![],
                Some(vec![
                s_assign("_native_mode", e_ternary(e_var("_update"), e_str("r+b"), e_var("mode"))),
                s_assign("_stream", e_error_suppress(e_call("fopen", vec![e_var("path"), e_var("_native_mode")]))),
            ]),
            ),
            s_if(
                e_call("is_resource", vec![e_var("_stream")]),
                vec![
                    s_return(e_var("_stream")),
                ],
                vec![],
                None,
            ),
            s_assign("_reason", e_str("operation failed")),
            s_if(
                e_binop(e_call("strpos", vec![e_var("path"), e_str("://")]), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_assign("_probe_mode", e_ternary(e_var("_update"), e_int(2), e_ternary(e_binop(e_binop(e_var("mode"), BinOp::StrictEq, e_str("rb")), BinOp::Or, e_binop(e_var("mode"), BinOp::StrictEq, e_str("rt"))), e_int(0), e_int(1)))),
                    s_assign("_length", e_call("elephc_ftp_open_error", vec![e_var("path"), e_call("strlen", vec![e_var("path")]), e_var("_probe_mode")])),
                    s_if(
                        e_binop(e_var("_length"), BinOp::GtEq, e_int(0)),
                        vec![
                            s_assign("_reason", e_call("__elephc_ftp_out", vec![e_var("_length")])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_assign("_origin", e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(")), BinOp::Concat, e_var("path")), BinOp::Concat, e_str(")"))),
            s_if(
                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80600)),
                vec![
                    s_assign("_origin", e_binop(e_var("function"), BinOp::Concat, e_str("()"))),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_var("_origin"), BinOp::Concat, e_str(": Failed to open stream: ")), BinOp::Concat, e_var("_reason"))])),
            s_return(e_bool(false)),
        ])
        .build()
}

/// Builds `__elephc_ftp_lines`.
///
/// Collects the $count lines the bridge left in its list buffer.
pub(super) fn decl_fn_elephc_ftp_lines() -> Stmt {
    function("__elephc_ftp_lines")
        .param("count", TypeExpr::Int)
        .returns(t_array())
        .body(vec![
            s_assign("_lines", e_array(vec![])),
            s_for(Some(s_assign("_index", e_int(0))), Some(e_binop(e_var("_index"), BinOp::Lt, e_var("count"))), Some(s_expr(e_post_inc("_index"))), vec![
                s_array_push("_lines", e_call("__elephc_ftp_out", vec![e_call("elephc_ftp_list_item", vec![e_var("_index")])])),
            ]),
            s_return(e_var("_lines")),
        ])
        .build()
}

/// Builds `__elephc_ftp_mlsd_line`.
///
/// php-src's ftp_mlsd_parse_line(): one MLSD line as facts keyed by name, with the
/// pathname under "name". A malformed line warns and is skipped (false).
pub(super) fn decl_fn_elephc_ftp_mlsd_line() -> Stmt {
    function("__elephc_ftp_mlsd_line")
        .param("line", TypeExpr::Str)
        .returns(t_union(vec![t_array(), TypeExpr::False]))
        .body(vec![
            s_assign("_space", e_call("strpos", vec![e_var("line"), e_str(" ")])),
            s_if(
                e_binop(e_var("_space"), BinOp::StrictEq, e_bool(false)),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_str("ftp_mlsd(): Missing pathname in MLSD response")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_entry", e_array_assoc(vec![(e_str("name"), e_call("substr", vec![e_var("line"), e_binop(e_var("_space"), BinOp::Add, e_int(1))]))])),
            s_assign("_position", e_int(0)),
            s_while(e_binop(e_var("_position"), BinOp::Lt, e_var("_space")), vec![
                s_assign("_semicolon", e_call("strpos", vec![e_var("line"), e_str(";"), e_var("_position")])),
                s_if(
                    e_binop(e_binop(e_var("_semicolon"), BinOp::StrictEq, e_bool(false)), BinOp::Or, e_binop(e_var("_semicolon"), BinOp::GtEq, e_var("_space"))),
                    vec![
                        s_expr(e_call("__elephc_builtin_warning", vec![e_str("ftp_mlsd(): Malformed fact in MLSD response")])),
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_assign("_fact", e_call("substr", vec![e_var("line"), e_var("_position"), e_binop(e_var("_semicolon"), BinOp::Sub, e_var("_position"))])),
                s_assign("_equals", e_call("strpos", vec![e_var("_fact"), e_str("=")])),
                s_if(
                    e_binop(e_var("_equals"), BinOp::StrictEq, e_bool(false)),
                    vec![
                        s_expr(e_call("__elephc_builtin_warning", vec![e_str("ftp_mlsd(): Malformed fact in MLSD response")])),
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_array_assign("_entry", e_call("substr", vec![e_var("_fact"), e_int(0), e_var("_equals")]), e_call("substr", vec![e_var("_fact"), e_binop(e_var("_equals"), BinOp::Add, e_int(1))])),
                s_assign("_position", e_binop(e_var("_semicolon"), BinOp::Add, e_int(1))),
            ]),
            s_return(e_var("_entry")),
        ])
        .build()
}

/// Builds `__elephc_ftp_open`.
///
/// Opens a control connection for ftp_connect() ($ssl 0) or ftp_ssl_connect() ($ssl 1).
pub(super) fn decl_fn_elephc_ftp_open() -> Stmt {
    function("__elephc_ftp_open")
        .param("function", TypeExpr::Str)
        .param("hostname", TypeExpr::Str)
        .param("port", TypeExpr::Int)
        .param("timeout", TypeExpr::Int)
        .param("ssl", TypeExpr::Int)
        .returns(t_mixed())
        .body(vec![
            s_if(
                e_binop(e_var("timeout"), BinOp::LtEq, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #3 ($timeout) must be greater than 0"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(
                    e_binop(e_var("timeout"), BinOp::GtEq, e_int(18446744073709)),
                    BinOp::And,
                    e_binop(
                        e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)),
                        BinOp::Or,
                        e_binop(
                            e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80300)),
                            BinOp::And,
                            e_binop(e_var("ssl"), BinOp::StrictEq, e_int(0)),
                        ),
                    ),
                ),
                vec![
                    s_throw(e_new("ValueError", vec![e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #3 ($timeout) must be less than 18446744073709"))])),
                ],
                vec![],
                None,
            ),
            s_assign("_handle", e_call("elephc_ftp_connect", vec![e_var("hostname"), e_call("strlen", vec![e_var("hostname")]), e_var("port"), e_var("timeout"), e_var("ssl"), e_const("PHP_VERSION_ID")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_if(
                e_binop(e_var("_handle"), BinOp::StrictEq, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_static_call("\\FTP\\Connection", "__elephc_create", vec![e_var("_handle")])),
        ])
        .build()
}

/// Builds `__elephc_ftp_shutdown`.
///
/// Closes a connection for ftp_close() and its alias ftp_quit().
pub(super) fn decl_fn_elephc_ftp_shutdown() -> Stmt {
    function("__elephc_ftp_shutdown")
        .param("ftp", t_mixed())
        .param("function", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_connection", e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_var("function")])),
            s_assign("_session", e_prop(e_var("_connection"), "__elephc_session")),
            s_assign("_handle", e_prop(e_var("_session"), "handle")),
            s_if(
                e_binop(e_var("_handle"), BinOp::StrictEq, e_int(0)),
                vec![
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(
                    e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80400)),
                    BinOp::And,
                    e_binop(e_call("elephc_ftp_state", vec![e_var("_handle"), e_int(0)]), BinOp::StrictEq, e_int(1)),
                ),
                vec![
                    s_throw(e_new("Error", vec![e_str("Cannot close FTP\\Connection while a transfer is in progress")])),
                ],
                vec![],
                None,
            ),
            s_assign("_status", e_call("elephc_ftp_quit", vec![e_var("_handle")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_expr(e_method_call(e_var("_session"), "release", vec![])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_return(e_binop(e_var("_status"), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}
