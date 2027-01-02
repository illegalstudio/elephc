//! Purpose:
//! Applies a shared reference cell's property type to a value the runtime is about to publish.
//!
//! Called from:
//! - Hash writes through a reference entry and `unserialize()` property binding.
//!
//! Key details:
//! - Only cells carrying the typed-property header flag are inspected; other writes return at once.
//! - The helper consumes one owned boxed `Mixed` and returns the owned box to publish.
//! - A refused value is released before PHP's `TypeError` is raised, so the cell is unchanged.

use super::*;
use crate::codegen_support::runtime::property_ref_cells::PROPERTY_REFERENCE_CELL_FLAG;
use crate::types::param_binding::PROPERTY_REF_TYPE_UNION;

const SCRATCH: usize = 48;
const CONTEXT: usize = 0;
const PENDING: usize = 8;
const CANDIDATE: usize = 16;
const CELL: usize = 8;
const SOURCE: usize = 16;

/// Emits `__rt_reference_constraint_store(cell, owned_box) -> owned_box`.
pub(super) fn emit(emitter: &mut Emitter) {
    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    let checked = "__rt_reference_constraint_store_checked";
    let coerce = "__rt_reference_constraint_store_coerce";
    let done = "__rt_reference_constraint_store_done";
    emitter.blank();
    emitter.label_global("__rt_reference_constraint_store");
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 0), CELL);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 1), SOURCE);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 0), CELL);
    abi::emit_call_label(emitter, "__rt_reference_sources_resolve");
    abi::load_at_offset(emitter, scratch, CELL);
    match target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {result}, [{scratch}, #-8]"));    // load the cell header
            emitter.instruction(&format!("tst {result}, #{PROPERTY_REFERENCE_CELL_FLAG}")); // does a typed property constrain this cell?
            emitter.instruction(&format!("b.eq {done}"));                       // unconstrained cells take any value
            emitter.instruction(&format!("ldr {result}, [{scratch}, #32]"));    // load the declared-type acceptance code
            emitter.instruction(&format!("cmp {result}, #{PROPERTY_REF_TYPE_UNION}")); // does the declaration convert through its callback?
            emitter.instruction(&format!("b.eq {coerce}"));                     // scalar and union declarations convert
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test QWORD PTR [{scratch} - 8], {PROPERTY_REFERENCE_CELL_FLAG}")); // does a typed property constrain this cell?
            emitter.instruction(&format!("jz {done}"));                         // unconstrained cells take any value
            emitter.instruction(&format!("cmp QWORD PTR [{scratch} + 32], {PROPERTY_REF_TYPE_UNION}")); // does the declaration convert through its callback?
            emitter.instruction(&format!("je {coerce}"));                       // scalar and union declarations convert
        }
    }
    // -- class and array declarations only accept or refuse --
    abi::emit_load_int_immediate(emitter, result, 1);
    abi::emit_store_reg_to_symbol(emitter, result, "_reference_guard_release", 0);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 0), CELL);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 1), SOURCE);
    abi::emit_call_label(emitter, "__rt_property_reference_store_guard");
    abi::emit_store_zero_to_symbol(emitter, "_reference_guard_release", 0);
    abi::emit_jump(emitter, done);

    emitter.label(coerce);
    abi::emit_reserve_temporary_stack(emitter, SCRATCH);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_store_to_sp(emitter, result, PENDING);
    abi::emit_load_symbol_to_reg(emitter, result, "_reference_strict_store", 0);
    abi::emit_store_to_sp(emitter, result, CONTEXT);
    abi::emit_temporary_stack_address(emitter, abi::int_arg_reg_name(target, 0), CONTEXT);
    abi::load_at_offset(emitter, scratch, CELL);
    match target.arch {
        Arch::AArch64 => emitter.instruction(&format!("add {}, {scratch}, #40", abi::int_arg_reg_name(target, 1))), // the callback word is the validator descriptor
        Arch::X86_64 => emitter.instruction(&format!("lea {}, [{scratch} + 40]", abi::int_arg_reg_name(target, 1))), // the callback word is the validator descriptor
    }
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 2), SOURCE);
    abi::emit_temporary_stack_address(emitter, abi::int_arg_reg_name(target, 3), CANDIDATE);
    abi::emit_call_label(emitter, "__rt_reference_validation_coerce");
    abi::emit_store_to_sp(emitter, result, CONTEXT);
    abi::load_at_offset(emitter, result, SOURCE);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::emit_load_temporary_stack_slot(emitter, result, CONTEXT);
    abi::emit_branch_if_int_result_zero(emitter, checked);
    // -- raise the callback's TypeError, chaining any exception already in flight --
    let older = match target.arch { Arch::AArch64 => "x1", Arch::X86_64 => "rdi" };
    abi::emit_load_symbol_to_reg(emitter, older, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::emit_load_temporary_stack_slot(emitter, result, PENDING);
    abi::emit_call_label(emitter, "__rt_exception_chain");
    abi::emit_load_temporary_stack_slot(emitter, result, PENDING);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::emit_release_temporary_stack(emitter, SCRATCH);
    abi::emit_jump(emitter, "__rt_throw_current");
    emitter.label(checked);
    abi::emit_load_temporary_stack_slot(emitter, result, CANDIDATE);
    abi::store_at_offset(emitter, result, SOURCE);
    abi::emit_release_temporary_stack(emitter, SCRATCH);
    emitter.label(done);
    abi::load_at_offset(emitter, result, SOURCE);
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Emits a pass-through `__rt_reference_constraint_store` for native fixtures whose cells are
/// never constrained, so they need not link the coercion and exception runtime.
#[cfg(test)]
pub(crate) fn emit_passthrough_fixture(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let value = abi::int_arg_reg_name(emitter.target, 1);
    emitter.label_global("__rt_reference_constraint_store");
    emitter.instruction(&format!("mov {result}, {value}"));                     // publish the value unchanged
    abi::emit_return(emitter);
}
