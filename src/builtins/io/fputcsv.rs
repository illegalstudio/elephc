//! Purpose:
//! Home of the PHP `fputcsv` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `check` validates the `stream` argument is a stream resource and returns `Int`.
//! - Arguments are pre-inferred by the registry before the hook runs.
//! - `PreserveOmitted` argument lowering keeps omitted trailing defaults absent, also for
//!   named and spread calls, so an omitted `$escape` (operand 4) stays absent: the codegen
//!   lowering raises PHP 8.4+'s deprecation from that operand count.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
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

/// Validates the stream argument is a stream resource and returns `Int`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    crate::types::checker::builtins::reject_hooked_array_args_at_string_params(cx)?;
    crate::types::checker::builtins::reject_hooked_arg_type(cx, 1, "array", |ty| {
        !matches!(ty.codegen_repr(), PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False)
    })?;
    Ok(PhpType::Int)
}
