//! Purpose:
//! Home of the PHP `system` builtin: its declaration, checker hook and EIR lowering.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The output goes through the output layer, so `ob_start()` captures it.
//! - The rules of the command and of the by-reference `$result_code` are shared with `exec()`:
//!   see `crate::builtins::system::exec`.

use super::exec::{assign_result_code, check_command, command_semantics, emit_command};
use crate::builtins::semantics::{
    BuiltinLoweringContext, BuiltinLoweringError, LoweredBuiltinValue, NormalizedBuiltinCall,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::ir::RuntimeFnId;
use crate::types::PhpType;

builtin! {
    contract: "system",
    check: check,
    lazy_check: true,
    semantics: command_semantics(RuntimeFnId::System, lower, &[1]),
}

/// Checks the arguments; the last line is `string|false`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    check_command(cx, &["command", "result_code"])?;
    Ok(cx.checker.normalize_union_type(vec![PhpType::Str, PhpType::False]))
}

/// Prints every line of the command as it arrives, then assigns `$result_code` when it was passed.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let command = call.operand(0)?;
    let answer = emit_command(ctx, call, RuntimeFnId::System, vec![command]);
    assign_result_code(ctx, call, 1)?;
    Ok(answer)
}
