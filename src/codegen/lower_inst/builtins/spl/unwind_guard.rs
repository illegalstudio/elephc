//! Purpose:
//! Publishes heap values that an iterator walk keeps on the temporary stack to the unwinder,
//! so a throwing `current()`, `key()`, `valid()`, `next()` or generator releases them.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::spl` around `iterator_to_array()`,
//!   `iterator_count()` and `iterator_apply()` walks.
//!
//! Key details:
//! - A record is the runtime's four-word owned-value guard. It lives in temporary stack space
//!   reserved below the slots the walk pushes, and offsets are relative to the current stack
//!   pointer.
//! - A record must be retired with `emit_unguard` before its stack space is released. Retiring
//!   a record that was never published is allowed.

use crate::codegen::context::FunctionContext;
use crate::codegen_support::abi;
use crate::codegen_support::try_handlers::{
    EXCEPTION_GUARD_OWNER_OFFSET, EXCEPTION_GUARD_SLOT_SIZE,
};

/// Temporary stack bytes one record occupies.
pub(super) const RECORD_SIZE: usize = EXCEPTION_GUARD_SLOT_SIZE;

/// Publishes the heap value saved at `owner_offset` as the value of the record at `record_offset`.
pub(super) fn emit_guard_saved_value(
    ctx: &mut FunctionContext<'_>,
    record_offset: usize,
    owner_offset: usize,
) {
    emit_guard(ctx, record_offset, owner_offset, "__rt_exception_release_owned");
}

/// Publishes the callable descriptor saved at `owner_offset` in the record at `record_offset`.
pub(super) fn emit_guard_saved_callable(
    ctx: &mut FunctionContext<'_>,
    record_offset: usize,
    owner_offset: usize,
) {
    emit_guard(ctx, record_offset, owner_offset, "__rt_exception_release_callable");
}

/// Fills the record with its value and release callback, then links it into the unwind chain.
fn emit_guard(
    ctx: &mut FunctionContext<'_>,
    record_offset: usize,
    owner_offset: usize,
    release: &str,
) {
    let value = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, value, owner_offset);
    abi::emit_store_to_sp(ctx.emitter, value, record_offset + EXCEPTION_GUARD_OWNER_OFFSET);
    let scratch = abi::temp_int_reg(ctx.emitter.target);
    abi::emit_symbol_address(ctx.emitter, scratch, release);
    abi::emit_store_to_sp(ctx.emitter, scratch, record_offset + 8);
    let record = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_temporary_stack_address(ctx.emitter, record, record_offset);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), 0);
    abi::emit_call_label(ctx.emitter, "__rt_exception_guard_owned");
}

/// Replaces the value of a published record after the walk moved its container.
pub(super) fn emit_update_guard(
    ctx: &mut FunctionContext<'_>,
    record_offset: usize,
    owner_offset: usize,
) {
    let value = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, value, owner_offset);
    abi::emit_store_to_sp(ctx.emitter, value, record_offset + EXCEPTION_GUARD_OWNER_OFFSET);
}

/// Returns the value of the record at `record_offset` to the normal path. Clobbers call registers.
pub(super) fn emit_unguard(ctx: &mut FunctionContext<'_>, record_offset: usize) {
    let record = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_temporary_stack_address(ctx.emitter, record, record_offset);
    abi::emit_call_label(ctx.emitter, "__rt_exception_unguard_owned");
}
