//! Purpose:
//! Builds the native side of the application lifecycle as AST: the `Elephc\Web\Worker` registry
//! and the callbacks the server runs around bootstrap, requests and shutdown.
//!
//! Called from:
//! - `super::declarations()`.
//!
//! Key details:
//! - `tests/fixtures/preludes/web_application_adapter.php` is the commented PHP reference: a parity test keeps both equal.

use crate::parser::ast::{BinOp, CastType, Stmt, TypeExpr};
use crate::synthetic_class::*;

/// Builds class `Worker`.
fn decl_class_worker() -> Stmt {
    class("Worker")
        .final_()
        .private_static_prop("application", t_nullable(t_class("WorkerApplication")), Some(e_null()))
        .private_static_prop("booted", TypeExpr::Bool, Some(e_bool(false)))
        .private_static_prop("stopped", TypeExpr::Bool, Some(e_bool(false)))
        .private_static_prop("bootstrapping", TypeExpr::Bool, Some(e_bool(false)))
        .method(
            method("beginBootstrap")
                .static_()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_self_static_prop("booted"), BinOp::Or, e_self_static_prop("stopped")), BinOp::Or, e_self_static_prop("bootstrapping")),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("Invalid application bootstrap phase")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_self_static_prop_assign("bootstrapping", e_bool(true)),
                ]),
        )
        .method(
            method("register")
                .static_()
                .param("application", t_class("WorkerApplication"))
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_not(e_self_static_prop("bootstrapping")),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("Application registration requires the worker bootstrap")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_binop(e_binop(e_self_static_prop("application"), BinOp::StrictNotEq, e_null()), BinOp::Or, e_self_static_prop("booted")), BinOp::Or, e_self_static_prop("stopped")),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("A worker application is already registered")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_self_static_prop_assign("application", e_var("application")),
                ]),
        )
        .method(
            method("completeBootstrap")
                .static_()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_binop(e_not(e_self_static_prop("bootstrapping")), BinOp::Or, e_binop(e_call("\\elephc_web_application_phase", vec![]), BinOp::StrictNotEq, e_int(1))),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("Invalid application bootstrap commit phase")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_self_static_prop("application"), BinOp::StrictEq, e_null()),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("Bootstrap did not register a worker application")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_self_static_prop_assign("booted", e_bool(true)),
                    s_self_static_prop_assign("bootstrapping", e_bool(false)),
                ]),
        )
        .method(
            method("ready")
                .static_()
                .returns(TypeExpr::Int)
                .body(vec![
                    s_return(e_ternary(e_self_static_prop("booted"), e_int(1), e_int(0))),
                ]),
        )
        .method(
            method("dispatch")
                .static_()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_assign("application", e_self_static_prop("application")),
                    s_if(
                        e_binop(e_binop(e_not(e_self_static_prop("booted")), BinOp::Or, e_self_static_prop("stopped")), BinOp::Or, e_binop(e_var("application"), BinOp::StrictEq, e_null())),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("No active worker application")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("application"), BinOp::StrictNotEq, e_null()),
                        vec![
                            s_assign("request", e_new("Request", vec![e_call("\\elephc_web_method", vec![]), e_call("\\elephc_web_uri", vec![]), e_call("\\elephc_web_path", vec![]), e_cast(CastType::String, e_call("\\file_get_contents", vec![e_str("php://input")]))])),
                            s_expr(e_method_call(e_var("application"), "handle", vec![e_var("request")])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("stop")
                .static_()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_self_static_prop("stopped"),
                        vec![
                            s_return_void(),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_call("\\elephc_web_application_phase", vec![]), BinOp::StrictNotEq, e_int(3)),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("Application shutdown requires worker termination")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_self_static_prop_assign("stopped", e_bool(true)),
                    s_self_static_prop_assign("bootstrapping", e_bool(false)),
                    s_assign("booted", e_self_static_prop("booted")),
                    s_self_static_prop_assign("booted", e_bool(false)),
                    s_assign("application", e_self_static_prop("application")),
                    s_self_static_prop_assign("application", e_null()),
                    s_if(
                        e_binop(e_var("booted"), BinOp::And, e_binop(e_var("application"), BinOp::StrictNotEq, e_null())),
                        vec![
                            s_expr(e_method_call(e_var("application"), "shutdown", vec![])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("failBootstrap")
                .static_()
                .returns(TypeExpr::Void)
                .body(vec![
                    s_if(
                        e_binop(e_call("\\elephc_web_application_phase", vec![]), BinOp::GtEq, e_int(2)),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("Cannot fail a committed worker application")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_self_static_prop_assign("booted", e_bool(false)),
                    s_self_static_prop_assign("bootstrapping", e_bool(false)),
                ]),
        )
        .build()
}

/// Builds function `__elephc_web_application_bootstrap_failure`.
fn decl_fn_elephc_web_application_bootstrap_failure() -> Stmt {
    function("__elephc_web_application_bootstrap_failure")
        .param("error", t_class("\\Throwable"))
        .returns(TypeExpr::Void)
        .body(vec![
            s_expr(e_static_call("\\Elephc\\Web\\Worker", "failBootstrap", vec![])),
            s_expr(e_call("error_log", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("elephc-web: bootstrap "), BinOp::Concat, e_call("get_class", vec![e_var("error")])), BinOp::Concat, e_str(": ")), BinOp::Concat, e_method_call(e_var("error"), "getMessage", vec![])), BinOp::Concat, e_str(" at ")), BinOp::Concat, e_method_call(e_var("error"), "getFile", vec![])), BinOp::Concat, e_str(":")), BinOp::Concat, e_method_call(e_var("error"), "getLine", vec![]))])),
        ])
        .build()
}

/// Builds function `__elephc_web_application_bootstrap_prepare`.
fn decl_fn_elephc_web_application_bootstrap_prepare() -> Stmt {
    function("__elephc_web_application_bootstrap_prepare")
        .returns(TypeExpr::Void)
        .body(vec![
            s_assign("_ENV", e_array(vec![])),
            s_assign("_SERVER", e_array(vec![])),
            s_foreach(e_call("getenv", vec![]), Some("key"), "value", vec![
                s_array_assign("_ENV", e_var("key"), e_var("value")),
                s_array_assign("_SERVER", e_var("key"), e_var("value")),
            ]),
            s_assign("_GET", e_array(vec![])),
            s_assign("_POST", e_array(vec![])),
            s_assign("_COOKIE", e_array(vec![])),
            s_assign("_REQUEST", e_array(vec![])),
            s_assign("_FILES", e_array(vec![])),
            s_assign("_SESSION", e_array(vec![])),
        ])
        .build()
}

/// Builds function `__elephc_web_application_context_option`.
fn decl_fn_elephc_web_application_context_option() -> Stmt {
    function("__elephc_web_application_context_option")
        .param("wrapper", TypeExpr::Str)
        .param("option", TypeExpr::Str)
        .param("value", TypeExpr::Str)
        .returns(TypeExpr::Bool)
        .body(vec![
            s_assign("options", e_call("stream_context_get_options", vec![e_call("stream_context_get_default", vec![])])),
            s_assign("next", e_array(vec![])),
            s_assign("replaced", e_bool(false)),
            s_foreach(e_var("options"), Some("name"), "settings", vec![
                s_if(
                    e_binop(e_var("name"), BinOp::StrictEq, e_var("wrapper")),
                    vec![
                        s_assign("updated", e_array(vec![])),
                        s_foreach(e_var("settings"), Some("key"), "previous", vec![
                            s_if(
                                e_binop(e_var("key"), BinOp::StrictNotEq, e_var("option")),
                                vec![
                                    s_array_assign("updated", e_var("key"), e_var("previous")),
                                ],
                                vec![],
                                None,
                            ),
                        ]),
                        s_array_assign("updated", e_var("option"), e_var("value")),
                        s_array_assign("next", e_var("name"), e_var("updated")),
                        s_assign("replaced", e_bool(true)),
                    ],
                    vec![],
                    Some(vec![
                    s_array_assign("next", e_var("name"), e_var("settings")),
                ]),
                ),
            ]),
            s_if(
                e_not(e_var("replaced")),
                vec![
                    s_array_assign("next", e_var("wrapper"), e_array_assoc(vec![(e_var("option"), e_var("value"))])),
                ],
                vec![],
                None,
            ),
            s_expr(e_call("stream_context_set_option", vec![e_call("stream_context_get_default", vec![]), e_var("next")])),
            s_return(e_bool(true)),
        ])
        .build()
}

/// Builds function `__elephc_web_application_ready`.
fn decl_fn_elephc_web_application_ready() -> Stmt {
    function("__elephc_web_application_ready")
        .returns(TypeExpr::Int)
        .body(vec![
            s_return(e_static_call("\\Elephc\\Web\\Worker", "ready", vec![])),
        ])
        .build()
}

/// Builds function `__elephc_web_application_request`.
fn decl_fn_elephc_web_application_request() -> Stmt {
    function("__elephc_web_application_request")
        .returns(TypeExpr::Void)
        .body(vec![
            s_try(vec![
                s_expr(e_call("elephc_web_application_request_begin", vec![])),
                s_expr(e_call("__elephc_web_prepare_request", vec![])),
                s_expr(e_call("\\__elephc_web_filter_request_hook", vec![])),
                s_expr(e_static_call("\\Elephc\\Web\\Worker", "dispatch", vec![])),
            ], vec![
                (vec!["\\Throwable"], None, vec![
                    s_expr(e_call("elephc_web_handle_uncaught_exception", vec![])),
                ]),
            ], Some(vec![
                s_try(vec![
                    s_if(
                        e_binop(e_binop(e_call("elephc_web_session_get_status", vec![]), BinOp::StrictEq, e_const("PHP_SESSION_ACTIVE")), BinOp::And, e_static_prop("\\__ElephcSessionState", "shutdown")),
                        vec![
                            s_expr(e_call("session_write_close", vec![])),
                        ],
                        vec![],
                        None,
                    ),
                ], vec![
                    (vec!["\\Throwable"], None, vec![
                        s_expr(e_call("elephc_web_handle_uncaught_exception", vec![])),
                    ]),
                ], None),
                s_try(vec![
                    s_expr(e_call("elephc_web_application_request_end", vec![])),
                ], vec![
                    (vec!["\\Throwable"], None, vec![
                        s_expr(e_call("elephc_web_handle_uncaught_exception", vec![])),
                    ]),
                ], None),
            ])),
        ])
        .build()
}

/// Builds function `__elephc_web_application_shutdown`.
fn decl_fn_elephc_web_application_shutdown() -> Stmt {
    function("__elephc_web_application_shutdown")
        .returns(TypeExpr::Void)
        .body(vec![
            s_try(vec![
                s_expr(e_static_call("\\Elephc\\Web\\Worker", "stop", vec![])),
            ], vec![
                (vec!["\\Throwable"], None, vec![
                    s_expr(e_call("error_log", vec![e_str("elephc-web: application shutdown failed")])),
                ]),
            ], Some(vec![
                s_try(vec![
                    s_expr(e_call("elephc_web_application_shutdown_cleanup", vec![])),
                ], vec![
                    (vec!["\\Throwable"], None, vec![
                        s_expr(e_call("error_log", vec![e_str("elephc-web: application cleanup failed")])),
                    ]),
                ], None),
            ])),
        ])
        .build()
}

/// Builds the worker registry inside its namespace.
pub(super) fn namespace() -> Stmt {
    s_namespace("Elephc\\Web", vec![decl_class_worker()])
}

/// Builds the global functions generated callbacks and the bootstrap call.
pub(super) fn functions() -> Vec<Stmt> {
    vec![
        decl_fn_elephc_web_application_bootstrap_failure(),
        decl_fn_elephc_web_application_bootstrap_prepare(),
        decl_fn_elephc_web_application_context_option(),
        decl_fn_elephc_web_application_ready(),
        decl_fn_elephc_web_application_request(),
        decl_fn_elephc_web_application_shutdown(),
    ]
}
