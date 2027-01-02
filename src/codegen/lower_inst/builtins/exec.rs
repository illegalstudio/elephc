//! Purpose:
//! Lowers the builtins that run a shell command and read what it prints: `exec()`, `system()`,
//! `passthru()` and `shell_exec()`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions::{group_11, group_12}`.
//!
//! Key details:
//! - An empty command throws php's `ValueError` here. A NUL byte is refused before the operands
//!   arrive, by the shared registry lowering.
//! - `exec()`, `system()` and `passthru()` share `__rt_exec`, which answers a boxed value and
//!   leaves `$output` and `$result_code` in the program's data for the two reads below.
//! - `exec()` collects lines when its second operand, the boxed value `$output` held, is there.

use crate::codegen::context::FunctionContext;
use crate::codegen::{abi, CodegenIrError, Result};
use crate::codegen_support::runtime::exec::{
    EXEC_COLLECT_LINES, EXEC_LAST_LINE, EXEC_OUTPUT, EXEC_PRINT_LINES, EXEC_RAW, EXEC_STATUS,
};
use crate::ir::{Instruction, ValueId};
use crate::types::PhpType;

use super::super::exceptions::{emit_value_error_unless, ValueGuard};
use super::{expect_operand, store_if_result};

/// Lowers `exec()`, whose mode is the presence of `$output`.
pub(crate) fn lower_exec(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let mode = if inst.operands.len() > 1 { EXEC_COLLECT_LINES } else { EXEC_LAST_LINE };
    lower_command(ctx, inst, "exec", mode)
}

/// Lowers `system()`.
pub(crate) fn lower_system(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_command(ctx, inst, "system", EXEC_PRINT_LINES)
}

/// Lowers `passthru()`.
pub(crate) fn lower_passthru(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_command(ctx, inst, "passthru", EXEC_RAW)
}

/// Lowers `shell_exec()`, which answers the whole output as a string.
pub(crate) fn lower_shell_exec(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count(inst, "shell_exec", 1)?;
    load_command(ctx, inst, "shell_exec")?;
    abi::emit_call_label(ctx.emitter, "__rt_shell_exec");
    store_if_result(ctx, inst)
}

/// Lowers the array `$output` starts from, after the check of the command.
pub(crate) fn lower_exec_output_init(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count(inst, "exec", 2)?;
    load_command(ctx, inst, "exec")?;
    load_output(ctx, expect_operand(inst, 1)?)?;
    let argument = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let result = abi::int_result_reg(ctx.emitter);
    if argument != result {
        ctx.emitter.instruction(&format!("mov {argument}, {result}"));          // pass the value $output holds
    }
    abi::emit_call_label(ctx.emitter, "__rt_exec_output");
    store_if_result(ctx, inst)
}

/// Loads the boxed value of `$output` into the integer result register.
fn load_output(ctx: &mut FunctionContext<'_>, output: ValueId) -> Result<()> {
    let ty = ctx.load_value_to_result(output)?.codegen_repr();
    if matches!(ty, PhpType::Mixed | PhpType::Union(_)) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!("exec output of PHP type {ty:?}")))
}

/// Lowers the read of the collected lines: the boxed array the last `exec()` left, whose owner
/// becomes the result.
pub(crate) fn lower_exec_output(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, EXEC_OUTPUT, 0);
    abi::emit_store_zero_to_symbol(ctx.emitter, EXEC_OUTPUT, 0);
    store_if_result(ctx, inst)
}

/// Lowers the read of the last command's exit status.
pub(crate) fn lower_exec_status(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, EXEC_STATUS, 0);
    store_if_result(ctx, inst)
}

/// Loads the command into the string result registers and refuses an empty one.
fn load_command(ctx: &mut FunctionContext<'_>, inst: &Instruction, name: &str) -> Result<()> {
    let command = expect_operand(inst, 0)?;
    let ty = ctx.load_value_to_result(command)?.codegen_repr();
    if ty != PhpType::Str {
        return Err(CodegenIrError::unsupported(format!("{name} command of PHP type {ty:?}")));
    }
    let (_, length) = abi::string_result_regs(ctx.emitter);
    emit_value_error_unless(
        ctx,
        ValueGuard::SignedAtLeast(length, 1),
        &format!("{name}(): Argument #1 ($command) must not be empty"),
    );
    Ok(())
}

/// Calls `__rt_exec` with the command, the mode and the value `$output` held.
fn lower_command(ctx: &mut FunctionContext<'_>, inst: &Instruction, name: &str, mode: i64) -> Result<()> {
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let target = ctx.emitter.target;
    load_command(ctx, inst, name)?;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    let result = abi::int_result_reg(ctx.emitter);
    match inst.operands.get(1).copied() {
        Some(output) => load_output(ctx, output)?,
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    let [command, size, kind, output] = [0, 1, 2, 3].map(|index| abi::int_arg_reg_name(target, index));
    ctx.emitter.instruction(&format!("mov {output}, {result}"));                // pass the value $output held, or 0 when it was not passed
    abi::emit_pop_reg_pair(ctx.emitter, command, size);
    abi::emit_load_int_immediate(ctx.emitter, kind, mode);
    abi::emit_call_label(ctx.emitter, "__rt_exec");
    store_if_result(ctx, inst)
}
