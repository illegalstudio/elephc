//! Purpose:
//! Builds the interfaces an application depends on, `Elephc\Worker` and `Elephc\Snapshot`,
//! as AST.
//!
//! Called from:
//! - `crate::web_prelude::runtime_contract::declarations()`.
//!
//! Key details:
//! - No native call appears here, so another runtime can implement the same interfaces.
//! - The PHP form in `tests/fixtures/web-runtime-contract/contract.php` is the reference the
//!   parity test compares these nodes with. Change both together.

use crate::parser::ast::{Stmt, TypeExpr};
use crate::synthetic_class::{e_null, interface, method, s_namespace, t_array, t_class, t_nullable};

/// Builds one namespace block per contract.
pub(super) fn namespaces() -> Vec<Stmt> {
    vec![
        s_namespace("Elephc\\Worker", vec![worker(), worker_context()]),
        s_namespace(
            "Elephc\\Snapshot",
            vec![snapshot_publisher(), snapshot_reader(), snapshot_not_found()],
        ),
    ]
}

/// `WorkerInterface`: implemented by the application: work that lives as long as the server.
/// `run()` is one life of the worker; the runtime restarts it if it ends without a stop request.
fn worker() -> Stmt {
    interface("WorkerInterface")
        .method(
            method("run")
                .param("context", t_class("WorkerContextInterface"))
                .returns(TypeExpr::Void),
        )
        .build()
}

/// `WorkerContextInterface`: provided by the runtime to a running worker. `ready()` lets the server accept
/// requests, `isRunning()` is false once the runtime asks for a stop, and `wait()` sleeps until
/// the delay or a stop request, then returns `isRunning()`.
fn worker_context() -> Stmt {
    interface("WorkerContextInterface")
        .method(
            method("ready")
                .returns(TypeExpr::Void),
        )
        .method(
            method("isRunning")
                .returns(TypeExpr::Bool),
        )
        .method(
            method("wait")
                .param_default("seconds", t_nullable(TypeExpr::Float), e_null())
                .returns(TypeExpr::Bool),
        )
        .build()
}

/// `SnapshotPublisherInterface`: replaces the named values every process of the server reads.
/// `publish()` replaces the whole snapshot at once and changes nothing for identical values.
fn snapshot_publisher() -> Stmt {
    interface("SnapshotPublisherInterface")
        .method(
            method("publish")
                .param("name", TypeExpr::Str)
                .param("values", t_array())
                .returns(TypeExpr::Void),
        )
        .build()
}

/// `SnapshotReaderInterface`: reads the last complete version another process published.
fn snapshot_reader() -> Stmt {
    interface("SnapshotReaderInterface")
        .method(
            method("get")
                .param("name", TypeExpr::Str)
                .returns(t_array()),
        )
        .build()
}

/// `SnapshotNotFoundExceptionInterface`: reported for a name that has no published version.
fn snapshot_not_found() -> Stmt {
    interface("SnapshotNotFoundExceptionInterface")
        .extends("\\Throwable")
        .build()
}
