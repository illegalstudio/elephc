//! Purpose:
//! Home of the PHP `flock` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates the stream resource, checks that `operation` is strictly `Int`
//!   (not just accepts_int), and verifies that `would_block` (when present) is passed
//!   as a variable — both checks match the legacy behaviour exactly.
//! - `would_block` is a by-reference parameter (`ref` marker in `params:`); the hook's
//!   variable check is in addition to, not instead of, the ref-ness.
//! - Arguments are pre-inferred by the registry before the hook runs; `operation` is
//!   re-inferred inside the hook to obtain its type for validation.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::ExprKind;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "flock",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Flock,
    ),
}

/// Validates the stream resource, enforces strict Int type for operation, and
/// requires that `would_block` (if provided) is passed as a plain variable.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::checker_builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    let op_ty = cx.checker.infer_type(&cx.args[1], cx.env)?;  // re-infer to obtain the type
    if op_ty != PhpType::Int {                                  // STRICT eq (not accepts_int)
        return Err(CompileError::new(
            cx.args[1].span,
            "flock() operation must be int",
        ));
    }
    if let Some(arg2) = cx.args.get(2) {
        if !matches!(arg2.kind, ExprKind::Variable(_)) {
            return Err(CompileError::new(
                arg2.span,
                "flock() parameter $would_block must be passed a variable",
            ));
        }
    }
    Ok(PhpType::Bool)
}
