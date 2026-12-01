//! Purpose:
//! The public `ftp_*` transfer functions of the ftp prelude: blocking and non-blocking
//! downloads and uploads, and `ftp_nb_continue()`.
//!
//! Called from:
//! - `crate::ftp_prelude::build::ftp_declarations`.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::ftp_prelude::fragments`; the oracle
//!   test compares both node by node.
//! - Each function checks its arguments in php-src's order, then runs a loop from
//!   `crate::ftp_prelude::build::transfers`.
//! - Cleanup (closing the local file, deleting a partial download, the reply warning)
//!   runs in a `finally` block, so it also runs when a stream callback throws.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Builds `ftp_fget()`: downloads a file into an open stream.
pub(super) fn decl_fn_ftp_fget() -> Stmt {
    function("ftp_fget")
        .param("ftp", t_mixed())
        .param_untyped("stream")
        .param("remote_filename", TypeExpr::Str)
        .param_default("mode", TypeExpr::Int, e_const("FTP_BINARY"))
        .param_default("offset", TypeExpr::Int, e_int(0))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_fget")])),
            s_expr(e_call("__elephc_ftp_stream", vec![e_var("stream"), e_str("ftp_fget"), e_int(2)])),
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_fget")])),
            s_expr(e_call("__elephc_ftp_mode", vec![e_var("mode"), e_str("ftp_fget")])),
            s_assign("_offset", e_call("__elephc_ftp_seek_download", vec![e_var("_handle"), e_var("stream"), e_var("offset")])),
            s_assign("_done", e_call("__elephc_ftp_download", vec![e_var("_handle"), e_str("ftp_fget"), e_var("stream"), e_var("remote_filename"), e_var("mode"), e_var("_offset")])),
            s_if(
                e_not(e_var("_done")),
                vec![
                    s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("_handle"), e_str("ftp_fget")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_done")),
        ])
        .build()
}

/// Builds `ftp_nb_fget()`: starts a non-blocking download into an open stream.
pub(super) fn decl_fn_ftp_nb_fget() -> Stmt {
    function("ftp_nb_fget")
        .param("ftp", t_mixed())
        .param_untyped("stream")
        .param("remote_filename", TypeExpr::Str)
        .param_default("mode", TypeExpr::Int, e_const("FTP_BINARY"))
        .param_default("offset", TypeExpr::Int, e_int(0))
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_nb_fget")])),
            s_expr(e_call("__elephc_ftp_stream", vec![e_var("stream"), e_str("ftp_nb_fget"), e_int(2)])),
            s_assign("_session", e_call("__elephc_ftp_live_session", vec![e_var("ftp"), e_str("ftp_nb_fget")])),
            s_assign("_handle", e_prop(e_var("_session"), "handle")),
            s_expr(e_call("__elephc_ftp_mode", vec![e_var("mode"), e_str("ftp_nb_fget")])),
            s_assign("_offset", e_call("__elephc_ftp_seek_download", vec![e_var("_handle"), e_var("stream"), e_var("offset")])),
            s_if(
                e_call("__elephc_ftp_nb_busy", vec![e_var("_handle"), e_str("ftp_nb_fget")]),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_prop_assign(e_var("_session"), "direction", e_bool(false)),
            s_prop_assign(e_var("_session"), "closestream", e_bool(false)),
            s_assign("_status", e_call("__elephc_ftp_nb_download", vec![e_var("_session"), e_str("ftp_nb_fget"), e_var("stream"), e_var("remote_filename"), e_var("mode"), e_var("_offset")])),
            s_if(
                e_binop(e_var("_status"), BinOp::StrictEq, e_const("FTP_FAILED")),
                vec![
                    s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("_handle"), e_str("ftp_nb_fget")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_status")),
        ])
        .build()
}

/// Builds `ftp_get()`: downloads a file into a local file, deleting it when the transfer fails.
pub(super) fn decl_fn_ftp_get() -> Stmt {
    function("ftp_get")
        .param("ftp", t_mixed())
        .param("local_filename", TypeExpr::Str)
        .param("remote_filename", TypeExpr::Str)
        .param_default("mode", TypeExpr::Int, e_const("FTP_BINARY"))
        .param_default("offset", TypeExpr::Int, e_int(0))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_get")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("local_filename"), e_str("ftp_get"), e_int(2), e_str("local_filename")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("remote_filename"), e_str("ftp_get"), e_int(3), e_str("remote_filename")])),
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_get")])),
            s_expr(e_call("__elephc_ftp_mode", vec![e_var("mode"), e_str("ftp_get")])),
            s_assign("_opened", e_call("__elephc_ftp_open_download", vec![e_var("_handle"), e_str("ftp_get"), e_var("local_filename"), e_var("mode"), e_var("offset")])),
            s_assign("_stream", e_index(e_var("_opened"), e_int(0))),
            s_assign("_offset", e_cast(CastType::Int, e_index(e_var("_opened"), e_int(1)))),
            s_if(
                e_not(e_call("is_resource", vec![e_var("_stream")])),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_str("ftp_get(): Error opening "), BinOp::Concat, e_var("local_filename"))])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_done", e_bool(false)),
            s_try(vec![
                s_assign("_done", e_call("__elephc_ftp_download", vec![e_var("_handle"), e_str("ftp_get"), e_var("_stream"), e_var("remote_filename"), e_var("mode"), e_var("_offset")])),
            ], vec![
            ], Some(vec![
                s_try(vec![
                    s_expr(e_call("fclose", vec![e_var("_stream")])),
                ], vec![
                ], Some(vec![
                    s_if(
                        e_not(e_var("_done")),
                        vec![
                            s_expr(e_call("elephc_ftp_unlink", vec![e_var("local_filename"), e_call("strlen", vec![e_var("local_filename")])])),
                        ],
                        vec![],
                        None,
                    ),
                ])),
            ])),
            s_if(
                e_not(e_var("_done")),
                vec![
                    s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("_handle"), e_str("ftp_get")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_done")),
        ])
        .build()
}

/// Builds `ftp_nb_get()`: starts a non-blocking download into a local file.
pub(super) fn decl_fn_ftp_nb_get() -> Stmt {
    function("ftp_nb_get")
        .param("ftp", t_mixed())
        .param("local_filename", TypeExpr::Str)
        .param("remote_filename", TypeExpr::Str)
        .param_default("mode", TypeExpr::Int, e_const("FTP_BINARY"))
        .param_default("offset", TypeExpr::Int, e_int(0))
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
        .body(vec![
            s_assign("_session", e_call("__elephc_ftp_live_session", vec![e_var("ftp"), e_str("ftp_nb_get")])),
            s_assign("_handle", e_prop(e_var("_session"), "handle")),
            s_if(
                e_call("__elephc_ftp_nb_busy", vec![e_var("_handle"), e_str("ftp_nb_get")]),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_ftp_mode", vec![e_var("mode"), e_str("ftp_nb_get")])),
            s_assign("_opened", e_call("__elephc_ftp_open_download", vec![e_var("_handle"), e_str("ftp_nb_get"), e_var("local_filename"), e_var("mode"), e_var("offset")])),
            s_assign("_stream", e_index(e_var("_opened"), e_int(0))),
            s_assign("_offset", e_cast(CastType::Int, e_index(e_var("_opened"), e_int(1)))),
            s_if(
                e_not(e_call("is_resource", vec![e_var("_stream")])),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_str("ftp_nb_get(): Error opening "), BinOp::Concat, e_var("local_filename"))])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_prop_assign(e_var("_session"), "direction", e_bool(false)),
            s_prop_assign(e_var("_session"), "closestream", e_bool(true)),
            s_assign("_status", e_const("FTP_FAILED")),
            s_try(vec![
                s_assign("_status", e_call("__elephc_ftp_nb_download", vec![e_var("_session"), e_str("ftp_nb_get"), e_var("_stream"), e_var("remote_filename"), e_var("mode"), e_var("_offset")])),
            ], vec![
            ], Some(vec![
                s_if(
                    e_binop(e_var("_status"), BinOp::StrictNotEq, e_const("FTP_MOREDATA")),
                    vec![
                        s_prop_assign(e_var("_session"), "stream", e_null()),
                        s_try(vec![
                            s_expr(e_call("fclose", vec![e_var("_stream")])),
                        ], vec![
                        ], Some(vec![
                            s_if(
                                e_binop(e_var("_status"), BinOp::StrictEq, e_const("FTP_FAILED")),
                                vec![
                                    s_expr(e_call("elephc_ftp_unlink", vec![e_var("local_filename"), e_call("strlen", vec![e_var("local_filename")])])),
                                ],
                                vec![],
                                None,
                            ),
                        ])),
                    ],
                    vec![],
                    None,
                ),
            ])),
            s_if(
                e_binop(e_var("_status"), BinOp::StrictEq, e_const("FTP_FAILED")),
                vec![
                    s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("_handle"), e_str("ftp_nb_get")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_status")),
        ])
        .build()
}

/// Builds `ftp_nb_continue()`: runs the next step of the non-blocking transfer in progress.
pub(super) fn decl_fn_ftp_nb_continue() -> Stmt {
    function("ftp_nb_continue")
        .param("ftp", t_mixed())
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("_session", e_call("__elephc_ftp_live_session", vec![e_var("ftp"), e_str("ftp_nb_continue")])),
            s_assign("_handle", e_prop(e_var("_session"), "handle")),
            s_if(
                e_binop(e_call("elephc_ftp_state", vec![e_var("_handle"), e_int(1)]), BinOp::StrictNotEq, e_int(1)),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_str("ftp_nb_continue(): No non-blocking transfer to continue")])),
                    s_return(e_const("FTP_FAILED")),
                ],
                vec![],
                None,
            ),
            s_assign("_status", e_const("FTP_FAILED")),
            s_try(vec![
                s_if(
                    e_prop(e_var("_session"), "direction"),
                    vec![
                        s_assign("_status", e_call("__elephc_ftp_nb_write", vec![e_var("_session"), e_str("ftp_nb_continue")])),
                    ],
                    vec![],
                    Some(vec![
                    s_assign("_status", e_call("__elephc_ftp_nb_read", vec![e_var("_session"), e_str("ftp_nb_continue")])),
                ]),
                ),
            ], vec![
            ], Some(vec![
                s_if(
                    e_binop(e_binop(e_var("_status"), BinOp::StrictNotEq, e_const("FTP_MOREDATA")), BinOp::And, e_prop(e_var("_session"), "closestream")),
                    vec![
                        s_assign("_stream", e_prop(e_var("_session"), "stream")),
                        s_prop_assign(e_var("_session"), "stream", e_null()),
                        s_if(
                            e_call("is_resource", vec![e_var("_stream")]),
                            vec![
                                s_expr(e_call("fclose", vec![e_var("_stream")])),
                            ],
                            vec![],
                            None,
                        ),
                    ],
                    vec![],
                    None,
                ),
            ])),
            s_if(
                e_binop(e_var("_status"), BinOp::StrictEq, e_const("FTP_FAILED")),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_str("ftp_nb_continue(): "), BinOp::Concat, e_call("__elephc_ftp_out", vec![e_call("elephc_ftp_response", vec![e_var("_handle")])]))])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("_status")),
        ])
        .build()
}

/// Builds `ftp_fput()`: uploads an open stream.
pub(super) fn decl_fn_ftp_fput() -> Stmt {
    function("ftp_fput")
        .param("ftp", t_mixed())
        .param("remote_filename", TypeExpr::Str)
        .param_untyped("stream")
        .param_default("mode", TypeExpr::Int, e_const("FTP_BINARY"))
        .param_default("offset", TypeExpr::Int, e_int(0))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_fput")])),
            s_expr(e_call("__elephc_ftp_stream", vec![e_var("stream"), e_str("ftp_fput"), e_int(3)])),
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_fput")])),
            s_expr(e_call("__elephc_ftp_mode", vec![e_var("mode"), e_str("ftp_fput")])),
            s_assign("_offset", e_call("__elephc_ftp_seek_upload", vec![e_var("_handle"), e_str("ftp_fput"), e_var("stream"), e_var("remote_filename"), e_var("offset")])),
            s_assign("_done", e_bool(false)),
            s_try(vec![
                s_assign("_done", e_call("__elephc_ftp_upload", vec![e_var("_handle"), e_str("ftp_fput"), e_bool(false), e_var("stream"), e_var("remote_filename"), e_var("mode"), e_var("_offset")])),
            ], vec![
            ], Some(vec![
                s_if(
                    e_not(e_var("_done")),
                    vec![
                        s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("_handle"), e_str("ftp_fput")])),
                    ],
                    vec![],
                    None,
                ),
            ])),
            s_return(e_var("_done")),
        ])
        .build()
}

/// Builds `ftp_nb_fput()`: starts a non-blocking upload of an open stream.
pub(super) fn decl_fn_ftp_nb_fput() -> Stmt {
    function("ftp_nb_fput")
        .param("ftp", t_mixed())
        .param("remote_filename", TypeExpr::Str)
        .param_untyped("stream")
        .param_default("mode", TypeExpr::Int, e_const("FTP_BINARY"))
        .param_default("offset", TypeExpr::Int, e_int(0))
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_nb_fput")])),
            s_expr(e_call("__elephc_ftp_stream", vec![e_var("stream"), e_str("ftp_nb_fput"), e_int(3)])),
            s_assign("_session", e_call("__elephc_ftp_live_session", vec![e_var("ftp"), e_str("ftp_nb_fput")])),
            s_assign("_handle", e_prop(e_var("_session"), "handle")),
            s_expr(e_call("__elephc_ftp_mode", vec![e_var("mode"), e_str("ftp_nb_fput")])),
            s_assign("_offset", e_call("__elephc_ftp_seek_upload", vec![e_var("_handle"), e_str("ftp_nb_fput"), e_var("stream"), e_var("remote_filename"), e_var("offset")])),
            s_if(
                e_call("__elephc_ftp_nb_busy", vec![e_var("_handle"), e_str("ftp_nb_fput")]),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_prop_assign(e_var("_session"), "direction", e_bool(true)),
            s_prop_assign(e_var("_session"), "closestream", e_bool(false)),
            s_assign("_status", e_const("FTP_FAILED")),
            s_try(vec![
                s_assign("_status", e_call("__elephc_ftp_nb_upload", vec![e_var("_session"), e_str("ftp_nb_fput"), e_var("stream"), e_var("remote_filename"), e_var("mode"), e_var("_offset")])),
            ], vec![
            ], Some(vec![
                s_if(
                    e_binop(e_var("_status"), BinOp::StrictEq, e_const("FTP_FAILED")),
                    vec![
                        s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("_handle"), e_str("ftp_nb_fput")])),
                    ],
                    vec![],
                    None,
                ),
            ])),
            s_return(e_var("_status")),
        ])
        .build()
}

/// Builds `ftp_put()`: uploads a local file.
pub(super) fn decl_fn_ftp_put() -> Stmt {
    function("ftp_put")
        .param("ftp", t_mixed())
        .param("remote_filename", TypeExpr::Str)
        .param("local_filename", TypeExpr::Str)
        .param_default("mode", TypeExpr::Int, e_const("FTP_BINARY"))
        .param_default("offset", TypeExpr::Int, e_int(0))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_put")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("remote_filename"), e_str("ftp_put"), e_int(2), e_str("remote_filename")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("local_filename"), e_str("ftp_put"), e_int(3), e_str("local_filename")])),
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_put")])),
            s_expr(e_call("__elephc_ftp_mode", vec![e_var("mode"), e_str("ftp_put")])),
            s_assign("_stream", e_call("__elephc_ftp_open_local", vec![e_var("local_filename"), e_ternary(e_binop(e_var("mode"), BinOp::StrictEq, e_const("FTP_ASCII")), e_str("rt"), e_str("rb")), e_str("ftp_put")])),
            s_if(
                e_not(e_call("is_resource", vec![e_var("_stream")])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_done", e_bool(false)),
            s_try(vec![
                s_assign("_offset", e_call("__elephc_ftp_seek_upload", vec![e_var("_handle"), e_str("ftp_put"), e_var("_stream"), e_var("remote_filename"), e_var("offset")])),
                s_assign("_done", e_call("__elephc_ftp_upload", vec![e_var("_handle"), e_str("ftp_put"), e_bool(false), e_var("_stream"), e_var("remote_filename"), e_var("mode"), e_var("_offset")])),
            ], vec![
            ], Some(vec![
                s_expr(e_call("fclose", vec![e_var("_stream")])),
                s_if(
                    e_not(e_var("_done")),
                    vec![
                        s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("_handle"), e_str("ftp_put")])),
                    ],
                    vec![],
                    None,
                ),
            ])),
            s_return(e_var("_done")),
        ])
        .build()
}

/// Builds `ftp_append()`: appends a local file to a remote file (`APPE`).
pub(super) fn decl_fn_ftp_append() -> Stmt {
    function("ftp_append")
        .param("ftp", t_mixed())
        .param("remote_filename", TypeExpr::Str)
        .param("local_filename", TypeExpr::Str)
        .param_default("mode", TypeExpr::Int, e_const("FTP_BINARY"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_append")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("remote_filename"), e_str("ftp_append"), e_int(2), e_str("remote_filename")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("local_filename"), e_str("ftp_append"), e_int(3), e_str("local_filename")])),
            s_assign("_handle", e_call("__elephc_ftp_handle", vec![e_var("ftp"), e_str("ftp_append")])),
            s_expr(e_call("__elephc_ftp_mode", vec![e_var("mode"), e_str("ftp_append")])),
            s_assign("_stream", e_call("__elephc_ftp_open_local", vec![e_var("local_filename"), e_ternary(e_binop(e_var("mode"), BinOp::StrictEq, e_const("FTP_ASCII")), e_str("rt"), e_str("rb")), e_str("ftp_append")])),
            s_if(
                e_not(e_call("is_resource", vec![e_var("_stream")])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_done", e_bool(false)),
            s_try(vec![
                s_assign("_done", e_call("__elephc_ftp_upload", vec![e_var("_handle"), e_str("ftp_append"), e_bool(true), e_var("_stream"), e_var("remote_filename"), e_var("mode"), e_int(0)])),
            ], vec![
            ], Some(vec![
                s_expr(e_call("fclose", vec![e_var("_stream")])),
                s_if(
                    e_not(e_var("_done")),
                    vec![
                        s_expr(e_call("__elephc_ftp_reply_warning", vec![e_var("_handle"), e_str("ftp_append")])),
                    ],
                    vec![],
                    None,
                ),
            ])),
            s_return(e_var("_done")),
        ])
        .build()
}

/// Builds `ftp_nb_put()`: starts a non-blocking upload of a local file.
pub(super) fn decl_fn_ftp_nb_put() -> Stmt {
    function("ftp_nb_put")
        .param("ftp", t_mixed())
        .param("remote_filename", TypeExpr::Str)
        .param("local_filename", TypeExpr::Str)
        .param_default("mode", TypeExpr::Int, e_const("FTP_BINARY"))
        .param_default("offset", TypeExpr::Int, e_int(0))
        .returns(t_union(vec![TypeExpr::Int, TypeExpr::False]))
        .body(vec![
            s_expr(e_call("__elephc_ftp_connection", vec![e_var("ftp"), e_str("ftp_nb_put")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("remote_filename"), e_str("ftp_nb_put"), e_int(2), e_str("remote_filename")])),
            s_expr(e_call("__elephc_ftp_path", vec![e_var("local_filename"), e_str("ftp_nb_put"), e_int(3), e_str("local_filename")])),
            s_assign("_session", e_call("__elephc_ftp_live_session", vec![e_var("ftp"), e_str("ftp_nb_put")])),
            s_assign("_handle", e_prop(e_var("_session"), "handle")),
            s_expr(e_call("__elephc_ftp_mode", vec![e_var("mode"), e_str("ftp_nb_put")])),
            s_assign("_stream", e_call("__elephc_ftp_open_local", vec![e_var("local_filename"), e_ternary(e_binop(e_var("mode"), BinOp::StrictEq, e_const("FTP_ASCII")), e_str("rt"), e_str("rb")), e_str("ftp_nb_put")])),
            s_if(
                e_not(e_call("is_resource", vec![e_var("_stream")])),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_status", e_const("FTP_FAILED")),
            s_assign("_started", e_bool(false)),
            s_try(vec![
                s_assign("_offset", e_call("__elephc_ftp_seek_upload", vec![e_var("_handle"), e_str("ftp_nb_put"), e_var("_stream"), e_var("remote_filename"), e_var("offset")])),
                s_if(
                    e_call("__elephc_ftp_nb_busy", vec![e_var("_handle"), e_str("ftp_nb_put")]),
                    vec![
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_prop_assign(e_var("_session"), "direction", e_bool(true)),
                s_prop_assign(e_var("_session"), "closestream", e_bool(true)),
                s_assign("_started", e_bool(true)),
                s_assign("_status", e_call("__elephc_ftp_nb_upload", vec![e_var("_session"), e_str("ftp_nb_put"), e_var("_stream"), e_var("remote_filename"), e_var("mode"), e_var("_offset")])),
            ], vec![
            ], Some(vec![
                s_if(
                    e_not(e_var("_started")),
                    vec![
                        s_expr(e_call("fclose", vec![e_var("_stream")])),
                    ],
                    vec![
                    (e_binop(e_var("_status"), BinOp::StrictNotEq, e_const("FTP_MOREDATA")), vec![
                        s_prop_assign(e_var("_session"), "stream", e_null()),
                        s_expr(e_call("fclose", vec![e_var("_stream")])),
                        s_if(
                            e_binop(e_var("_status"), BinOp::StrictEq, e_const("FTP_FAILED")),
                            vec![
                                s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_str("ftp_nb_put(): "), BinOp::Concat, e_call("__elephc_ftp_out", vec![e_call("elephc_ftp_response", vec![e_var("_handle")])]))])),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                ],
                    None,
                ),
            ])),
            s_return(e_var("_status")),
        ])
        .build()
}
