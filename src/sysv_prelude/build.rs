//! Purpose:
//! Builds PHP's System V message queue, semaphore and shared memory surface as AST.
//!
//! Called from:
//! - `crate::sysv_prelude::declarations()`.
//!
//! Key details:
//! - `tests/fixtures/preludes/sysv.php` is the commented PHP reference: a parity test keeps both equal.

use crate::parser::ast::{BinOp, CType, CastType, Program, Stmt, TypeExpr};
use crate::source::SourceMode;
use crate::synthetic_class::*;

/// Builds extern function `__elephc_unserialize_wire_is_valid`.
fn decl_extern_elephc_unserialize_wire_is_valid() -> Stmt {
    extern_fn("__elephc_unserialize_wire_is_valid", "elephc_sysv")
        .param("bytes", CType::Str)
        .param("length", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_error_message`.
fn decl_extern_elephc_sysv_error_message() -> Stmt {
    extern_fn("elephc_sysv_error_message", "elephc_sysv")
        .param("error", CType::Int)
        .returns(CType::Str)
        .build()
}

/// Builds extern function `elephc_sysv_ftok`.
fn decl_extern_elephc_sysv_ftok() -> Stmt {
    extern_fn("elephc_sysv_ftok", "elephc_sysv")
        .param("path", CType::Str)
        .param("project", CType::Int)
        .param("roots", CType::Str)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_queue`.
fn decl_extern_elephc_sysv_queue() -> Stmt {
    extern_fn("elephc_sysv_queue", "elephc_sysv")
        .param("key", CType::Int)
        .param("permissions", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_queue_remove`.
fn decl_extern_elephc_sysv_queue_remove() -> Stmt {
    extern_fn("elephc_sysv_queue_remove", "elephc_sysv")
        .param("id", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_send`.
fn decl_extern_elephc_sysv_send() -> Stmt {
    extern_fn("elephc_sysv_send", "elephc_sysv")
        .param("id", CType::Int)
        .param("type", CType::Int)
        .param("data", CType::Str)
        .param("size", CType::Int)
        .param("blocking", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_receive`.
fn decl_extern_elephc_sysv_receive() -> Stmt {
    extern_fn("elephc_sysv_receive", "elephc_sysv")
        .param("id", CType::Int)
        .param("type", CType::Int)
        .param("size", CType::Int)
        .param("flags", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_message_type`.
fn decl_extern_elephc_sysv_message_type() -> Stmt {
    extern_fn("elephc_sysv_message_type", "elephc_sysv")
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_output`.
fn decl_extern_elephc_sysv_output() -> Stmt {
    extern_fn("elephc_sysv_output", "elephc_sysv")
        .returns(CType::Ptr)
        .build()
}

/// Builds extern function `elephc_sysv_stat`.
fn decl_extern_elephc_sysv_stat() -> Stmt {
    extern_fn("elephc_sysv_stat", "elephc_sysv")
        .param("id", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_field`.
fn decl_extern_elephc_sysv_field() -> Stmt {
    extern_fn("elephc_sysv_field", "elephc_sysv")
        .param("field", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_set`.
fn decl_extern_elephc_sysv_set() -> Stmt {
    extern_fn("elephc_sysv_set", "elephc_sysv")
        .param("id", CType::Int)
        .param("mask", CType::Int)
        .param("uid", CType::Int)
        .param("gid", CType::Int)
        .param("mode", CType::Int)
        .param("bytes", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_sem_get`.
fn decl_extern_elephc_sysv_sem_get() -> Stmt {
    extern_fn("elephc_sysv_sem_get", "elephc_sysv")
        .param("key", CType::Int)
        .param("max", CType::Int)
        .param("permissions", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_sem_op`.
fn decl_extern_elephc_sysv_sem_op() -> Stmt {
    extern_fn("elephc_sysv_sem_op", "elephc_sysv")
        .param("id", CType::Int)
        .param("delta", CType::Int)
        .param("nowait", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_sem_remove`.
fn decl_extern_elephc_sysv_sem_remove() -> Stmt {
    extern_fn("elephc_sysv_sem_remove", "elephc_sysv")
        .param("id", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_sem_close`.
fn decl_extern_elephc_sysv_sem_close() -> Stmt {
    extern_fn("elephc_sysv_sem_close", "elephc_sysv")
        .param("id", CType::Int)
        .param("count", CType::Int)
        .returns(CType::Void)
        .build()
}

/// Builds extern function `elephc_sysv_attach`.
fn decl_extern_elephc_sysv_attach() -> Stmt {
    extern_fn("elephc_sysv_attach", "elephc_sysv")
        .param("key", CType::Int)
        .param("size", CType::Int)
        .param("permissions", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_shm`.
fn decl_extern_elephc_sysv_shm() -> Stmt {
    extern_fn("elephc_sysv_shm", "elephc_sysv")
        .param("handle", CType::Int)
        .param("key", CType::Int)
        .param("operation", CType::Int)
        .param("data", CType::Str)
        .param("len", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds extern function `elephc_sysv_shm_close`.
fn decl_extern_elephc_sysv_shm_close() -> Stmt {
    extern_fn("elephc_sysv_shm_close", "elephc_sysv")
        .param("handle", CType::Int)
        .param("remove", CType::Int)
        .returns(CType::Int)
        .build()
}

/// Builds function `ftok`.
fn decl_fn_ftok() -> Stmt {
    function("ftok")
        .param("filename", TypeExpr::Str)
        .param("project_id", TypeExpr::Str)
        .returns(TypeExpr::Int)
        .body(vec![
            s_if(
                e_binop(e_call("strlen", vec![e_var("project_id")]), BinOp::NotEq, e_int(1)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("ftok(): project_id must be a single character")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_call("strlen", vec![e_var("filename")]), BinOp::Eq, e_int(0)), BinOp::Or, e_binop(e_call("strpos", vec![e_var("filename"), e_str("\0")]), BinOp::StrictNotEq, e_bool(false))),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("ftok(): invalid filename")])),
                ],
                vec![],
                None,
            ),
            s_assign("key", e_call("elephc_sysv_ftok", vec![e_var("filename"), e_call("ord", vec![e_var("project_id")]), e_call("__elephc_sysv_basedir", vec![])])),
            s_if(
                e_binop(e_var("key"), BinOp::StrictEq, e_neg(e_int(1))),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_str("ftok(): failed to derive IPC key")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("key")),
        ])
        .build()
}

/// Builds class `SysvMessageQueue`.
fn decl_class_sysvmessagequeue() -> Stmt {
    class("SysvMessageQueue")
        .final_()
        .private_prop("id", TypeExpr::Int, None)
        .method(
            method("__construct")
                .private()
                .param("id", TypeExpr::Int)
                .body(vec![
                    s_prop_assign(e_this(), "id", e_var("id")),
                ]),
        )
        .method(
            method("__clone")
                .private(),
        )
        .method(
            method("__elephcOpen")
                .static_()
                .param("id", TypeExpr::Int)
                .returns(t_class("SysvMessageQueue"))
                .body(vec![
                    s_return(e_new("SysvMessageQueue", vec![e_var("id")])),
                ]),
        )
        .method(
            method("__elephcId")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_this_prop("id")),
                ]),
        )
        .build()
}

/// Builds function `msg_get_queue`.
fn decl_fn_msg_get_queue() -> Stmt {
    function("msg_get_queue")
        .param("key", TypeExpr::Int)
        .param_default("permissions", TypeExpr::Int, e_int(438))
        .returns(t_union(vec![t_class("SysvMessageQueue"), TypeExpr::False]))
        .body(vec![
            s_assign("id", e_call("elephc_sysv_queue", vec![e_var("key"), e_var("permissions")])),
            s_if(
                e_binop(e_var("id"), BinOp::Lt, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_str("msg_get_queue(): failed to open message queue")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_static_call("SysvMessageQueue", "__elephcOpen", vec![e_var("id")])),
        ])
        .build()
}

/// Builds function `msg_queue_exists`.
fn decl_fn_msg_queue_exists() -> Stmt {
    function("msg_queue_exists")
        .param("key", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_call("elephc_sysv_queue", vec![e_var("key"), e_neg(e_int(1))]), BinOp::GtEq, e_int(0))),
        ])
        .build()
}

/// Builds function `msg_remove_queue`.
fn decl_fn_msg_remove_queue() -> Stmt {
    function("msg_remove_queue")
        .param("queue", t_class("SysvMessageQueue"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_call("elephc_sysv_queue_remove", vec![e_method_call(e_var("queue"), "__elephcId", vec![])]), BinOp::Eq, e_int(0))),
        ])
        .build()
}

/// Builds function `msg_send`.
fn decl_fn_msg_send() -> Stmt {
    function("msg_send")
        .param("queue", t_class("SysvMessageQueue"))
        .param("message_type", TypeExpr::Int)
        .param("message", t_mixed())
        .param_default("serialize", TypeExpr::Bool, e_bool(true))
        .param_default("blocking", TypeExpr::Bool, e_bool(true))
        .param_by_ref_default("error_code", None, e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_var("serialize"),
                vec![
                    s_assign("bytes", e_call("serialize", vec![e_var("message")])),
                ],
                vec![
                (e_call("is_bool", vec![e_var("message")]), vec![
                    s_assign("bytes", e_ternary(e_var("message"), e_str("1"), e_str("0"))),
                ]),
                (e_call("is_float", vec![e_var("message")]), vec![
                    s_assign("bytes", e_call("sprintf", vec![e_str("%F"), e_var("message")])),
                ]),
                (e_binop(e_call("is_string", vec![e_var("message")]), BinOp::Or, e_call("is_int", vec![e_var("message")])), vec![
                    s_assign("bytes", e_cast(CastType::String, e_var("message"))),
                ]),
            ],
                Some(vec![
                s_throw(e_new("TypeError", vec![e_str("msg_send(): raw messages must be string, int, float or bool")])),
            ]),
            ),
            s_assign("err", e_call("elephc_sysv_send", vec![e_method_call(e_var("queue"), "__elephcId", vec![]), e_var("message_type"), e_var("bytes"), e_call("strlen", vec![e_var("bytes")]), e_cast(CastType::Int, e_var("blocking"))])),
            s_if(
                e_binop(e_var("err"), BinOp::NotEq, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_str("msg_send(): msgsnd failed: "), BinOp::Concat, e_call("elephc_sysv_error_message", vec![e_var("err")]))])),
                    s_assign("error_code", e_var("err")),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_var("err"), BinOp::Eq, e_int(0))),
        ])
        .build()
}

/// Builds function `msg_receive`.
fn decl_fn_msg_receive() -> Stmt {
    function("msg_receive")
        .param("queue", t_class("SysvMessageQueue"))
        .param("desired_message_type", TypeExpr::Int)
        .param_by_ref("received_message_type", None)
        .param("max_message_size", TypeExpr::Int)
        .param_by_ref("message", Some(t_mixed()))
        .param_default("unserialize", TypeExpr::Bool, e_bool(true))
        .param_default("flags", TypeExpr::Int, e_int(0))
        .param_by_ref_default("error_code", None, e_null())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_var("max_message_size"), BinOp::LtEq, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("msg_receive(): max_message_size must be greater than zero")])),
                ],
                vec![],
                None,
            ),
            s_assign("len", e_call("elephc_sysv_receive", vec![e_method_call(e_var("queue"), "__elephcId", vec![]), e_var("desired_message_type"), e_var("max_message_size"), e_var("flags")])),
            s_if(
                e_binop(e_var("len"), BinOp::Eq, e_neg(e_int(4294967296))),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_str("msg_receive(): MSG_EXCEPT is not supported on your system")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_var("len"), BinOp::Lt, e_int(0)),
                vec![
                    s_assign("error_code", e_neg(e_var("len"))),
                    s_assign("received_message_type", e_int(0)),
                    s_assign("message", e_bool(false)),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("bytes", e_call("__elephc_ptr_read_string", vec![e_call("elephc_sysv_output", vec![]), e_var("len")])),
            s_assign("received_message_type", e_call("elephc_sysv_message_type", vec![])),
            s_assign("error_code", e_int(0)),
            s_if(
                e_var("unserialize"),
                vec![
                    s_assign("decoded", e_bool(false)),
                    s_if(
                        e_call("__elephc_unserialize_wire_is_valid", vec![e_var("bytes"), e_var("len")]),
                        vec![
                            s_assign("decoded", e_call("unserialize", vec![e_var("bytes")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_var("decoded"), BinOp::StrictEq, e_bool(false)), BinOp::And, e_not(e_call("str_starts_with", vec![e_var("bytes"), e_str("b:0;")]))),
                        vec![
                            s_expr(e_call("__elephc_builtin_warning", vec![e_str("msg_receive(): Message corrupted")])),
                            s_assign("message", e_bool(false)),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("message", e_var("decoded")),
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_assign("message", e_var("bytes")),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Builds function `msg_stat_queue`.
fn decl_fn_msg_stat_queue() -> Stmt {
    function("msg_stat_queue")
        .param("queue", t_class("SysvMessageQueue"))
        .returns(t_union(vec![t_array(), TypeExpr::False]))
        .body(vec![
            s_if(
                e_binop(e_call("elephc_sysv_stat", vec![e_method_call(e_var("queue"), "__elephcId", vec![])]), BinOp::Lt, e_int(0)),
                vec![
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_array_assoc(vec![(e_str("msg_perm.uid"), e_call("elephc_sysv_field", vec![e_int(0)])), (e_str("msg_perm.gid"), e_call("elephc_sysv_field", vec![e_int(1)])), (e_str("msg_perm.mode"), e_call("elephc_sysv_field", vec![e_int(2)])), (e_str("msg_stime"), e_call("elephc_sysv_field", vec![e_int(3)])), (e_str("msg_rtime"), e_call("elephc_sysv_field", vec![e_int(4)])), (e_str("msg_ctime"), e_call("elephc_sysv_field", vec![e_int(5)])), (e_str("msg_qnum"), e_call("elephc_sysv_field", vec![e_int(6)])), (e_str("msg_qbytes"), e_call("elephc_sysv_field", vec![e_int(7)])), (e_str("msg_lspid"), e_call("elephc_sysv_field", vec![e_int(8)])), (e_str("msg_lrpid"), e_call("elephc_sysv_field", vec![e_int(9)]))])),
        ])
        .build()
}

/// Builds function `msg_set_queue`.
fn decl_fn_msg_set_queue() -> Stmt {
    function("msg_set_queue")
        .param("queue", t_class("SysvMessageQueue"))
        .param("data", t_array())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("mask", e_binop(e_binop(e_binop(e_ternary(e_call("isset", vec![e_index(e_var("data"), e_str("msg_perm.uid"))]), e_int(1), e_int(0)), BinOp::BitOr, e_ternary(e_call("isset", vec![e_index(e_var("data"), e_str("msg_perm.gid"))]), e_int(2), e_int(0))), BinOp::BitOr, e_ternary(e_call("isset", vec![e_index(e_var("data"), e_str("msg_perm.mode"))]), e_int(4), e_int(0))), BinOp::BitOr, e_ternary(e_call("isset", vec![e_index(e_var("data"), e_str("msg_qbytes"))]), e_int(8), e_int(0)))),
            s_return(e_binop(e_call("elephc_sysv_set", vec![e_method_call(e_var("queue"), "__elephcId", vec![]), e_var("mask"), e_cast(CastType::Int, e_null_coalesce(e_index(e_var("data"), e_str("msg_perm.uid")), e_int(0))), e_cast(CastType::Int, e_null_coalesce(e_index(e_var("data"), e_str("msg_perm.gid")), e_int(0))), e_cast(CastType::Int, e_null_coalesce(e_index(e_var("data"), e_str("msg_perm.mode")), e_int(0))), e_cast(CastType::Int, e_null_coalesce(e_index(e_var("data"), e_str("msg_qbytes")), e_int(0)))]), BinOp::Eq, e_int(0))),
        ])
        .build()
}

/// Builds class `SysvSemaphore`.
fn decl_class_sysvsemaphore() -> Stmt {
    class("SysvSemaphore")
        .final_()
        .private_prop("id", TypeExpr::Int, None)
        .private_prop("key", TypeExpr::Int, None)
        .private_prop("count", TypeExpr::Int, Some(e_int(0)))
        .private_prop("auto", TypeExpr::Bool, None)
        .method(
            method("__clone")
                .private(),
        )
        .method(
            method("__construct")
                .private()
                .param("id", TypeExpr::Int)
                .param("key", TypeExpr::Int)
                .param("auto", TypeExpr::Bool)
                .body(vec![
                    s_prop_assign(e_this(), "id", e_var("id")),
                    s_prop_assign(e_this(), "key", e_binop(e_var("key"), BinOp::BitAnd, e_int(4294967295))),
                    s_prop_assign(e_this(), "auto", e_var("auto")),
                ]),
        )
        .method(
            method("__elephcOpen")
                .static_()
                .param("id", TypeExpr::Int)
                .param("key", TypeExpr::Int)
                .param("auto", TypeExpr::Bool)
                .returns(t_class("SysvSemaphore"))
                .body(vec![
                    s_return(e_new("SysvSemaphore", vec![e_var("id"), e_var("key"), e_var("auto")])),
                ]),
        )
        .method(
            method("__elephcAcquire")
                .param("nowait", TypeExpr::Bool)
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_assign("error", e_call("elephc_sysv_sem_op", vec![e_this_prop("id"), e_neg(e_int(1)), e_cast(CastType::Int, e_var("nowait"))])),
                    s_if(
                        e_binop(e_var("error"), BinOp::NotEq, e_int(0)),
                        vec![
                            s_if(
                                e_binop(e_var("error"), BinOp::NotEq, e_const("MSG_EAGAIN")),
                                vec![
                                    s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_binop(e_str("sem_acquire(): Failed to acquire key 0x"), BinOp::Concat, e_call("dechex", vec![e_this_prop("key")])), BinOp::Concat, e_str(": ")), BinOp::Concat, e_call("elephc_sysv_error_message", vec![e_var("error")]))])),
                                ],
                                vec![],
                                None,
                            ),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "count", e_binop(e_this_prop("count"), BinOp::Add, e_int(1))),
                    s_return(e_bool(true)),
                ]),
        )
        .method(
            method("__elephcRelease")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_binop(e_this_prop("count"), BinOp::Eq, e_int(0)),
                        vec![
                            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_str("sem_release(): SysV semaphore for key 0x"), BinOp::Concat, e_call("dechex", vec![e_this_prop("key")])), BinOp::Concat, e_str(" is not currently acquired"))])),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("error", e_call("elephc_sysv_sem_op", vec![e_this_prop("id"), e_int(1), e_int(0)])),
                    s_if(
                        e_binop(e_var("error"), BinOp::NotEq, e_int(0)),
                        vec![
                            s_if(
                                e_binop(e_var("error"), BinOp::NotEq, e_const("MSG_EAGAIN")),
                                vec![
                                    s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_binop(e_str("sem_release(): Failed to release key 0x"), BinOp::Concat, e_call("dechex", vec![e_this_prop("key")])), BinOp::Concat, e_str(": ")), BinOp::Concat, e_call("elephc_sysv_error_message", vec![e_var("error")]))])),
                                ],
                                vec![],
                                None,
                            ),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "count", e_binop(e_this_prop("count"), BinOp::Sub, e_int(1))),
                    s_return(e_bool(true)),
                ]),
        )
        .method(
            method("__elephcRemove")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_assign("error", e_call("elephc_sysv_sem_remove", vec![e_this_prop("id")])),
                    s_if(
                        e_binop(e_var("error"), BinOp::Lt, e_int(0)),
                        vec![
                            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_str("sem_remove(): SysV semaphore for key 0x"), BinOp::Concat, e_call("dechex", vec![e_this_prop("key")])), BinOp::Concat, e_str(" does not (any longer) exist"))])),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("error"), BinOp::Gt, e_int(0)),
                        vec![
                            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_binop(e_str("sem_remove(): Failed for SysV semaphore for key 0x"), BinOp::Concat, e_call("dechex", vec![e_this_prop("key")])), BinOp::Concat, e_str(": ")), BinOp::Concat, e_call("elephc_sysv_error_message", vec![e_var("error")]))])),
                            s_return(e_bool(false)),
                        ],
                        vec![],
                        None,
                    ),
                    s_prop_assign(e_this(), "count", e_neg(e_int(1))),
                    s_return(e_bool(true)),
                ]),
        )
        .method(
            method("__destruct")
                .body(vec![
                    s_if(
                        e_binop(e_this_prop("auto"), BinOp::And, e_binop(e_this_prop("count"), BinOp::NotEq, e_neg(e_int(1)))),
                        vec![
                            s_expr(e_call("elephc_sysv_sem_close", vec![e_this_prop("id"), e_this_prop("count")])),
                            s_prop_assign(e_this(), "count", e_neg(e_int(1))),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .build()
}

/// Builds function `sem_get`.
fn decl_fn_sem_get() -> Stmt {
    function("sem_get")
        .param("key", TypeExpr::Int)
        .param_default("max_acquire", TypeExpr::Int, e_int(1))
        .param_default("permissions", TypeExpr::Int, e_int(438))
        .param_default("auto_release", TypeExpr::Bool, e_bool(true))
        .returns(t_union(vec![t_class("SysvSemaphore"), TypeExpr::False]))
        .body(vec![
            s_assign("id", e_call("elephc_sysv_sem_get", vec![e_var("key"), e_var("max_acquire"), e_var("permissions")])),
            s_if(
                e_binop(e_var("id"), BinOp::Lt, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_str("sem_get(): failed to open semaphore set")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_static_call("SysvSemaphore", "__elephcOpen", vec![e_var("id"), e_var("key"), e_var("auto_release")])),
        ])
        .build()
}

/// Builds function `sem_acquire`.
fn decl_fn_sem_acquire() -> Stmt {
    function("sem_acquire")
        .param("semaphore", t_class("SysvSemaphore"))
        .param_default("non_blocking", TypeExpr::Bool, e_bool(false))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_method_call(e_var("semaphore"), "__elephcAcquire", vec![e_var("non_blocking")])),
        ])
        .build()
}

/// Builds function `sem_release`.
fn decl_fn_sem_release() -> Stmt {
    function("sem_release")
        .param("semaphore", t_class("SysvSemaphore"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_method_call(e_var("semaphore"), "__elephcRelease", vec![])),
        ])
        .build()
}

/// Builds function `sem_remove`.
fn decl_fn_sem_remove() -> Stmt {
    function("sem_remove")
        .param("semaphore", t_class("SysvSemaphore"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_method_call(e_var("semaphore"), "__elephcRemove", vec![])),
        ])
        .build()
}

/// Builds class `SysvSharedMemory`.
fn decl_class_sysvsharedmemory() -> Stmt {
    class("SysvSharedMemory")
        .final_()
        .private_prop("handle", TypeExpr::Int, None)
        .method(
            method("__construct")
                .private()
                .param("handle", TypeExpr::Int)
                .body(vec![
                    s_prop_assign(e_this(), "handle", e_var("handle")),
                ]),
        )
        .method(
            method("__clone")
                .private(),
        )
        .method(
            method("__elephcOpen")
                .static_()
                .param("handle", TypeExpr::Int)
                .returns(t_class("SysvSharedMemory"))
                .body(vec![
                    s_return(e_new("SysvSharedMemory", vec![e_var("handle")])),
                ]),
        )
        .method(
            method("__elephcId")
                .returns(TypeExpr::Int)
                .body(vec![
                    s_if(
                        e_binop(e_this_prop("handle"), BinOp::LtEq, e_int(0)),
                        vec![
                            s_throw(e_new("Error", vec![e_str("Shared memory block has already been destroyed")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_this_prop("handle")),
                ]),
        )
        .method(
            method("__elephcDetach")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_assign("rc", e_call("elephc_sysv_shm_close", vec![e_method_call(e_this(), "__elephcId", vec![]), e_int(0)])),
                    s_prop_assign(e_this(), "handle", e_int(0)),
                    s_return(e_binop(e_var("rc"), BinOp::Eq, e_int(0))),
                ]),
        )
        .method(
            method("__destruct")
                .body(vec![
                    s_if(
                        e_binop(e_this_prop("handle"), BinOp::Gt, e_int(0)),
                        vec![
                            s_expr(e_method_call(e_this(), "__elephcDetach", vec![])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .build()
}

/// Builds function `shm_attach`.
fn decl_fn_shm_attach() -> Stmt {
    function("shm_attach")
        .param("key", TypeExpr::Int)
        .param_default("size", t_nullable(TypeExpr::Int), e_null())
        .param_default("permissions", TypeExpr::Int, e_int(438))
        .returns(t_union(vec![t_class("SysvSharedMemory"), TypeExpr::False]))
        .body(vec![
            s_assign("length", e_null_coalesce(e_var("size"), e_call("__elephc_sysv_init_mem", vec![]))),
            s_if(
                e_binop(e_var("length"), BinOp::LtEq, e_int(0)),
                vec![
                    s_throw(e_new("ValueError", vec![e_str("shm_attach(): size must be greater than zero")])),
                ],
                vec![],
                None,
            ),
            s_assign("handle", e_call("elephc_sysv_attach", vec![e_var("key"), e_var("length"), e_var("permissions")])),
            s_if(
                e_binop(e_var("handle"), BinOp::Lt, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_str("shm_attach(): failed to attach shared memory")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_static_call("SysvSharedMemory", "__elephcOpen", vec![e_var("handle")])),
        ])
        .build()
}

/// Builds function `shm_detach`.
fn decl_fn_shm_detach() -> Stmt {
    function("shm_detach")
        .param("shm", t_class("SysvSharedMemory"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_method_call(e_var("shm"), "__elephcDetach", vec![])),
        ])
        .build()
}

/// Builds function `shm_remove`.
fn decl_fn_shm_remove() -> Stmt {
    function("shm_remove")
        .param("shm", t_class("SysvSharedMemory"))
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("result", e_call("elephc_sysv_shm_close", vec![e_method_call(e_var("shm"), "__elephcId", vec![]), e_int(1)])),
            s_if(
                e_binop(e_var("result"), BinOp::Gt, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_call("__elephc_ptr_read_string", vec![e_call("elephc_sysv_output", vec![]), e_var("result")])])),
                ],
                vec![],
                None,
            ),
            s_return(e_binop(e_var("result"), BinOp::Eq, e_int(0))),
        ])
        .build()
}

/// Builds function `shm_has_var`.
fn decl_fn_shm_has_var() -> Stmt {
    function("shm_has_var")
        .param("shm", t_class("SysvSharedMemory"))
        .param("key", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_return(e_binop(e_call("elephc_sysv_shm", vec![e_method_call(e_var("shm"), "__elephcId", vec![]), e_var("key"), e_int(0), e_str(""), e_int(0)]), BinOp::Eq, e_int(1))),
        ])
        .build()
}

/// Builds function `shm_get_var`.
fn decl_fn_shm_get_var() -> Stmt {
    function("shm_get_var")
        .param("shm", t_class("SysvSharedMemory"))
        .param("key", TypeExpr::Int)
        .returns(t_mixed())
        .body(vec![
            s_assign("len", e_call("elephc_sysv_shm", vec![e_method_call(e_var("shm"), "__elephcId", vec![]), e_var("key"), e_int(1), e_str(""), e_int(0)])),
            s_if(
                e_binop(e_var("len"), BinOp::Lt, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_str("shm_get_var(): Variable key "), BinOp::Concat, e_var("key")), BinOp::Concat, e_str(" doesn't exist"))])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_assign("bytes", e_call("__elephc_ptr_read_string", vec![e_call("elephc_sysv_output", vec![]), e_var("len")])),
            s_assign("value", e_bool(false)),
            s_if(
                e_call("__elephc_unserialize_wire_is_valid", vec![e_var("bytes"), e_var("len")]),
                vec![
                    s_assign("value", e_call("unserialize", vec![e_var("bytes")])),
                ],
                vec![],
                None,
            ),
            s_if(
                e_binop(e_binop(e_var("value"), BinOp::StrictEq, e_bool(false)), BinOp::And, e_not(e_call("str_starts_with", vec![e_var("bytes"), e_str("b:0;")]))),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_str("shm_get_var(): Variable data in shared memory is corrupted")])),
                ],
                vec![],
                None,
            ),
            s_return(e_var("value")),
        ])
        .build()
}

/// Builds function `shm_put_var`.
fn decl_fn_shm_put_var() -> Stmt {
    function("shm_put_var")
        .param("shm", t_class("SysvSharedMemory"))
        .param("key", TypeExpr::Int)
        .param("value", t_mixed())
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("bytes", e_call("serialize", vec![e_var("value")])),
            s_if(
                e_binop(e_call("elephc_sysv_shm", vec![e_method_call(e_var("shm"), "__elephcId", vec![]), e_var("key"), e_int(3), e_var("bytes"), e_call("strlen", vec![e_var("bytes")])]), BinOp::Lt, e_int(0)),
                vec![
                    s_expr(e_call("__elephc_builtin_warning", vec![e_str("shm_put_var(): Not enough shared memory left")])),
                    s_return(e_bool(false)),
                ],
                vec![],
                None,
            ),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Builds function `shm_remove_var`.
fn decl_fn_shm_remove_var() -> Stmt {
    function("shm_remove_var")
        .param("shm", t_class("SysvSharedMemory"))
        .param("key", TypeExpr::Int)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_if(
                e_binop(e_call("elephc_sysv_shm", vec![e_method_call(e_var("shm"), "__elephcId", vec![]), e_var("key"), e_int(2), e_str(""), e_int(0)]), BinOp::Eq, e_int(0)),
                vec![
                    s_return(e_bool(true)),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("__elephc_builtin_warning", vec![e_binop(e_binop(e_str("shm_remove_var(): Variable key "), BinOp::Concat, e_var("key")), BinOp::Concat, e_str(" doesn't exist"))])),
            s_return(e_bool(false)),
        ])
        .build()
}

/// Builds every class, function and extern of the three modules.
pub(super) fn declarations() -> Program {
    prelude_declarations(SourceMode::Internal, || {
        vec![
            decl_extern_elephc_unserialize_wire_is_valid(),
            decl_extern_elephc_sysv_error_message(),
            decl_extern_elephc_sysv_ftok(),
            decl_extern_elephc_sysv_queue(),
            decl_extern_elephc_sysv_queue_remove(),
            decl_extern_elephc_sysv_send(),
            decl_extern_elephc_sysv_receive(),
            decl_extern_elephc_sysv_message_type(),
            decl_extern_elephc_sysv_output(),
            decl_extern_elephc_sysv_stat(),
            decl_extern_elephc_sysv_field(),
            decl_extern_elephc_sysv_set(),
            decl_extern_elephc_sysv_sem_get(),
            decl_extern_elephc_sysv_sem_op(),
            decl_extern_elephc_sysv_sem_remove(),
            decl_extern_elephc_sysv_sem_close(),
            decl_extern_elephc_sysv_attach(),
            decl_extern_elephc_sysv_shm(),
            decl_extern_elephc_sysv_shm_close(),
            decl_fn_ftok(),
            decl_class_sysvmessagequeue(),
            decl_fn_msg_get_queue(),
            decl_fn_msg_queue_exists(),
            decl_fn_msg_remove_queue(),
            decl_fn_msg_send(),
            decl_fn_msg_receive(),
            decl_fn_msg_stat_queue(),
            decl_fn_msg_set_queue(),
            decl_class_sysvsemaphore(),
            decl_fn_sem_get(),
            decl_fn_sem_acquire(),
            decl_fn_sem_release(),
            decl_fn_sem_remove(),
            decl_class_sysvsharedmemory(),
            decl_fn_shm_attach(),
            decl_fn_shm_detach(),
            decl_fn_shm_remove(),
            decl_fn_shm_has_var(),
            decl_fn_shm_get_var(),
            decl_fn_shm_put_var(),
            decl_fn_shm_remove_var(),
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
            include_str!("../../tests/fixtures/preludes/sysv.php"),
            SourceMode::Internal,
        );
    }
}
