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
//! - An omitted `$case` is `CASE_LOWER` (0).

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
        Some(case) => crate::codegen::lower_inst::builtins::strings::load_as_int(ctx, case, name)?,
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), result);
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), 0);
    abi::emit_call_label(ctx.emitter, "__rt_array_change_key_case");
    abi::emit_release_temporary_stack(ctx.emitter, BORROWED_BYTES);
    store_if_result(ctx, inst)
}
