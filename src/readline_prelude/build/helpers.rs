//! Purpose:
//! Internal helpers of the readline prelude: the bridge output buffer, the slots that
//! keep the registered callables and a pending completion exception, callable
//! validation, and the completion round trip.
//!
//! Called from:
//! - The functions built in `crate::readline_prelude::build::functions`; the helpers
//!   reach them as ordinary PHP function calls in the built AST.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::readline_prelude::fragments`; the
//!   oracle test compares both node by node.
//! - Local variables are `$_`-prefixed so function locals cannot collide with user
//!   globals in the checker's name-keyed analyses. Parameter names stay as written.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Builds `__elephc_readline_out`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_readline_out() -> Stmt {
    function("__elephc_readline_out")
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
            s_return(e_call("__elephc_ptr_read_string", vec![e_call("elephc_readline_out_ptr", vec![]), e_var("length")])),
        ])
        .build()
}

/// Builds `__elephc_readline_completer`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_readline_completer() -> Stmt {
    function("__elephc_readline_completer")
        .param_default("store", TypeExpr::Bool, e_bool(false))
        .param_default("callback", t_mixed(), e_null())
        .returns(t_mixed())
        .body(vec![
            s_static("completer", e_null()),
            s_if(
                e_var("store"),
                vec![
                    s_assign("completer", e_var("callback")),
                ],
                vec![],
                None,
            ),
            s_return(e_var("completer")),
        ])
        .build()
}

/// Builds `__elephc_readline_handler`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_readline_handler() -> Stmt {
    function("__elephc_readline_handler")
        .param_default("store", TypeExpr::Bool, e_bool(false))
        .param_default("callback", t_mixed(), e_null())
        .returns(t_mixed())
        .body(vec![
            s_static("handler", e_null()),
            s_if(
                e_var("store"),
                vec![
                    s_assign("handler", e_var("callback")),
                ],
                vec![],
                None,
            ),
            s_return(e_var("handler")),
        ])
        .build()
}

/// Builds `__elephc_readline_pending`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_readline_pending() -> Stmt {
    function("__elephc_readline_pending")
        .param_default("store", TypeExpr::Bool, e_bool(false))
        .param_default("error", t_mixed(), e_null())
        .returns(t_mixed())
        .body(vec![
            s_static("pending", e_null()),
            s_if(
                e_var("store"),
                vec![
                    s_assign("pending", e_var("error")),
                ],
                vec![],
                None,
            ),
            s_return(e_var("pending")),
        ])
        .build()
}

/// Builds `__elephc_readline_rethrow`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_readline_rethrow() -> Stmt {
    function("__elephc_readline_rethrow")
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("_error", e_call("__elephc_readline_pending", vec![])),
            s_if(
                e_instance_of(e_var("_error"), "\\Throwable"),
                vec![
                    s_expr(e_call("__elephc_readline_pending", vec![e_bool(true), e_null()])),
                    s_throw(e_var("_error")),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// Builds `__elephc_readline_check_callable`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_readline_check_callable() -> Stmt {
    function("__elephc_readline_check_callable")
        .param("callback", t_mixed())
        .param("function", TypeExpr::Str)
        .param("position", TypeExpr::Int)
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_call("is_callable", vec![e_var("callback")]),
                vec![
                    s_return_void(),
                ],
                vec![],
                None,
            ),
            s_assign("_prefix", e_binop(e_binop(e_binop(e_var("function"), BinOp::Concat, e_str("(): Argument #")), BinOp::Concat, e_var("position")), BinOp::Concat, e_str(" ($callback) must be a valid callback, "))),
            s_if(
                e_call("is_string", vec![e_var("callback")]),
                vec![
                    s_assign("_split", e_call("strpos", vec![e_var("callback"), e_str("::")])),
                    s_if(
                        e_binop(e_var("_split"), BinOp::StrictNotEq, e_bool(false)),
                        vec![
                            s_assign("_class", e_call("substr", vec![e_var("callback"), e_int(0), e_var("_split")])),
                            s_if(
                                e_not(e_call("is_a", vec![e_var("_class"), e_var("_class"), e_bool(true)])),
                                vec![
                                    s_throw(e_new_fq("TypeError", vec![e_binop(e_binop(e_binop(e_var("_prefix"), BinOp::Concat, e_str("class \"")), BinOp::Concat, e_var("_class")), BinOp::Concat, e_str("\" not found"))])),
                                ],
                                vec![],
                                None,
                            ),
                            s_throw(e_new_fq("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_var("_prefix"), BinOp::Concat, e_str("class ")), BinOp::Concat, e_var("_class")), BinOp::Concat, e_str(" does not have a method \"")), BinOp::Concat, e_call("substr", vec![e_var("callback"), e_binop(e_var("_split"), BinOp::Add, e_int(2))])), BinOp::Concat, e_str("\""))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_throw(e_new_fq("TypeError", vec![e_binop(e_binop(e_binop(e_var("_prefix"), BinOp::Concat, e_str("function \"")), BinOp::Concat, e_var("callback")), BinOp::Concat, e_str("\" not found or invalid function name"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_not(e_call("is_array", vec![e_var("callback")])),
                vec![
                    s_throw(e_new_fq("TypeError", vec![e_binop(e_var("_prefix"), BinOp::Concat, e_str("no array or string given"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_call("count", vec![e_var("callback")]), BinOp::StrictNotEq, e_int(2)),
                vec![
                    s_throw(e_new_fq("TypeError", vec![e_binop(e_var("_prefix"), BinOp::Concat, e_str("array callback must have exactly two members"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_not(e_call("array_key_exists", vec![e_int(0), e_var("callback")])), BinOp::Or, e_not(e_call("array_key_exists", vec![e_int(1), e_var("callback")]))),
                vec![
                    s_throw(e_new_fq("TypeError", vec![e_binop(e_var("_prefix"), BinOp::Concat, e_str("no array or string given"))])),
                ],
                vec![],
                None,
            ),
            s_assign("_target", e_index(e_var("callback"), e_int(0))),
            s_assign("_method", e_index(e_var("callback"), e_int(1))),
            s_if(
                e_not(e_call("is_string", vec![e_var("_method")])),
                vec![
                    s_throw(e_new_fq("TypeError", vec![e_binop(e_var("_prefix"), BinOp::Concat, e_str("second array member is not a valid method"))])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("is_object", vec![e_var("_target")]),
                vec![
                    s_assign("_class", e_call("get_class", vec![e_var("_target")])),
                ],
                vec![
                (e_call("is_string", vec![e_var("_target")]), vec![
                    s_if(
                        e_not(e_call("is_a", vec![e_var("_target"), e_var("_target"), e_bool(true)])),
                        vec![
                            s_throw(e_new_fq("TypeError", vec![e_binop(e_binop(e_binop(e_var("_prefix"), BinOp::Concat, e_str("class \"")), BinOp::Concat, e_var("_target")), BinOp::Concat, e_str("\" not found"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("_class", e_var("_target")),
                ]),
            ],
                Some(vec![
                s_throw(e_new_fq("TypeError", vec![e_binop(e_var("_prefix"), BinOp::Concat, e_str("first array member is not a valid class name or object"))])),
            ]),
            ),
            s_throw(e_new_fq("TypeError", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_var("_prefix"), BinOp::Concat, e_str("class ")), BinOp::Concat, e_var("_class")), BinOp::Concat, e_str(" does not have a method \"")), BinOp::Concat, e_var("_method")), BinOp::Concat, e_str("\""))])),
        ])
        .build()
}

/// Builds `__elephc_readline_complete`, transcribed from the PHP form.
pub(super) fn decl_fn_elephc_readline_complete() -> Stmt {
    function("__elephc_readline_complete")
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_binop(e_call("__elephc_readline_pending", vec![]), BinOp::StrictNotEq, e_null()),
                vec![
                    s_return(e_call("elephc_readline_completion_finish", vec![e_int(0)])),
                ],
                vec![],
                None,
            ),
            s_assign("_callback", e_call("__elephc_readline_completer", vec![])),
            s_assign("_word", e_call("__elephc_readline_out", vec![e_call("elephc_readline_completion_word", vec![])])),
            s_assign("_start", e_call("elephc_readline_completion_start", vec![])),
            s_assign("_end", e_call("elephc_readline_completion_end", vec![])),
            s_try(vec![
                s_assign("_matches", e_call("call_user_func", vec![e_var("_callback"), e_var("_word"), e_var("_start"), e_var("_end")])),
                s_if(
                    e_not(e_call("is_array", vec![e_var("_matches")])),
                    vec![
                        s_return(e_call("elephc_readline_completion_finish", vec![e_int(0)])),
                    ],
                    vec![],
                    None,
                ),
                s_foreach(e_var("_matches"), None, "_match", vec![
                    s_assign("_text", e_cast(CastType::String, e_var("_match"))),
                    s_expr(e_call("elephc_readline_completion_add", vec![e_var("_text"), e_call("strlen", vec![e_var("_text")])])),
                ]),
            ], vec![
                (vec!["\\Throwable"], Some("_error"), vec![
                    s_expr(e_call("__elephc_readline_pending", vec![e_bool(true), e_var("_error")])),
                    s_return(e_call("elephc_readline_completion_finish", vec![e_int(0)])),
                ]),
            ], None),
            s_return(e_call("elephc_readline_completion_finish", vec![e_int(1)])),
        ])
        .build()
}
