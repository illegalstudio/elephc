//! Purpose:
//! Collects target ABI helpers for frames, registers, calls, symbols, bootstrap, and values.
//! Provides the stable API used by higher-level codegen without exposing architecture details.
//!
//! Called from:
//! - `crate::codegen_support::*` expression, statement, function, and runtime-facing emitters
//!
//! Key details:
//! - Shared lowering should go through this module instead of hardcoding platform registers or stack rules.

mod bootstrap;
mod borrowed_numeric;
mod calls;
mod call_operand_scope;
mod eval_objects;
mod frame;
pub mod immediate;
mod registers;
mod php_return;
mod strings;
mod symbols;
#[cfg(test)]
mod tests;
mod values;

#[cfg(test)]
pub use bootstrap::emit_copy_frame_pointer;
pub use bootstrap::{
    emit_cdylib_exit_escape, emit_enable_heap_debug_flag, emit_enable_web_heap_guard_flag,
    emit_exit, emit_exit_hook, emit_exit_with_result_reg, emit_runtime_exit,
    emit_shutdown_functions_call, emit_store_process_args_to_globals,
};
pub use borrowed_numeric::emit_mixed_numeric_integer_rhs_call;
pub use calls::{
    build_outgoing_arg_assignments_for_target, emit_call_label, emit_call_label_checked, emit_call_reg,
    emit_load_temporary_stack_slot, emit_pop_float_reg, emit_pop_reg, emit_pop_reg_pair,
    emit_push_float_reg, emit_push_reg, emit_push_reg_pair, emit_push_result_value,
    emit_release_temporary_stack, emit_reserve_temporary_stack, emit_store_incoming_param,
    emit_store_to_sp, emit_temporary_stack_address, materialize_outgoing_args,
    materialize_outgoing_c_abi_args, outgoing_call_stack_pad_bytes,
};
pub use call_operand_scope::{
    emit_unlink_call_operand_owner_at_address,
    CALL_OPERAND_OWNER_RECORD_BYTES,
    emit_link_call_operand_owner_at_stack, emit_pop_call_operand_owner,
    emit_link_call_operand_custom_cleanup_at_stack,
    emit_push_call_operand_owner, emit_push_call_reference_argument_owner, emit_unlink_call_operand_owner_at_stack,
    emit_link_call_operand_owner_in_frame, emit_unlink_call_operand_owner_in_frame,
    emit_guard_owned_at_stack, emit_unguard_owned_at_stack,
};
pub use frame::{
    emit_frame_prologue, emit_frame_restore, emit_frame_slot_address, emit_load_from_address,
    emit_teardown_call_alignment,
    emit_reg_move, emit_return, emit_store_to_address, emit_store_zero_to_address,
    emit_store_zero_to_local_slot, load_at_offset, load_at_offset_scratch, load_from_caller_stack,
    store_at_offset, store_at_offset_scratch,
};
#[cfg(test)]
pub use frame::{emit_preserve_return_value, emit_restore_return_value};
pub use registers::{
    float_arg_reg_name, float_result_reg, float_spill_scratch_reg, frame_pointer_reg,
    int_arg_reg_name, int_result_reg, secondary_scratch_reg, string_result_regs,
    symbol_scratch_reg, tertiary_scratch_reg,
};
pub use registers::{
    nested_call_reg, process_argc_reg, process_argv_reg, temp_int_reg, IncomingArgCursor,
    OutgoingArgAssignment,
};
pub use eval_objects::emit_eval_object_has_to_string;
pub use strings::emit_owned_mixed_string;
pub use symbols::{
    emit_cmp_reg_to_symbol, emit_dec_symbol, emit_extern_symbol_address,
    emit_load_extern_symbol_to_reg, emit_load_symbol_to_reg, emit_load_symbol_to_result,
    emit_local_symbol_address, emit_store_imm_to_symbol, emit_store_reg_to_extern_symbol,
    emit_store_reg_to_symbol, emit_store_result_to_symbol, emit_store_zero_to_symbol,
    emit_symbol_address,
};
#[cfg(test)]
pub use symbols::{emit_load_symbol_to_local_slot, emit_store_local_slot_to_symbol};
pub use values::{
    emit_branch_if_equal_wide, emit_branch_if_int_result_nonzero, emit_branch_if_int_result_zero,
    emit_branch_if_not_equal_wide, emit_branch_if_zero_wide,
    emit_decref_if_refcounted,
    emit_decref_preserving_exception, emit_extend_int_result,
    emit_float_result_double_to_single, emit_float_result_single_to_double,
    emit_float_result_to_int_result, emit_incref_if_refcounted, emit_int_result_to_float_result,
    emit_jump, emit_load, emit_load_int_immediate, emit_normalize_narrow_int_arg,
    emit_php_float_to_int,
    emit_release_local_ref_cell, emit_release_local_ref_cell_preserving_exception,
    emit_store, emit_unary_cleanup_preserving_exception, emit_write_stdout,
};
pub use values::refcount_release_helper;

pub use php_return::{
    emit_php_return_status, emit_store_php_return_status, emit_load_php_return_status,
    emit_push_php_return_status, emit_pop_php_return_status,
    emit_branch_if_php_return_owned,
};

/// Retains the callable descriptor pointer currently held in the integer result register
/// (moved from `codegen_support::callable_descriptor`, split step 16).
pub fn emit_retain_current_descriptor(emitter: &mut crate::emit::Emitter) {
    let result_reg = registers::int_result_reg(emitter);
    calls::emit_push_reg(emitter, result_reg);
    calls::emit_call_label(emitter, "__rt_incref");
    calls::emit_pop_reg(emitter, result_reg);
}
