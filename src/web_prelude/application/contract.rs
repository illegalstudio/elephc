//! Purpose:
//! Builds the portable `Elephc\Web` application contract as AST: the request snapshot and the
//! interface an application implements.
//!
//! Called from:
//! - `super::declarations()`.
//!
//! Key details:
//! - `contract.php` is the same contract for the PHP interpreter, documented in
//!   `docs/beyond-php/web-application.md`. A parity test keeps both equal.

use crate::parser::ast::{Stmt, TypeExpr};
use crate::synthetic_class::*;

/// Builds class `Request`.
fn decl_class_request() -> Stmt {
    class("Request")
        .final_()
        .prop("method", TypeExpr::Str, None)
        .promoted()
        .prop("uri", TypeExpr::Str, None)
        .promoted()
        .prop("path", TypeExpr::Str, None)
        .promoted()
        .prop("body", TypeExpr::Str, None)
        .promoted()
        .method(
            method("__construct")
                .param("method", TypeExpr::Str)
                .param("uri", TypeExpr::Str)
                .param("path", TypeExpr::Str)
                .param("body", TypeExpr::Str)
                .body(vec![
                    s_prop_assign(e_this(), "method", e_var("method")),
                    s_prop_assign(e_this(), "uri", e_var("uri")),
                    s_prop_assign(e_this(), "path", e_var("path")),
                    s_prop_assign(e_this(), "body", e_var("body")),
                ]),
        )
        .build()
}

/// Builds class `WorkerApplication`.
fn decl_interface_workerapplication() -> Stmt {
    interface("WorkerApplication")
        .method(
            method("handle")
                .param("request", t_class("Request"))
                .returns(TypeExpr::Void),
        )
        .method(
            method("shutdown")
                .returns(TypeExpr::Void),
        )
        .build()
}

/// Builds the contract inside its namespace.
pub(super) fn namespace() -> Stmt {
    s_namespace(
        "Elephc\\Web",
        vec![
            decl_class_request(),
            decl_interface_workerapplication(),
        ],
    )
}
