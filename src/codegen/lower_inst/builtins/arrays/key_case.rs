//! Purpose:
//! Lowers the PHP `array_change_key_case` builtin onto its runtime helper.
//!
//! Called from:
//! - The ArrayChangeKeyCase runtime-function dispatcher.
//!
//! Key details:
//! - The array is passed as a borrowed tag/payload triple on the temporary stack, so every
//!   array layout reaches `__rt_array_change_key_case` the same way.
//! - A boxed operand that holds no array raises PHP's `TypeError` naming the type it holds.
//! - An omitted `$case` is `CASE_LOWER` (0). PHP 8.5 and earlier treat every non-zero
//!   `$case` as `CASE_UPPER`; PHP 8.6 throws a `ValueError` for anything but 0 and 1.

use super::*;

/// Bytes of the borrowed array triple on the temporary stack.
const BORROWED_BYTES: usize = 32;

/// Folds the string keys of an array and returns the runtime's owned boxed result.
pub(crate) fn lower_array_change_key_case(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "array_change_key_case";
    if inst.operands.is_empty() || inst.operands.len() > 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 or 2 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let array = expect_operand(inst, 0)?;
    let result = abi::int_result_reg(ctx.emitter);
    if matches!(ctx.value_php_type(array)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        ctx.load_value_to_result(array)?;
        super::mixed_array_argument_guard::emit_mixed_array_argument_guard(ctx, name, "#1 ($array)", result)?;
    }
    abi::emit_reserve_temporary_stack(ctx.emitter, BORROWED_BYTES);
    super::boxed_membership::store_borrowed_cell(ctx, array, 0)?;
    super::boxed_predicates::validate_source_at(
        ctx,
        "array_change_key_case(): Argument #1 ($array) must be of type array",
        BORROWED_BYTES,
        0,
    );
    match inst.operands.get(1).copied() {
        Some(case) => {
            crate::codegen::lower_inst::builtins::strings::load_as_int(ctx, case, name)?;
            if crate::codegen::compile_php_version().version_id() >= 80600 {
                emit_php86_case_check(ctx);
            }
        }
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), result);
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), 0);
    abi::emit_call_label(ctx.emitter, "__rt_array_change_key_case");
    abi::emit_release_temporary_stack(ctx.emitter, BORROWED_BYTES);
    store_if_result(ctx, inst)
}

/// Throws PHP 8.6's `ValueError` unless the `$case` in the result register is 0 or 1,
/// releasing the borrowed array triple first.
fn emit_php86_case_check(ctx: &mut FunctionContext<'_>) {
    let valid = ctx.next_label("array_change_key_case_valid_case");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #1");                              // an unsigned range check excludes negative and excessive cases
            ctx.emitter.instruction(&format!("b.ls {valid}"));                  // keep CASE_LOWER and CASE_UPPER
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 1");                              // an unsigned range check excludes negative and excessive cases
            ctx.emitter.instruction(&format!("jbe {valid}"));                   // keep CASE_LOWER and CASE_UPPER
        }
    }
    abi::emit_release_temporary_stack(ctx.emitter, BORROWED_BYTES);
    crate::codegen::lower_inst::exceptions::emit_value_error(
        ctx,
        "array_change_key_case(): Argument #2 ($case) must be either CASE_LOWER or CASE_UPPER",
    );
    ctx.emitter.label(&valid);
}
