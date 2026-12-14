//! Purpose:
//! Home of the PHP `fputcsv` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `check` validates the `stream` argument is a stream resource and returns `Int`.
//! - Arguments are pre-inferred by the registry before the hook runs.
//! - PHP 8.1+: `eol` defaults to `"\n"`.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

builtin! {
    contract: "fputcsv",
    check: check,
    semantics: crate::builtins::semantics::with_argument_lowering(
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Fputcsv),
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveOmitted,
    ),
}

/// Validates the stream argument is a stream resource and returns `Int`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    crate::types::checker::builtins::arg_type_checks::reject_hooked_array_args_at_string_params(cx)?;
    crate::types::checker::builtins::arg_type_checks::reject_hooked_arg_type(cx, 1, "array", |arg, ty| {
        // `null` is not nullable-compatible with `array $fields`: php throws the TypeError the
        // caller sees, and the checker can name it here because the literal is static.
        !matches!(arg.kind, ExprKind::Null)
            && !matches!(
                ty.codegen_repr(),
                PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Void
            )
    })?;
    Ok(PhpType::Int)
}
