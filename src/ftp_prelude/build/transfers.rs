//! Purpose:
//! The transfer loops of the ftp prelude: offset handling, blocking downloads and
//! uploads, and the steps of non-blocking transfers.
//!
//! Called from:
//! - The public transfer functions built in
//!   `crate::ftp_prelude::build::transfer_functions`.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::ftp_prelude::fragments`; the oracle
//!   test compares both node by node.
//! - The bridge never touches a PHP stream. Each loop asks the bridge for one chunk and
//!   calls `fwrite()`, or calls `fread()` and hands the bytes to the bridge, so stream
//!   wrappers and filters run and may re-enter `ftp_*` functions mid-transfer.
//! - A stream callback that throws aborts the transfer in the bridge before the
//!   exception continues, which leaves the connection usable.

use crate::parser::ast::*;
use crate::synthetic_class::*;

/// Builds `__elephc_ftp_seek_download`.
///
/// php-src's handling of the $offset of a download into an open stream: honours
/// FTP_AUTOSEEK and FTP_AUTORESUME and returns the restart position to request.
pub(super) fn decl_fn_elephc_ftp_seek_download() -> Stmt {
    function("__elephc_ftp_seek_download")
        .param("handle", TypeExpr::Int)
        .param("stream", t_mixed())
        .param("offset", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("_autoseek", e_binop(e_call("elephc_ftp_state", vec![e_var("handle"), e_int(3)]), BinOp::StrictEq, e_int(1))),
            s_if(
                e_binop(e_not(e_var("_autoseek")), BinOp::And, e_binop(e_var("offset"), BinOp::StrictEq, e_const("FTP_AUTORESUME"))),
                vec![
                    s_return(e_int(0)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_autoseek"), BinOp::And, e_binop(e_var("offset"), BinOp::StrictNotEq, e_int(0))),
                vec![
                    s_if(
                        e_binop(e_var("offset"), BinOp::StrictEq, e_const("FTP_AUTORESUME")),
                        vec![
                            s_expr(e_call("fseek", vec![e_var("stream"), e_int(0), e_const("SEEK_END")])),
                            s_assign("_position", e_call("ftell", vec![e_var("stream")])),
                            s_return(e_ternary(e_call("is_int", vec![e_var("_position")]), e_var("_position"), e_neg(e_int(1)))),
                        ],
                        vec![],
                        None,
                    ),
                    s_expr(e_call("fseek", vec![e_var("stream"), e_var("offset"), e_const("SEEK_SET")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("offset")),
        ])
        .build()
}

/// Builds `__elephc_ftp_seek_upload`.
///
/// php-src's handling of the $offset of an upload: FTP_AUTORESUME asks the server for
/// the size already stored, and the input stream is moved to the restart position.
pub(super) fn decl_fn_elephc_ftp_seek_upload() -> Stmt {
    function("__elephc_ftp_seek_upload")
        .param("handle", TypeExpr::Int)
        .param("function", TypeExpr::Str)
        .param("stream", t_mixed())
        .param("remote", TypeExpr::Str)
        .param("offset", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("_autoseek", e_binop(e_call("elephc_ftp_state", vec![e_var("handle"), e_int(3)]), BinOp::StrictEq, e_int(1))),
            s_if(
                e_binop(e_not(e_var("_autoseek")), BinOp::And, e_binop(e_var("offset"), BinOp::StrictEq, e_const("FTP_AUTORESUME"))),
                vec![
                    s_return(e_int(0)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_autoseek"), BinOp::And, e_binop(e_var("offset"), BinOp::StrictNotEq, e_int(0))),
                vec![
                    s_if(
                        e_binop(e_var("offset"), BinOp::StrictEq, e_const("FTP_AUTORESUME")),
                        vec![
                            s_assign("offset", e_call("elephc_ftp_size", vec![e_var("handle"), e_var("remote"), e_call("strlen", vec![e_var("remote")])])),
                            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
                            s_if(
                                e_binop(e_var("offset"), BinOp::Lt, e_int(0)),
                                vec![
                                    s_assign("offset", e_int(0)),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("offset"), BinOp::StrictNotEq, e_int(0)),
                        vec![
                            s_expr(e_call("fseek", vec![e_var("stream"), e_var("offset"), e_const("SEEK_SET")])),
                        ],
                        vec![],
                        None,
                    ),
                ],
                vec![],
                None,
            ),
            s_return(e_var("offset")),
        ])
        .build()
}

/// Builds `__elephc_ftp_open_download`.
///
/// Opens the local file of ftp_get() / ftp_nb_get() the way php-src does: for a
/// resumed download it tries to open the existing file for update first, and falls
/// back to creating it. Returns [stream|false, restart position].
pub(super) fn decl_fn_elephc_ftp_open_download() -> Stmt {
    function("__elephc_ftp_open_download")
        .param("handle", TypeExpr::Int)
        .param("function", TypeExpr::Str)
        .param("local", TypeExpr::Str)
        .param("mode", TypeExpr::Int)
        .param("offset", TypeExpr::Int)
        .returns(t_array())
        .body(vec![
            s_assign("_autoseek", e_binop(e_call("elephc_ftp_state", vec![e_var("handle"), e_int(3)]), BinOp::StrictEq, e_int(1))),
            s_if(
                e_binop(e_not(e_var("_autoseek")), BinOp::And, e_binop(e_var("offset"), BinOp::StrictEq, e_const("FTP_AUTORESUME"))),
                vec![
                    s_assign("offset", e_int(0)),
                ],
                vec![],
                None,
            ),
            s_assign("_write_mode", e_ternary(e_binop(e_var("mode"), BinOp::StrictEq, e_const("FTP_ASCII")), e_str("wt"), e_str("wb"))),
            s_if(
                e_binop(e_var("_autoseek"), BinOp::And, e_binop(e_var("offset"), BinOp::StrictNotEq, e_int(0))),
                vec![
                    s_assign("_stream", e_call("__elephc_ftp_open_local", vec![e_var("local"), e_ternary(e_binop(e_var("mode"), BinOp::StrictEq, e_const("FTP_ASCII")), e_str("rt+"), e_str("rb+")), e_var("function")])),
                    s_if(
                        e_not(e_call("is_resource", vec![e_var("_stream")])),
                        vec![
                            s_assign("_stream", e_call("__elephc_ftp_open_local", vec![e_var("local"), e_var("_write_mode"), e_var("function")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_call("is_resource", vec![e_var("_stream")]),
                        vec![
                            s_if(
                                e_binop(e_var("offset"), BinOp::StrictEq, e_const("FTP_AUTORESUME")),
                                vec![
                                    s_expr(e_call("fseek", vec![e_var("_stream"), e_int(0), e_const("SEEK_END")])),
                                    s_assign("_position", e_call("ftell", vec![e_var("_stream")])),
                                    s_assign("offset", e_ternary(e_call("is_int", vec![e_var("_position")]), e_var("_position"), e_neg(e_int(1)))),
                                ],
                                vec![],
                                Some(vec![
                                s_expr(e_call("fseek", vec![e_var("_stream"), e_var("offset"), e_const("SEEK_SET")])),
                            ]),
                            ),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_array(vec![e_var("_stream"), e_var("offset")])),
                ],
                vec![],
                None,
            ),
            s_return(e_array(vec![e_call("__elephc_ftp_open_local", vec![e_var("local"), e_var("_write_mode"), e_var("function")]), e_var("offset")])),
        ])
        .build()
}

/// Builds `__elephc_ftp_download`.
///
/// php-src's ftp_get(): downloads $remote into $stream. The bridge receives and
/// translates each chunk; the write happens here so stream wrappers and filters run,
/// and may re-enter ftp functions while the connection is marked in use.
pub(super) fn decl_fn_elephc_ftp_download() -> Stmt {
    function("__elephc_ftp_download")
        .param("handle", TypeExpr::Int)
        .param("function", TypeExpr::Str)
        .param("stream", t_mixed())
        .param("remote", TypeExpr::Str)
        .param("mode", TypeExpr::Int)
        .param("offset", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_status", e_call("elephc_ftp_get_open", vec![e_var("handle"), e_var("remote"), e_call("strlen", vec![e_var("remote")]), e_var("mode"), e_var("offset")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_if(
                e_binop(e_var("_status"), BinOp::StrictNotEq, e_int(1)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_translation", e_int(0)),
            s_if(
                e_binop(e_var("mode"), BinOp::StrictEq, e_const("FTP_ASCII")),
                vec![
                    s_assign("_translation", e_ternary(e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80600)), e_int(2), e_int(1))),
                ],
                vec![],
                None,
            ),
            s_while(e_bool(true), vec![
                s_assign("_length", e_call("elephc_ftp_get_read", vec![e_var("handle"), e_var("_translation")])),
                s_if(
                    e_binop(e_var("_length"), BinOp::StrictEq, e_neg(e_int(2))),
                    vec![
                        s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("_length"), BinOp::StrictEq, e_neg(e_int(1))),
                    vec![
                        s_assign("_length", e_call("elephc_ftp_out_len", vec![])),
                        s_try(vec![
                            s_if(
                                e_binop(e_var("_length"), BinOp::Gt, e_int(0)),
                                vec![
                                    s_assign("_tail", e_call("__elephc_ftp_out", vec![e_var("_length")])),
                                    s_expr(e_call("fwrite", vec![e_var("stream"), e_var("_tail")])),
                                ],
                                vec![],
                                None,
                            ),
                        ], vec![
                        ], Some(vec![
                            s_assign("_status", e_call("elephc_ftp_get_close", vec![e_var("handle")])),
                        ])),
                        s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
                        s_return(e_binop(e_var("_status"), BinOp::StrictEq, e_int(1))),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("_length"), BinOp::StrictEq, e_int(0)),
                    vec![
                        s_continue(1),
                    ],
                    vec![],
                    None,
                ),
                s_assign("_chunk", e_call("__elephc_ftp_out", vec![e_var("_length")])),
                s_assign("_complete", e_bool(false)),
                s_try(vec![
                    s_assign("_complete", e_binop(e_call("fwrite", vec![e_var("stream"), e_var("_chunk")]), BinOp::StrictEq, e_var("_length"))),
                ], vec![
                    (vec!["\\Throwable"], Some("_error"), vec![
                        s_expr(e_call("elephc_ftp_transfer_bail", vec![e_var("handle")])),
                        s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
                        s_throw(e_var("_error")),
                    ]),
                ], None),
                s_if(
                    e_binop(e_binop(e_var("_translation"), BinOp::StrictEq, e_int(0)), BinOp::And, e_not(e_var("_complete"))),
                    vec![
                        s_expr(e_call("elephc_ftp_transfer_bail", vec![e_var("handle")])),
                        s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
            ]),
        ])
        .build()
}

/// Builds `__elephc_ftp_send_stream`.
///
/// php-src's ftp_send_stream_to_data_socket(): reads $stream and sends it on the data
/// connection. ASCII mode turns each LF into CR LF, with each read bounded by the
/// available space after conversion. With $once it stops after one buffer, which
/// is one step of a non-blocking upload.
pub(super) fn decl_fn_elephc_ftp_send_stream() -> Stmt {
    function("__elephc_ftp_send_stream")
        .param("handle", TypeExpr::Int)
        .param("stream", t_mixed())
        .param("mode", TypeExpr::Int)
        .param("once", TypeExpr::Bool)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_var("mode"), BinOp::StrictEq, e_const("FTP_ASCII")),
                vec![
                    s_assign("_buffer", e_str("")),
                    s_while(e_not(e_call("feof", vec![e_var("stream")])), vec![
                        s_assign("_chunk", e_call("fread", vec![e_var("stream"), e_call("intdiv", vec![e_binop(e_int(4096), BinOp::Sub, e_call("strlen", vec![e_var("_buffer")])), e_int(2)])])),
                        s_if(
                            e_binop(e_not(e_call("is_string", vec![e_var("_chunk")])), BinOp::Or, e_binop(e_var("_chunk"), BinOp::StrictEq, e_str(""))),
                            vec![
                                s_break(1),
                            ],
                            vec![],
                            None,
                        ),
                        s_assign("_buffer", e_binop(e_var("_buffer"), BinOp::Concat, e_call("str_replace", vec![e_str("\n"), e_str("\r\n"), e_var("_chunk")]))),
                        s_if(
                            e_binop(e_call("strlen", vec![e_var("_buffer")]), BinOp::GtEq, e_int(4095)),
                            vec![
                                s_if(
                                    e_binop(e_call("elephc_ftp_data_send", vec![e_var("handle"), e_var("_buffer"), e_call("strlen", vec![e_var("_buffer")])]), BinOp::StrictNotEq, e_int(1)),
                                    vec![
                                        s_return(e_bool(false)),
                                    ],
                                    vec![],
                                    None,
                                ),
                                s_assign("_buffer", e_str("")),
                                s_if(
                                    e_var("once"),
                                    vec![
                                        s_break(1),
                                    ],
                                    vec![],
                                    None,
                                ),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
                    s_if(
                        e_binop(e_var("_buffer"), BinOp::StrictNotEq, e_str("")),
                        vec![
                            s_if(
                                e_binop(e_call("elephc_ftp_data_send", vec![e_var("handle"), e_var("_buffer"), e_call("strlen", vec![e_var("_buffer")])]), BinOp::StrictNotEq, e_int(1)),
                                vec![
                                    s_return(e_bool(false)),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_while(e_not(e_call("feof", vec![e_var("stream")])), vec![
                s_assign("_chunk", e_call("fread", vec![e_var("stream"), e_int(4096)])),
                s_if(
                    e_not(e_call("is_string", vec![e_var("_chunk")])),
                    vec![
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_var("_chunk"), BinOp::StrictEq, e_str("")),
                    vec![
                        s_break(1),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_binop(e_call("elephc_ftp_data_send", vec![e_var("handle"), e_var("_chunk"), e_call("strlen", vec![e_var("_chunk")])]), BinOp::StrictNotEq, e_int(1)),
                    vec![
                        s_return(e_bool(false)),
                    ],
                    vec![],
                    None,
                ),
                s_if(
                    e_var("once"),
                    vec![
                        s_break(1),
                    ],
                    vec![],
                    None,
                ),
            ]),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Builds `__elephc_ftp_upload`.
///
/// php-src's ftp_put() and ftp_append(): uploads $stream to $remote.
pub(super) fn decl_fn_elephc_ftp_upload() -> Stmt {
    function("__elephc_ftp_upload")
        .param("handle", TypeExpr::Int)
        .param("function", TypeExpr::Str)
        .param("append", TypeExpr::Bool)
        .param("stream", t_mixed())
        .param("remote", TypeExpr::Str)
        .param("mode", TypeExpr::Int)
        .param("offset", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("_status", e_call("elephc_ftp_put_open", vec![e_var("handle"), e_ternary(e_var("append"), e_int(1), e_int(0)), e_var("remote"), e_call("strlen", vec![e_var("remote")]), e_var("mode"), e_var("offset")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_if(
                e_binop(e_var("_status"), BinOp::StrictNotEq, e_int(1)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_try(vec![
                s_assign("_sent", e_call("__elephc_ftp_send_stream", vec![e_var("handle"), e_var("stream"), e_var("mode"), e_bool(false)])),
            ], vec![
                (vec!["\\Throwable"], Some("_error"), vec![
                    s_expr(e_call("elephc_ftp_transfer_bail", vec![e_var("handle")])),
                    s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
                    s_throw(e_var("_error")),
                ]),
            ], None),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_if(
                e_not(e_var("_sent")),
                vec![
                    s_expr(e_call("elephc_ftp_transfer_bail", vec![e_var("handle")])),
                    s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("_status", e_call("elephc_ftp_put_close", vec![e_var("handle")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_return(e_binop(e_var("_status"), BinOp::StrictEq, e_int(1))),
        ])
        .build()
}

/// Builds `__elephc_ftp_nb_read`.
///
/// php-src's ftp_nb_continue_read(): one step of a non-blocking download.
pub(super) fn decl_fn_elephc_ftp_nb_read() -> Stmt {
    function("__elephc_ftp_nb_read")
        .param("session", t_class("\\__elephc_ftp_session"))
        .param("function", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("_handle", e_prop(e_var("session"), "handle")),
            s_assign("_step", e_call("elephc_ftp_nb_read_step", vec![e_var("_handle")])),
            s_assign("_length", e_call("elephc_ftp_out_len", vec![])),
            s_assign("_chunk", e_str("")),
            s_if(
                e_binop(e_binop(e_var("_step"), BinOp::StrictEq, e_int(2)), BinOp::Or, e_binop(e_var("_step"), BinOp::StrictEq, e_int(3))),
                vec![
                    s_assign("_chunk", e_call("__elephc_ftp_out", vec![e_var("_length")])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_if(
                e_binop(e_var("_step"), BinOp::StrictEq, e_int(1)),
                vec![
                    s_return(e_const("FTP_MOREDATA")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("_step"), BinOp::StrictNotEq, e_int(2)), BinOp::And, e_binop(e_var("_step"), BinOp::StrictNotEq, e_int(3))),
                vec![
                    s_return(e_const("FTP_FAILED")),
                ],
                vec![],
                None,
            ),
            s_assign("_stream", e_prop(e_var("session"), "stream")),
            s_if(
                e_binop(e_var("_step"), BinOp::StrictEq, e_int(2)),
                vec![
                    s_assign("_complete", e_bool(false)),
                    s_try(vec![
                        s_assign("_complete", e_binop(e_call("fwrite", vec![e_var("_stream"), e_var("_chunk")]), BinOp::StrictEq, e_var("_length"))),
                    ], vec![
                        (vec!["\\Throwable"], Some("_error"), vec![
                            s_expr(e_call("elephc_ftp_nb_read_commit", vec![e_var("_handle"), e_int(0)])),
                            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
                            s_throw(e_var("_error")),
                        ]),
                    ], None),
                    s_if(
                        e_binop(e_call("elephc_ftp_state", vec![e_var("_handle"), e_int(5)]), BinOp::StrictEq, e_const("FTP_ASCII")),
                        vec![
                            s_assign("_complete", e_bool(true)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("_status", e_call("elephc_ftp_nb_read_commit", vec![e_var("_handle"), e_ternary(e_var("_complete"), e_int(1), e_int(0))])),
                    s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
                    s_return(e_var("_status")),
                ],
                vec![],
                None,
            ),
            s_try(vec![
                s_if(
                    e_binop(e_var("_length"), BinOp::Gt, e_int(0)),
                    vec![
                        s_expr(e_call("fwrite", vec![e_var("_stream"), e_var("_chunk")])),
                    ],
                    vec![],
                    None,
                ),
            ], vec![
            ], Some(vec![
                s_assign("_status", e_call("elephc_ftp_nb_read_finish", vec![e_var("_handle")])),
            ])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_return(e_var("_status")),
        ])
        .build()
}

/// Builds `__elephc_ftp_nb_download`.
///
/// php-src's ftp_nb_get(): starts a non-blocking download and runs its first step.
pub(super) fn decl_fn_elephc_ftp_nb_download() -> Stmt {
    function("__elephc_ftp_nb_download")
        .param("session", t_class("\\__elephc_ftp_session"))
        .param("function", TypeExpr::Str)
        .param("stream", t_mixed())
        .param("remote", TypeExpr::Str)
        .param("mode", TypeExpr::Int)
        .param("offset", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("_status", e_call("elephc_ftp_nb_get_open", vec![e_prop(e_var("session"), "handle"), e_var("remote"), e_call("strlen", vec![e_var("remote")]), e_var("mode"), e_var("offset")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_if(
                e_binop(e_var("_status"), BinOp::StrictNotEq, e_int(1)),
                vec![
                    s_return(e_const("FTP_FAILED")),
                ],
                vec![],
                None,
            ),
            s_prop_assign(e_var("session"), "stream", e_var("stream")),
            s_return(e_call("__elephc_ftp_nb_read", vec![e_var("session"), e_var("function")])),
        ])
        .build()
}

/// Builds `__elephc_ftp_nb_write`.
///
/// php-src's ftp_nb_continue_write(): one step of a non-blocking upload.
pub(super) fn decl_fn_elephc_ftp_nb_write() -> Stmt {
    function("__elephc_ftp_nb_write")
        .param("session", t_class("\\__elephc_ftp_session"))
        .param("function", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("_handle", e_prop(e_var("session"), "handle")),
            s_assign("_step", e_call("elephc_ftp_nb_write_begin", vec![e_var("_handle")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_if(
                e_binop(e_var("_step"), BinOp::StrictEq, e_int(1)),
                vec![
                    s_return(e_const("FTP_MOREDATA")),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("_step"), BinOp::StrictNotEq, e_int(2)),
                vec![
                    s_return(e_const("FTP_FAILED")),
                ],
                vec![],
                None,
            ),
            s_assign("_stream", e_prop(e_var("session"), "stream")),
            s_assign("_sent", e_bool(false)),
            s_assign("_finished", e_bool(false)),
            s_try(vec![
                s_assign("_sent", e_call("__elephc_ftp_send_stream", vec![e_var("_handle"), e_var("_stream"), e_call("elephc_ftp_state", vec![e_var("_handle"), e_int(5)]), e_bool(true)])),
                s_assign("_finished", e_call("feof", vec![e_var("_stream")])),
            ], vec![
                (vec!["\\Throwable"], Some("_error"), vec![
                    s_expr(e_call("elephc_ftp_nb_write_end", vec![e_var("_handle"), e_int(0), e_int(0)])),
                    s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
                    s_throw(e_var("_error")),
                ]),
            ], None),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_assign("_status", e_call("elephc_ftp_nb_write_end", vec![e_var("_handle"), e_ternary(e_var("_sent"), e_int(1), e_int(0)), e_ternary(e_var("_finished"), e_int(1), e_int(0))])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_return(e_var("_status")),
        ])
        .build()
}

/// Builds `__elephc_ftp_nb_upload`.
///
/// php-src's ftp_nb_put(): starts a non-blocking upload and runs its first step.
pub(super) fn decl_fn_elephc_ftp_nb_upload() -> Stmt {
    function("__elephc_ftp_nb_upload")
        .param("session", t_class("\\__elephc_ftp_session"))
        .param("function", TypeExpr::Str)
        .param("stream", t_mixed())
        .param("remote", TypeExpr::Str)
        .param("mode", TypeExpr::Int)
        .param("offset", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_assign("_status", e_call("elephc_ftp_nb_put_open", vec![e_prop(e_var("session"), "handle"), e_var("remote"), e_call("strlen", vec![e_var("remote")]), e_var("mode"), e_var("offset")])),
            s_expr(e_call("__elephc_ftp_warnings", vec![e_var("function")])),
            s_if(
                e_binop(e_var("_status"), BinOp::StrictNotEq, e_int(1)),
                vec![
                    s_return(e_const("FTP_FAILED")),
                ],
                vec![],
                None,
            ),
            s_prop_assign(e_var("session"), "stream", e_var("stream")),
            s_return(e_call("__elephc_ftp_nb_write", vec![e_var("session"), e_var("function")])),
        ])
        .build()
}

/// Builds `__elephc_ftp_nb_busy`.
///
/// The guard of the four ftp_nb_* starters against a transfer already running on the
/// connection. PHP 8.6 turned the warning into an Error.
pub(super) fn decl_fn_elephc_ftp_nb_busy() -> Stmt {
    function("__elephc_ftp_nb_busy")
        .param("handle", TypeExpr::Int)
        .param("function", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(
                    e_binop(e_const("PHP_VERSION_ID"), BinOp::Lt, e_int(80400)),
                    BinOp::Or,
                    e_binop(e_call("elephc_ftp_state", vec![e_var("handle"), e_int(0)]), BinOp::StrictNotEq, e_int(1)),
                ),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_const("PHP_VERSION_ID"), BinOp::GtEq, e_int(80600)),
                vec![
                    s_throw(e_new("Error", vec![e_str("Cannot start a transfer while another transfer is in progress")])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_var("function"), BinOp::Concat, e_str("(): FTP\\Connection is already in use"))])),
            s_return(e_bool(true)),
        ])
        .build()
}
