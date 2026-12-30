//! Purpose:
//! The classes of the ftp prelude: `FTP\Connection` and the internal session owner that
//! holds the bridge handle.
//!
//! Called from:
//! - `crate::ftp_prelude::build::ftp_declarations`.
//!
//! Key details:
//! - TRANSCRIBED from the PHP form kept in `crate::ftp_prelude::fragments`; the oracle
//!   test compares both node by node.
//! - The handle lives in `__elephc_ftp_session`, not in `FTP\Connection`, so the bridge
//!   session is closed exactly once: a refused `clone` leaves a shallow copy that shares
//!   the owner instead of a second copy of the handle.
//! - `FTP\Connection` declares no PHP-visible member. The shared class contract hides
//!   its internal property and methods from reflection, casts and `var_dump`, and marks
//!   the class as not cloneable; the runtime refuses to serialize it.

use elephc_chopper::syntax::parser::ast::*;
use crate::synthetic_class::*;

/// Builds `__elephc_ftp_session`.
///
/// Owns one bridge session and the state php-src keeps beside it in ftpbuf_t.
///
/// The session lives in its own object rather than in FTP\Connection so that it is
/// closed exactly once, when the last reference goes away: a refused `clone` leaves a
/// shallow copy behind that shares this owner instead of a second copy of the handle.
pub fn decl_class_elephc_ftp_session() -> Stmt {
    class("__elephc_ftp_session")
        .final_()
        .private_prop("handle", TypeExpr::Int, Some(e_int(0)))
        .private_prop("stream", t_mixed(), Some(e_null()))
        .private_prop("direction", TypeExpr::Bool, Some(e_bool(false)))
        .private_prop("closestream", TypeExpr::Bool, Some(e_bool(false)))
        .method(
            method("__construct")
                .private()
                .param("handle", TypeExpr::Int)
                .body(vec![
                    s_prop_assign(e_this(), "handle", e_var("handle")),
                ]),
        )
        .method(
            method("__destruct")
                .body(vec![
                    s_try(vec![
                        s_expr(e_method_call(e_this(), "release", vec![])),
                    ], vec![
                    ], Some(vec![
                        s_expr(e_call("elephc_ftp_warnings_clear", vec![])),
                    ])),
                ]),
        )
        .method(
            method("release")
                .private()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_assign("_handle", e_this_prop("handle")),
                    s_if(
                        e_binop(e_var("_handle"), BinOp::StrictEq, e_int(0)),
                        vec![
                            s_return_void(),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "handle", e_int(0)),
                    s_assign("_stream", e_this_prop("stream")),
                    s_prop_assign(e_this(), "stream", e_null()),
                    s_try(vec![
                        s_if(
                            e_binop(e_this_prop("closestream"), BinOp::And, e_call("is_resource", vec![e_var("_stream")])),
                            vec![
                                s_expr(e_call("fclose", vec![e_var("_stream")])),
                            ],
                            vec![],
                            None,
                        ),
                    ], vec![
                    ], Some(vec![
                        s_expr(e_call("elephc_ftp_close", vec![e_var("_handle")])),
                    ])),
                ]),
        )
        .build()
}

/// Builds `namespace FTP { final class Connection }`: the object `ftp_connect()` and
/// `ftp_ssl_connect()` return. The constructor only succeeds while the factory is
/// minting, and `__set` refuses dynamic properties.
pub fn decl_namespace_ftp() -> Stmt {
    s_namespace("FTP", vec![
        class("Connection")
            .final_()
            .private_static_prop("__elephc_minting", TypeExpr::Bool, Some(e_bool(false)))
            .private_prop("__elephc_session", t_class("\\__elephc_ftp_session"), None)
            .method(
                method("__construct")
                    .body(vec![
                        s_if(
                            e_not(e_self_static_prop("__elephc_minting")),
                            vec![
                                s_throw(e_new_fq("Error", vec![e_str("Cannot directly construct FTP\\Connection, use ftp_connect() or ftp_ssl_connect() instead")])),
                            ],
                            vec![],
                            None,
                        ),
                    ]),
            )
            .method(
                method("__debugInfo")
                    .returns(t_array())
                    .body(vec![
                        s_return(e_array(vec![])),
                    ]),
            )
            .method(
                method("__set")
                    .param("name", TypeExpr::Str)
                    .param("value", t_mixed())
                    .returns(TypeExpr::Void)
                    .body(vec![
                        s_assign("_unused", e_var("value")),
                        s_throw(e_new_fq("Error", vec![e_binop(e_str("Cannot create dynamic property FTP\\Connection::$"), BinOp::Concat, e_var("name"))])),
                    ]),
            )
            .method(
                method("__elephc_create")
                    .private()
                    .static_()
                    .param("handle", TypeExpr::Int)
                    .returns(t_class("Connection"))
                    .body(vec![
                        s_self_static_prop_assign("__elephc_minting", e_bool(true)),
                        s_assign("_connection", e_new_self(vec![])),
                        s_self_static_prop_assign("__elephc_minting", e_bool(false)),
                        s_prop_assign(e_var("_connection"), "__elephc_session", e_new_fq("__elephc_ftp_session", vec![e_var("handle")])),
                        s_return(e_var("_connection")),
                    ]),
            )
            .build()
    ])
}
