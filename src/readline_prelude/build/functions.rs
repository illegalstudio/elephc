//! Purpose:
//! The 13 PHP-visible `readline*` functions of the readline prelude.
//!
//! Called from:
//! - `crate::readline_prelude::build::readline_declarations`.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::readline_prelude::fragments`; the
//!   oracle test compares both node by node.
//! - Each function mirrors its `PHP_FUNCTION` in php-src's `ext/readline/readline.c`
//!   for a GNU Readline build, over the bridge events: 1 is a finished line, 2 the end
//!   of input and 3 a completion request.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Builds `readline`, transcribed from the PHP form.
pub(super) fn decl_fn_readline() -> Stmt {
    function("readline")
        .param_default("prompt", t_nullable(TypeExpr::Str), e_null())
        .returns(t_union(vec![TypeExpr::Str, TypeExpr::False]))
        .body(vec![
            s_assign("_prompt", e_null_coalesce(e_var("prompt"), e_str(""))),
            s_expr(e_call("elephc_readline_begin", vec![e_var("_prompt"), e_call("strlen", vec![e_var("_prompt")])])),
            s_assign("_event", e_call("elephc_readline_step", vec![])),
            s_while(e_binop(e_binop(e_var("_event"), BinOp::StrictNotEq, e_int(1)), BinOp::And, e_binop(e_var("_event"), BinOp::StrictNotEq, e_int(2))), vec![
                s_if(
                    e_binop(e_var("_event"), BinOp::StrictEq, e_int(3)),
                    vec![
                        s_assign("_event", e_call("__elephc_readline_complete", vec![])),
                    ],
                    vec![],
                    Some(vec![
                    s_assign("_event", e_call("elephc_readline_step", vec![])),
                ]),
                ),
            ]),
            s_expr(e_call("__elephc_readline_rethrow", vec![])),
            s_if(
                e_binop(e_var("_event"), BinOp::StrictEq, e_int(2)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_call("__elephc_readline_out", vec![e_call("elephc_readline_line", vec![])])),
        ])
        .build()
}

/// Builds `readline_info`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_info() -> Stmt {
    function("readline_info")
        .param_default("var_name", t_nullable(TypeExpr::Str), e_null())
        .param_untyped_default("value", e_null())
        .returns(t_mixed())
        .body(vec![
            s_if(
                e_binop(e_var("var_name"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_array_assoc(vec![(e_str("line_buffer"), e_call("__elephc_readline_out", vec![e_call("elephc_readline_info_string", vec![e_int(0)])])), (e_str("point"), e_call("elephc_readline_info_int", vec![e_int(1)])), (e_str("end"), e_call("elephc_readline_info_int", vec![e_int(2)])), (e_str("mark"), e_call("elephc_readline_info_int", vec![e_int(3)])), (e_str("done"), e_call("elephc_readline_info_int", vec![e_int(4)])), (e_str("pending_input"), e_call("elephc_readline_info_int", vec![e_int(5)])), (e_str("prompt"), e_call("__elephc_readline_out", vec![e_call("elephc_readline_info_string", vec![e_int(6)])])), (e_str("terminal_name"), e_call("__elephc_readline_out", vec![e_call("elephc_readline_info_string", vec![e_int(7)])])), (e_str("completion_append_character"), e_call("__elephc_readline_out", vec![e_call("elephc_readline_info_string", vec![e_int(8)])])), (e_str("completion_suppress_append"), e_binop(e_call("elephc_readline_info_int", vec![e_int(9)]), BinOp::StrictNotEq, e_int(0))), (e_str("erase_empty_line"), e_call("elephc_readline_info_int", vec![e_int(10)])), (e_str("library_version"), e_call("__elephc_readline_out", vec![e_call("elephc_readline_info_string", vec![e_int(11)])])), (e_str("readline_name"), e_call("__elephc_readline_out", vec![e_call("elephc_readline_info_string", vec![e_int(12)])])), (e_str("attempted_completion_over"), e_call("elephc_readline_info_int", vec![e_int(13)]))])),
                ],
                vec![],
                None,
            ),
            s_assign("_key", e_call("strtolower", vec![e_var("var_name")])),
            s_if(
                e_binop(e_binop(e_binop(e_var("_key"), BinOp::StrictEq, e_str("line_buffer")), BinOp::Or, e_binop(e_var("_key"), BinOp::StrictEq, e_str("readline_name"))), BinOp::Or, e_binop(e_var("_key"), BinOp::StrictEq, e_str("completion_append_character"))),
                vec![
                    s_assign("_code", e_ternary(e_binop(e_var("_key"), BinOp::StrictEq, e_str("line_buffer")), e_int(0), e_ternary(e_binop(e_var("_key"), BinOp::StrictEq, e_str("readline_name")), e_int(12), e_int(8)))),
                    s_assign("_old_text", e_call("__elephc_readline_out", vec![e_call("elephc_readline_info_string", vec![e_var("_code")])])),
                    s_if(
                        e_binop(e_var("value"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("_text", e_cast(CastType::String, e_var("value"))),
                            s_expr(e_call("elephc_readline_info_set_string", vec![e_var("_code"), e_var("_text"), e_call("strlen", vec![e_var("_text")])])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("_old_text")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_binop(e_var("_key"), BinOp::StrictEq, e_str("done")), BinOp::Or, e_binop(e_var("_key"), BinOp::StrictEq, e_str("erase_empty_line"))), BinOp::Or, e_binop(e_var("_key"), BinOp::StrictEq, e_str("attempted_completion_over"))),
                vec![
                    s_assign("_code", e_ternary(e_binop(e_var("_key"), BinOp::StrictEq, e_str("done")), e_int(4), e_ternary(e_binop(e_var("_key"), BinOp::StrictEq, e_str("erase_empty_line")), e_int(10), e_int(13)))),
                    s_assign("_old_number", e_call("elephc_readline_info_int", vec![e_var("_code")])),
                    s_if(
                        e_binop(e_var("value"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_expr(e_call("elephc_readline_info_set_int", vec![e_var("_code"), e_cast(CastType::Int, e_var("value"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("_old_number")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_key"), BinOp::StrictEq, e_str("pending_input")),
                vec![
                    s_assign("_old_number", e_call("elephc_readline_info_int", vec![e_int(5)])),
                    s_if(
                        e_binop(e_var("value"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("_text", e_cast(CastType::String, e_var("value"))),
                            s_expr(e_call("elephc_readline_info_set_string", vec![e_int(5), e_var("_text"), e_call("strlen", vec![e_var("_text")])])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("_old_number")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_key"), BinOp::StrictEq, e_str("completion_suppress_append")),
                vec![
                    s_assign("_old_flag", e_binop(e_call("elephc_readline_info_int", vec![e_int(9)]), BinOp::StrictNotEq, e_int(0))),
                    s_if(
                        e_binop(e_var("value"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_expr(e_call("elephc_readline_info_set_int", vec![e_int(9), e_ternary(e_var("value"), e_int(1), e_int(0))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_var("_old_flag")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_key"), BinOp::StrictEq, e_str("point")),
                vec![
                    s_return(e_call("elephc_readline_info_int", vec![e_int(1)])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_key"), BinOp::StrictEq, e_str("end")),
                vec![
                    s_return(e_call("elephc_readline_info_int", vec![e_int(2)])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_key"), BinOp::StrictEq, e_str("mark")),
                vec![
                    s_return(e_call("elephc_readline_info_int", vec![e_int(3)])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_key"), BinOp::StrictEq, e_str("prompt")),
                vec![
                    s_return(e_call("__elephc_readline_out", vec![e_call("elephc_readline_info_string", vec![e_int(6)])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_key"), BinOp::StrictEq, e_str("terminal_name")),
                vec![
                    s_return(e_call("__elephc_readline_out", vec![e_call("elephc_readline_info_string", vec![e_int(7)])])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_key"), BinOp::StrictEq, e_str("library_version")),
                vec![
                    s_return(e_call("__elephc_readline_out", vec![e_call("elephc_readline_info_string", vec![e_int(11)])])),
                ],
                vec![],
                None,
            ),
            s_return(e_null()),
        ])
        .build()
}

/// Builds `readline_add_history`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_add_history() -> Stmt {
    function("readline_add_history")
        .param("prompt", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("elephc_readline_add_history", vec![e_var("prompt"), e_call("strlen", vec![e_var("prompt")])])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Builds `readline_clear_history`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_clear_history() -> Stmt {
    function("readline_clear_history")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("elephc_readline_clear_history", vec![])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Builds `readline_list_history`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_list_history() -> Stmt {
    function("readline_list_history")
        .returns(t_array())
        .body(vec![
            s_assign("_list", e_array(vec![])),
            s_assign("_count", e_call("elephc_readline_history_count", vec![])),
            s_for(Some(s_assign("_index", e_int(0))), Some(e_binop(e_var("_index"), BinOp::Lt, e_var("_count"))), Some(s_expr(e_post_inc("_index"))), vec![
                s_array_push("_list", e_call("__elephc_readline_out", vec![e_call("elephc_readline_history_entry", vec![e_var("_index")])])),
            ]),
            s_return(e_var("_list")),
        ])
        .build()
}

/// Builds `readline_read_history`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_read_history() -> Stmt {
    function("readline_read_history")
        .param_default("filename", t_nullable(TypeExpr::Str), e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_var("filename"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_binop(e_call("elephc_readline_read_history", vec![e_str(""), e_int(0), e_int(0)]), BinOp::StrictEq, e_int(1))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("str_contains", vec![e_var("filename"), e_str("\0")]),
                vec![
                    s_throw(e_new_fq("ValueError", vec![e_str("readline_read_history(): Argument #1 ($filename) must not contain any null bytes")])),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_call("elephc_readline_read_history", vec![e_var("filename"), e_call("strlen", vec![e_var("filename")]), e_int(1)]), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}

/// Builds `readline_write_history`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_write_history() -> Stmt {
    function("readline_write_history")
        .param_default("filename", t_nullable(TypeExpr::Str), e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_var("filename"), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_binop(e_call("elephc_readline_write_history", vec![e_str(""), e_int(0), e_int(0)]), BinOp::StrictEq, e_int(1))),
                ],
                vec![],
                None,
            ),
            s_if(
                e_call("str_contains", vec![e_var("filename"), e_str("\0")]),
                vec![
                    s_throw(e_new_fq("ValueError", vec![e_str("readline_write_history(): Argument #1 ($filename) must not contain any null bytes")])),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_call("elephc_readline_write_history", vec![e_var("filename"), e_call("strlen", vec![e_var("filename")]), e_int(1)]), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}

/// Builds `readline_completion_function`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_completion_function() -> Stmt {
    function("readline_completion_function")
        .param("callback", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("__elephc_readline_check_callable", vec![e_var("callback"), e_str("readline_completion_function"), e_int(1)])),
            s_expr(e_call("__elephc_readline_completer", vec![e_bool(true), e_var("callback")])),
            s_expr(e_call("elephc_readline_set_completion_function", vec![])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Builds `readline_callback_handler_install`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_callback_handler_install() -> Stmt {
    function("readline_callback_handler_install")
        .param("prompt", TypeExpr::Str)
        .param("callback", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("__elephc_readline_check_callable", vec![e_var("callback"), e_str("readline_callback_handler_install"), e_int(2)])),
            s_expr(e_call("__elephc_readline_handler", vec![e_bool(true), e_var("callback")])),
            s_expr(e_call("elephc_readline_callback_install", vec![e_var("prompt"), e_call("strlen", vec![e_var("prompt")])])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Builds `readline_callback_read_char`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_callback_read_char() -> Stmt {
    function("readline_callback_read_char")
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_binop(e_call("__elephc_readline_handler", vec![]), BinOp::StrictEq, e_null()),
                vec![
                    s_return_void(),
                ],
                vec![],
                None,
            ),
            s_assign("_event", e_call("elephc_readline_callback_read", vec![])),
            s_while(e_binop(e_var("_event"), BinOp::StrictEq, e_int(3)), vec![
                s_assign("_event", e_call("__elephc_readline_complete", vec![])),
            ]),
            s_if(
                e_binop(e_binop(e_var("_event"), BinOp::StrictEq, e_int(1)), BinOp::Or, e_binop(e_var("_event"), BinOp::StrictEq, e_int(2))),
                vec![
                    s_assign("_line", e_ternary(e_binop(e_var("_event"), BinOp::StrictEq, e_int(1)), e_call("__elephc_readline_out", vec![e_call("elephc_readline_line", vec![])]), e_null())),
                    s_if(
                        e_binop(e_call("__elephc_readline_pending", vec![]), BinOp::StrictEq, e_null()),
                        vec![
                            s_try(vec![
                                s_expr(e_call("call_user_func", vec![e_call("__elephc_readline_handler", vec![]), e_var("_line")])),
                            ], vec![
                            ], Some(vec![
                                s_expr(e_call("elephc_readline_callback_after", vec![])),
                            ])),
                        ],
                        vec![],
                        Some(vec![
                        s_expr(e_call("elephc_readline_callback_after", vec![])),
                    ]),
                    ),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_readline_rethrow", vec![])),
        ])
        .build()
}

/// Builds `readline_callback_handler_remove`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_callback_handler_remove() -> Stmt {
    function("readline_callback_handler_remove")
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("__elephc_readline_handler", vec![]), BinOp::StrictEq, e_null()),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("elephc_readline_callback_remove", vec![])),
            s_expr(e_call("__elephc_readline_handler", vec![e_bool(true), e_null()])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Builds `readline_redisplay`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_redisplay() -> Stmt {
    function("readline_redisplay")
        .returns(TypeExpr::Void)
        .body(vec![
            s_expr(e_call("elephc_readline_redisplay", vec![])),
        ])
        .build()
}

/// Builds `readline_on_new_line`, transcribed from the PHP form.
pub(super) fn decl_fn_readline_on_new_line() -> Stmt {
    function("readline_on_new_line")
        .returns(TypeExpr::Void)
        .body(vec![
            s_expr(e_call("elephc_readline_on_new_line", vec![])),
        ])
        .build()
}
