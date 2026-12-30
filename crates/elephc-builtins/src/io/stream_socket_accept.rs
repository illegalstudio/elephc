//! Purpose:
//! Home of the PHP `stream_socket_accept` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates arg[0] is a stream resource and that `peer_name` (arg[2]), if provided,
//!   is a plain variable (it is written by reference).
//! - Arguments are pre-inferred by the registry before the hook runs.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::ExprKind;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "stream_socket_accept",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::StreamSocketAccept,
    ),
}

/// Validates arg[0] is a stream resource and that `peer_name` (arg[2]) is a plain variable.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::checker_builtins::io::common::ensure_stream_resource(cx.checker, cx.name, &cx.args[0], cx.env)?;
    if let Some(peer) = cx.args.get(2) {
        if !matches!(peer.kind, ExprKind::Variable(_)) {
            return Err(CompileError::new(
                peer.span,
                "stream_socket_accept() parameter $peer_name must be passed a variable",
            ));
        }
    }
    Ok(cx.checker.normalize_union_type(vec![PhpType::stream_resource(), PhpType::False]))
}
