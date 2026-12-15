//! Purpose:
//! Lowers the Core output operation that writes a string only when a flag word selects it.
//!
//! Called from:
//! - `crate::codegen::lower_inst::core_builtins::lower_core_builtin`.
//!
//! Key details:
//! - `phpcredits()` uses it for flags known only at run time: each section is written when
//!   `flags & mask` is nonzero, through the same stdout indirection `echo` uses, so output
//!   buffers and handlers see it.

use crate::codegen::abi;
use crate::codegen::Result;
use crate::codegen::platform::Arch;
use crate::ir::Instruction;
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use super::super::expect_operand;

/// Writes the string operand when the flag operand has a bit of the mask operand set.
pub(super) fn lower_echo_if_flag_set(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let flags = expect_operand(inst, 0)?;
    let mask = expect_operand(inst, 1)?;
    let text = expect_operand(inst, 2)?;
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let scratch = abi::int_arg_reg_name(target, 1);
    ctx.load_value_to_result(mask)?;
    abi::emit_push_reg(ctx.emitter, result);
    ctx.load_value_to_result(flags)?;
    abi::emit_pop_reg(ctx.emitter, scratch);
    // -- test whether the flags select this section --
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("and {result}, {result}, {scratch}")); // keep the selected flag bits
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("and {result}, {scratch}"));         // keep the selected flag bits
        }
    }
    let skip = ctx.next_label("echo_if_flag_skip");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &skip);
    ctx.load_value_to_result(text)?;
    abi::emit_write_stdout(ctx.emitter, &PhpType::Str);
    ctx.emitter.label(&skip);
    Ok(())
}
