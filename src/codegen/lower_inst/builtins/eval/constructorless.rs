//! Purpose:
//! Allocates eval-declared classes from constructorless native prelude factories.
//!
//! Called from:
//! - The dynamic constructorless object opcode fallback on every supported target.
//!
//! Key details:
//! - An active interpreter frame supplies context to helpers with no eval local.
//! - Success retires the saved class string; a miss leaves it for the normal diagnostic.
//! - Native factories use an additive ABI so Reflection still refuses abstract classes.

use super::*;

/// Probes the active eval class table without invoking a user constructor.
pub(in crate::codegen::lower_inst::builtins) fn lower_eval_constructorless_fallback(
    ctx: &mut FunctionContext<'_>, miss_label: &str, native_factory: bool,
) -> Result<()> {
    let missing = ctx.next_label("eval_constructorless_missing");
    let done = ctx.next_label("eval_constructorless_done");
    let name_ptr = abi::int_arg_reg_name(ctx.emitter.target, 1);
    let name_len = abi::int_arg_reg_name(ctx.emitter.target, 2);
    abi::emit_load_temporary_stack_slot(ctx.emitter, name_ptr, 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, name_len, 8);
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    abi::emit_store_to_sp(ctx.emitter, name_ptr, EVAL_CODE_PTR_OFFSET);
    abi::emit_store_to_sp(ctx.emitter, name_len, EVAL_CODE_LEN_OFFSET);
    if has_eval_context(ctx) {
        ensure_eval_context(ctx)?;
        load_eval_context_to_arg(ctx, 0);
    } else {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), 0);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, name_ptr, EVAL_CODE_PTR_OFFSET);
    abi::emit_load_temporary_stack_slot(ctx.emitter, name_len, EVAL_CODE_LEN_OFFSET);
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 3), 0);
    let symbol = ctx.emitter.target.extern_symbol(if native_factory {
        "__elephc_eval_try_allocate_native_object_v1"
    } else {
        "__elephc_eval_try_allocate_object_v1"
    });
    abi::emit_call_label(ctx.emitter, &symbol);
    emit_branch_if_eval_c_int_negative(ctx, &missing);
    emit_eval_status_check(ctx);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), EVAL_RESULT_VALUE_CELL_OFFSET);
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES + 16);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&missing);
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    abi::emit_jump(ctx.emitter, miss_label);
    ctx.emitter.label(&done);
    Ok(())
}

/// An ordinary pgsql executable has no eval dependency. Only a module with an
/// eval runtime can import the optional row-class dispatch symbol.
pub(in crate::codegen::lower_inst) fn lower_pgsql_runtime_fetch(
    ctx: &mut FunctionContext<'_>, inst: &Instruction,
) -> Result<()> {
    if !crate::codegen::eval_callable_helpers::module_needs_eval_callable_descriptor_support(ctx.module) {
        calls::emit_core_mixed_null_cell(ctx);
        return store_if_result(ctx, inst);
    }
    let stack_bytes = eval_function_call_stack_bytes(inst.operands.len());
    abi::emit_reserve_temporary_stack(ctx.emitter, stack_bytes);
    let boxed = store_eval_function_call_args(ctx, inst, EVAL_STACK_BYTES)?;
    let target = ctx.emitter.target;
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 0), EVAL_STACK_BYTES);
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 1), 0);
    abi::emit_call_label(ctx.emitter, &target.extern_symbol("__elephc_eval_pgsql_runtime_fetch_v1"));
    emit_release_eval_boxed_operands_keeping_int_answer(ctx, &boxed);
    let missing = ctx.next_label("pgsql_runtime_class_missing");
    let done = ctx.next_label("pgsql_runtime_class_done");
    emit_branch_if_eval_c_int_negative(ctx, &missing);
    emit_eval_status_check(ctx);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), EVAL_RESULT_VALUE_CELL_OFFSET);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&missing);
    calls::emit_core_mixed_null_cell(ctx);
    ctx.emitter.label(&done);
    abi::emit_release_temporary_stack(ctx.emitter, stack_bytes);
    store_if_result(ctx, inst)
}
