//! Purpose:
//! Home of the PHP `fputcsv` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `check` validates the `stream` argument is a stream resource and returns `int|false`.
//! - Arguments are pre-inferred by the registry before the hook runs.
//! - `PreserveOmitted` argument lowering keeps omitted trailing defaults absent, also for
//!   named and literal-spread calls, so an omitted `$escape` (operand 4) stays absent: the
//!   codegen lowering raises PHP 8.4+'s deprecation from that operand count. A run-time
//!   spread binds as a standard call (length-checked, defaults materialized), without it.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

builtin! {
    contract: "fputcsv",
    check: check,
    semantics: crate::builtins::semantics::with_argument_lowering(
        crate::builtins::semantics::eir_runtime_semantics(crate::ir::RuntimeFnId::Fputcsv, lower),
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveOmitted,
    ),
}

eir_runtime_lowering!(lower, crate::ir::RuntimeFnId::Fputcsv);

/// Validates the stream argument is a stream resource and returns PHP's `int|false`
/// (false after a failed descriptor write).
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    crate::types::checker::builtins::reject_hooked_array_args_at_string_params(cx)?;
    crate::types::checker::builtins::reject_hooked_arg_type(cx, 1, "array", |arg, ty| {
        !matches!(arg.kind, ExprKind::Null)
            && !matches!(
                ty.codegen_repr(),
                PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Void
            )
    })?;
    Ok(cx.checker.normalize_union_type(vec![PhpType::Int, PhpType::False]))
}
