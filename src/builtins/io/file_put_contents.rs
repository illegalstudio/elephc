//! Purpose:
//! Home of the PHP `file_put_contents` builtin: its declaration, type-check hook, and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - `check` returns `Int` (the number of bytes written).
//! - The `check` hook links the PHAR bridge: a literal `phar://` URL writes through
//!   the read-modify-write bridge and links `elephc_phar` plus `elephc_crypto` (the
//!   assembly SHA1 path remains a fallback); any non-literal path links `elephc_phar`.

use crate::builtins::argument_helpers::{self, BuiltinHelper};
use crate::builtins::semantics::{
    BuiltinLoweringContext, BuiltinLoweringError, BuiltinSemanticInput, LoweredBuiltinValue,
    NormalizedBuiltinCall,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::ir::{Effects, RuntimeCallTarget, RuntimeFnId};
use crate::types::PhpType;

builtin! {
    contract: "file_put_contents",
    check: check,
    semantics: argument_helpers::converting_semantics(
        crate::ir::RuntimeFnId::FilePutContents,
        lower,
        effects,
    ),
    requirements: crate::builtins::semantics::file_put_contents_requirements,
}

/// Returns `Int` and records the PHAR libraries the write may need.
///
/// A literal `phar://` target writes through the `elephc_phar` bridge and also links
/// `elephc_crypto`; any other target (including non-literal paths) links `elephc_phar`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    for arg in cx.args {
        cx.checker.infer_type(arg, cx.env)?;
    }
    Ok(PhpType::Int)
}

/// Returns the write's effects, with those of a conversion when `$data` may need one.
fn effects(input: &BuiltinSemanticInput<'_>) -> Effects {
    argument_helpers::effects(input, RuntimeFnId::FilePutContents, argument_helpers::is_plain_scalar)
}

/// Converts `$data` to the bytes to write, then calls the runtime writer.
///
/// PHP joins an array's elements and calls an object's `__toString()`. The write itself stays at
/// the caller's site, so its warnings keep the caller's line and a literal path stays literal.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let target = RuntimeCallTarget::Function(RuntimeFnId::FilePutContents);
    let effects = RuntimeFnId::FilePutContents.effects();
    let data = call.operand(1)?;
    let ty = ctx.value_php_type(data);
    let needs_conversion = argument_helpers::is_boxed(&ty)
        || ty.is_php_array()
        || matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_));
    if !needs_conversion {
        return Ok(ctx.emit_runtime_call(target, call.operands.to_vec(), call.result_type.clone(),
            effects, Some(call.span)));
    }
    if !argument_helpers::available(ctx, BuiltinHelper::FileData) {
        let (mut operands, mut owned) = (call.operands.to_vec(), Vec::new());
        operands[1] = argument_helpers::plain_string(ctx, data, &mut owned, call.span);
        return Ok(ctx.emit_runtime_call_owning(target, operands, &owned, call.result_type.clone(),
            effects, Some(call.span)));
    }
    let bytes = argument_helpers::call(ctx, BuiltinHelper::FileData, &[data], &[], PhpType::Str, call.span);
    let mut operands = call.operands.to_vec();
    operands[1] = bytes.value;
    Ok(ctx.emit_runtime_call_owning(target, operands, &[bytes.value], call.result_type.clone(),
        effects, Some(call.span)))
}
