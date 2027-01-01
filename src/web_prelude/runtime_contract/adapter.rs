//! Purpose:
//! Builds the `Elephc\Web` classes that implement the runtime contract over the `--web` server,
//! their helper functions and the server symbols they call, as AST.
//!
//! Called from:
//! - `crate::web_prelude::runtime_contract::declarations()`.
//!
//! Key details:
//! - Every native call of the contract lives here.
//! - The PHP form in `tests/fixtures/web-runtime-contract/adapter.php` is the reference the
//!   parity test compares these nodes with. Change both together.

use crate::parser::ast::{BinOp, CType, Stmt, TypeExpr};
use crate::synthetic_class::{
    class, e_array, e_array_assoc, e_binop, e_bool, e_call, e_float, e_index, e_instance_of,
    e_int, e_method_call, e_neg, e_new, e_new_fq, e_not, e_null, e_null_coalesce,
    e_self_static_prop, e_static_call, e_str, e_var, extern_fn, function, method,
    s_array_assign, s_assign, s_expr, s_foreach, s_if, s_namespace, s_return,
    s_self_static_prop_array_assign, s_throw, s_try, t_array, t_class, t_nullable,
};

/// Builds the `Elephc\Web` namespace.
pub(super) fn namespace() -> Stmt {
    s_namespace(
        "Elephc\\Web",
        vec![
            background_worker(),
            background_worker_context(),
            snapshot_store(),
            snapshot_not_found_exception(),
        ],
    )
}

/// Builds the global functions the classes and the server call.
pub(super) fn functions() -> Vec<Stmt> {
    vec![background_main(), check_runtime_name(), snapshot_copy()]
}

/// Declares the server symbols the adapter calls.
pub(super) fn externs() -> Vec<Stmt> {
    vec![
        extern_fn("elephc_web_background_register", "elephc_web")
            .param("name", CType::Str)
            .param("run", CType::Callable)
            .returns(CType::Int)
            .build(),
        extern_fn("elephc_web_background_ready", "elephc_web").returns(CType::Void).build(),
        extern_fn("elephc_web_background_running", "elephc_web").returns(CType::Int).build(),
        extern_fn("elephc_web_background_wait", "elephc_web")
            .param("seconds", CType::Float)
            .returns(CType::Int)
            .build(),
        extern_fn("elephc_web_snapshot_version", "elephc_web")
            .param("name", CType::Str)
            .returns(CType::Int)
            .build(),
        extern_fn("elephc_web_snapshot_stage", "elephc_web")
            .param("len", CType::Int)
            .returns(CType::Ptr)
            .build(),
        extern_fn("elephc_web_snapshot_publish", "elephc_web")
            .param("name", CType::Str)
            .returns(CType::Int)
            .build(),
        extern_fn("elephc_web_snapshot_load", "elephc_web")
            .param("name", CType::Str)
            .returns(CType::Int)
            .build(),
        extern_fn("elephc_web_snapshot_ptr", "elephc_web").returns(CType::Ptr).build(),
        extern_fn("elephc_web_snapshot_len", "elephc_web").returns(CType::Int).build(),
        extern_fn("elephc_web_snapshot_release", "elephc_web").returns(CType::Void).build(),
    ]
}

/// `BackgroundWorker`: registers the background workers of this server, from the
/// `opcache.preload` file. `execute()` runs one of them in its own process.
fn background_worker() -> Stmt {
    class("BackgroundWorker")
        .final_()
        .private_static_prop("workers", t_array(), Some(e_array(vec![])))
        .method(
            method("register")
                .static_()
                .param("name", TypeExpr::Str)
                .param("worker", t_class("\\Elephc\\Worker\\WorkerInterface"))
                .returns(TypeExpr::Void)
                .body(vec![
                    s_expr(e_call("\\__elephc_web_check_runtime_name", vec![e_var("name")])),
                    s_assign("slot", e_call("\\elephc_web_background_register", vec![e_var("name"), e_str("__elephc_web_background_main")])),
                    s_if(
                        e_binop(e_var("slot"), BinOp::StrictEq, e_neg(e_int(1))),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("Background workers are registered in the opcache.preload file, before the server starts")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("slot"), BinOp::StrictEq, e_neg(e_int(2))),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_binop(e_binop(e_str("Background worker '"), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("' is already registered"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("slot"), BinOp::StrictEq, e_neg(e_int(4))),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("Too many background workers")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("slot"), BinOp::Lt, e_int(0)),
                        vec![
                            s_throw(e_new_fq("RuntimeException", vec![e_str("Cannot reserve the shared memory of the background workers")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_self_static_prop_array_assign("workers", e_var("slot"), e_var("worker")),
                ]),
        )
        .method(
            method("execute")
                .static_()
                .param("slot", TypeExpr::Int)
                .returns(TypeExpr::Void)
                .body(vec![
                    s_assign("worker", e_null_coalesce(e_index(e_self_static_prop("workers"), e_var("slot")), e_null())),
                    s_if(
                        e_instance_of(e_var("worker"), "\\Elephc\\Worker\\WorkerInterface"),
                        vec![
                            s_expr(e_method_call(e_var("worker"), "run", vec![e_new("BackgroundWorkerContext", vec![])])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .build()
}

/// `BackgroundWorkerContext`: the server's side of a running background worker.
fn background_worker_context() -> Stmt {
    class("BackgroundWorkerContext")
        .final_()
        .implements("\\Elephc\\Worker\\WorkerContextInterface")
        .method(
            method("ready")
                .returns(TypeExpr::Void)
                .body(vec![
                    s_expr(e_call("\\elephc_web_background_ready", vec![])),
                ]),
        )
        .method(
            method("isRunning")
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_return(e_binop(e_call("\\elephc_web_background_running", vec![]), BinOp::StrictEq, e_int(1))),
                ]),
        )
        .method(
            method("wait")
                .param_default("seconds", t_nullable(TypeExpr::Float), e_null())
                .returns(TypeExpr::Bool)
                .body(vec![
                    s_if(
                        e_binop(e_binop(e_var("seconds"), BinOp::StrictNotEq, e_null()), BinOp::And, e_not(e_binop(e_var("seconds"), BinOp::GtEq, e_float(0.0)))),
                        vec![
                            s_throw(e_new_fq("InvalidArgumentException", vec![e_str("The delay must not be negative")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_return(e_binop(e_call("\\elephc_web_background_wait", vec![e_null_coalesce(e_var("seconds"), e_neg(e_float(1.0)))]), BinOp::StrictEq, e_int(1))),
                ]),
        )
        .build()
}

/// `SnapshotStore`: snapshots shared by the master, the background workers and the HTTP
/// workers. The static properties keep the version this process decoded last for each name.
fn snapshot_store() -> Stmt {
    class("SnapshotStore")
        .final_()
        .implements("\\Elephc\\Snapshot\\SnapshotPublisherInterface")
        .implements("\\Elephc\\Snapshot\\SnapshotReaderInterface")
        .private_static_prop("versions", t_array(), Some(e_array(vec![])))
        .private_static_prop("values", t_array(), Some(e_array(vec![])))
        .method(
            method("publish")
                .param("name", TypeExpr::Str)
                .param("values", t_array())
                .returns(TypeExpr::Void)
                .body(vec![
                    s_expr(e_call("\\__elephc_web_check_runtime_name", vec![e_var("name")])),
                    s_assign("bytes", e_call("\\serialize", vec![e_call("\\__elephc_web_snapshot_copy", vec![e_var("values"), e_int(0)])])),
                    s_expr(e_call("\\__elephc_ptr_write_string", vec![e_call("\\elephc_web_snapshot_stage", vec![e_call("\\strlen", vec![e_var("bytes")])]), e_var("bytes")])),
                    s_assign("result", e_call("\\elephc_web_snapshot_publish", vec![e_var("name")])),
                    s_if(
                        e_binop(e_var("result"), BinOp::StrictEq, e_neg(e_int(1))),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("Snapshots need a background worker, or a first publication in the opcache.preload file")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("result"), BinOp::StrictEq, e_neg(e_int(2))),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_binop(e_binop(e_str("Another process already publishes snapshot '"), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("'"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("result"), BinOp::StrictEq, e_neg(e_int(3))),
                        vec![
                            s_throw(e_new_fq("LogicException", vec![e_str("Too many snapshots")])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("result"), BinOp::StrictEq, e_neg(e_int(4))),
                        vec![
                            s_throw(e_new_fq("InvalidArgumentException", vec![e_binop(e_binop(e_str("Snapshot '"), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("' is too large"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("result"), BinOp::Lt, e_int(0)),
                        vec![
                            s_throw(e_new_fq("RuntimeException", vec![e_binop(e_binop(e_str("Cannot write snapshot '"), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("'"))])),
                        ],
                        vec![],
                        None,
                    ),
                ]),
        )
        .method(
            method("get")
                .param("name", TypeExpr::Str)
                .returns(t_array())
                .body(vec![
                    s_expr(e_call("\\__elephc_web_check_runtime_name", vec![e_var("name")])),
                    s_assign("version", e_call("\\elephc_web_snapshot_version", vec![e_var("name")])),
                    s_if(
                        e_binop(e_binop(e_binop(e_var("version"), BinOp::Gt, e_int(0)), BinOp::And, e_call("isset", vec![e_index(e_self_static_prop("versions"), e_var("name"))])), BinOp::And, e_binop(e_index(e_self_static_prop("versions"), e_var("name")), BinOp::StrictEq, e_var("version"))),
                        vec![
                            s_assign("cached", e_index(e_self_static_prop("values"), e_var("name"))),
                            s_if(
                                e_call("\\is_array", vec![e_var("cached")]),
                                vec![
                                    s_return(e_var("cached")),
                                ],
                                vec![],
                                None,
                            ),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("version", e_call("\\elephc_web_snapshot_load", vec![e_var("name")])),
                    s_if(
                        e_binop(e_var("version"), BinOp::StrictEq, e_int(0)),
                        vec![
                            s_throw(e_new("SnapshotNotFoundException", vec![e_binop(e_binop(e_str("No process published snapshot '"), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("'"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_if(
                        e_binop(e_var("version"), BinOp::Lt, e_int(0)),
                        vec![
                            s_throw(e_new_fq("RuntimeException", vec![e_binop(e_binop(e_str("Cannot read snapshot '"), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("'"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_assign("bytes", e_call("\\__elephc_ptr_read_string", vec![e_call("\\elephc_web_snapshot_ptr", vec![]), e_call("\\elephc_web_snapshot_len", vec![])])),
                    s_expr(e_call("\\elephc_web_snapshot_release", vec![])),
                    s_assign("values", e_call("\\unserialize", vec![e_var("bytes"), e_array_assoc(vec![(e_str("allowed_classes"), e_bool(false))])])),
                    s_if(
                        e_not(e_call("\\is_array", vec![e_var("values")])),
                        vec![
                            s_throw(e_new_fq("RuntimeException", vec![e_binop(e_binop(e_str("Cannot decode snapshot '"), BinOp::Concat, e_var("name")), BinOp::Concat, e_str("'"))])),
                        ],
                        vec![],
                        None,
                    ),
                    s_self_static_prop_array_assign("values", e_var("name"), e_var("values")),
                    s_self_static_prop_array_assign("versions", e_var("name"), e_var("version")),
                    s_return(e_var("values")),
                ]),
        )
        .build()
}

/// `SnapshotNotFoundException`: thrown by `SnapshotStore::get()` for an unpublished name.
fn snapshot_not_found_exception() -> Stmt {
    class("SnapshotNotFoundException")
        .final_()
        .extends("\\RuntimeException")
        .implements("\\Elephc\\Snapshot\\SnapshotNotFoundExceptionInterface")
        .build()
}

/// `__elephc_web_background_main()`: entry point of a background worker process, called by the
/// server after it forks.
fn background_main() -> Stmt {
    function("__elephc_web_background_main")
        .param("slot", TypeExpr::Int)
        .returns(TypeExpr::Int)
        .body(vec![
            s_try(vec![
                s_expr(e_static_call("\\Elephc\\Web\\BackgroundWorker", "execute", vec![e_var("slot")])),
            ], vec![
                (vec!["\\Throwable"], Some("error"), vec![
                    s_expr(e_call("error_log", vec![e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_binop(e_str("elephc-web: background worker: "), BinOp::Concat, e_call("get_class", vec![e_var("error")])), BinOp::Concat, e_str(": ")), BinOp::Concat, e_method_call(e_var("error"), "getMessage", vec![])), BinOp::Concat, e_str(" at ")), BinOp::Concat, e_method_call(e_var("error"), "getFile", vec![])), BinOp::Concat, e_str(":")), BinOp::Concat, e_method_call(e_var("error"), "getLine", vec![]))])),
                    s_return(e_int(1)),
                ]),
            ], None),
            s_return(e_int(0)),
        ])
        .build()
}

/// `__elephc_web_check_runtime_name()`: refuses a worker or snapshot name the server cannot
/// store.
fn check_runtime_name() -> Stmt {
    function("__elephc_web_check_runtime_name")
        .param("name", TypeExpr::Str)
        .returns(TypeExpr::Void)
        .body(vec![
            s_if(
                e_binop(e_binop(e_binop(e_var("name"), BinOp::StrictEq, e_str("")), BinOp::Or, e_binop(e_call("strlen", vec![e_var("name")]), BinOp::Gt, e_int(128))), BinOp::Or, e_call("str_contains", vec![e_var("name"), e_str("\0")])),
                vec![
                    s_throw(e_new_fq("InvalidArgumentException", vec![e_str("A name must have 1 to 128 bytes and no NUL byte")])),
                ],
                vec![],
                None,
            ),
        ])
        .build()
}

/// `__elephc_web_snapshot_copy()`: copies values without their references, refusing what
/// another process cannot read.
fn snapshot_copy() -> Stmt {
    function("__elephc_web_snapshot_copy")
        .param("values", t_array())
        .param("depth", TypeExpr::Int)
        .returns(t_array())
        .body(vec![
            s_if(
                e_binop(e_var("depth"), BinOp::Gt, e_int(128)),
                vec![
                    s_throw(e_new_fq("InvalidArgumentException", vec![e_str("A snapshot must not nest more than 128 arrays")])),
                ],
                vec![],
                None,
            ),
            s_assign("copy", e_array(vec![])),
            s_foreach(e_var("values"), Some("key"), "value", vec![
                s_if(
                    e_call("is_array", vec![e_var("value")]),
                    vec![
                        s_array_assign("copy", e_var("key"), e_call("__elephc_web_snapshot_copy", vec![e_var("value"), e_binop(e_var("depth"), BinOp::Add, e_int(1))])),
                    ],
                    vec![
                    (e_binop(e_binop(e_var("value"), BinOp::StrictEq, e_null()), BinOp::Or, e_call("is_scalar", vec![e_var("value")])), vec![
                        s_array_assign("copy", e_var("key"), e_var("value")),
                    ]),
                ],
                    Some(vec![
                    s_throw(e_new_fq("InvalidArgumentException", vec![e_binop(e_binop(e_str("A snapshot holds null, scalars and arrays only, "), BinOp::Concat, e_call("gettype", vec![e_var("value")])), BinOp::Concat, e_str(" given"))])),
                ]),
                ),
            ]),
            s_return(e_var("copy")),
        ])
        .build()
}
