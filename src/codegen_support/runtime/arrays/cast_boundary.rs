//! Purpose:
//! Emits the exception boundary shared by the boxed-element array helpers whose loop renders
//! each element through `__rt_mixed_cast_string`, which can run a throwing `__toString()`.
//!
//! Called from:
//! - `super::array_unique_mixed` and `super::array_fill_keys_mixed`.
//!
//! Key details:
//! - The boundary copies its argument registers into a context block of 8-byte fields and runs
//!   `<name>_body` through `__rt_cleanup_invoke`, passing the block's address.
//! - The body publishes every table it owns into the context block as soon as it allocates or
//!   reallocates it, so a throw leaves no table that only the abandoned body frame knew about.
//! - After a throw the boundary releases each owned field, then propagates the exception, as
//!   `__rt_array_flip_boxed` does. The release itself is guarded, because a retained object can
//!   run a destructor.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch, runtime::exceptions};

const PENDING: usize = 8;
const CAUGHT: usize = 16;

/// Describes one boundary: its argument count, context size and the fields it owns.
pub(super) struct CastBoundary<'a> {
    /// Global label of the boundary; the body is emitted as `<name>_body`.
    pub name: &'a str,
    /// Number of leading argument registers copied into fields `0..inputs`.
    pub inputs: usize,
    /// Total number of 8-byte context fields; the fields after the inputs start at zero.
    pub fields: usize,
    /// Fields holding owned tables, released when the body throws.
    pub owned: &'a [usize],
    /// Field returned on success.
    pub result: usize,
    /// Fields released on success with the given helper, after the body returns.
    pub release_on_success: &'a [(usize, &'a str)],
}

impl CastBoundary<'_> {
    /// Frame-pointer slot of the first context field; field `i` sits 8 bytes above field `i - 1`.
    fn base(&self) -> usize {
        CAUGHT + 8 * self.fields
    }

    /// Frame-pointer slot of context field `index`.
    fn slot(&self, index: usize) -> usize {
        self.base() - 8 * index
    }

    /// Frame size: the pending and caught words, the context block and the 16-byte footer.
    fn frame(&self) -> usize {
        (self.base() + 16).div_ceil(16) * 16
    }
}

/// Emits the boundary routine described by `boundary`.
pub(super) fn emit_cast_boundary(emitter: &mut Emitter, boundary: &CastBoundary) {
    let result = abi::int_result_reg(emitter);
    let low = if emitter.target.arch == Arch::AArch64 { "x1" } else { "rdi" };
    let name = boundary.name;
    emitter.blank();
    emitter.comment(&format!("--- runtime: {name} boundary ---"));
    emitter.label_global(name);
    abi::emit_frame_prologue(emitter, boundary.frame());
    for index in 0..boundary.inputs {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), boundary.slot(index));
    }
    for index in boundary.inputs..boundary.fields {
        abi::emit_store_zero_to_local_slot(emitter, boundary.slot(index));
    }
    abi::emit_store_zero_to_local_slot(emitter, PENDING);
    abi::emit_store_zero_to_local_slot(emitter, CAUGHT);
    abi::emit_frame_slot_address(emitter, result, boundary.base());
    exceptions::emit_guarded_cleanup_call(emitter, &format!("{name}_body"), result, PENDING);
    record_caught(emitter, &format!("{name}_body_returned"));
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_branch_if_int_result_nonzero(emitter, &format!("{name}_throw"));
    abi::load_at_offset(emitter, result, CAUGHT);
    abi::emit_branch_if_int_result_nonzero(emitter, &format!("{name}_throw"));
    for (field, helper) in boundary.release_on_success {
        abi::load_at_offset(emitter, result, boundary.slot(*field));
        abi::emit_call_label(emitter, helper);
    }
    abi::load_at_offset(emitter, result, boundary.slot(boundary.result));
    abi::emit_frame_restore(emitter, boundary.frame());
    abi::emit_return(emitter);

    // -- release the partial tables, then rethrow the body's exception --
    emitter.label(&format!("{name}_throw"));
    for field in boundary.owned {
        abi::load_at_offset(emitter, result, boundary.slot(*field));
        exceptions::emit_guarded_cleanup_call(emitter, "__rt_decref_any", result, PENDING);
    }
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_load_symbol_to_reg(emitter, low, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::emit_call_label(emitter, "__rt_exception_chain");
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::emit_frame_restore(emitter, boundary.frame());
    abi::emit_jump(emitter, "__rt_throw_current");
}

/// Remembers a null-object escape even when the guarded body has no Throwable owner to store.
fn record_caught(emitter: &mut Emitter, done: &str) {
    let result = abi::int_result_reg(emitter);
    abi::emit_branch_if_int_result_zero(emitter, done);
    abi::emit_load_int_immediate(emitter, result, 1);
    abi::store_at_offset(emitter, result, CAUGHT);
    emitter.label(done);
}

/// Body prologue helper: saves the context pointer (the body's only argument) at `ctx_sp`.
pub(super) fn emit_save_context(emitter: &mut Emitter, ctx_sp: usize) {
    abi::emit_store_to_sp(emitter, abi::int_result_reg(emitter), ctx_sp);
}

/// Loads context field `field` into `reg`, using the context pointer saved at `ctx_sp`.
pub(super) fn emit_load_field(emitter: &mut Emitter, reg: &str, ctx_sp: usize, field: usize) {
    abi::emit_load_temporary_stack_slot(emitter, reg, ctx_sp);
    abi::emit_load_from_address(emitter, reg, reg, 8 * field);
}

/// Publishes the int result register into context field `field` (the context pointer is at `ctx_sp`).
pub(super) fn emit_publish_result(emitter: &mut Emitter, ctx_sp: usize, field: usize) {
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, scratch, ctx_sp);
    abi::emit_store_to_address(emitter, abi::int_result_reg(emitter), scratch, 8 * field);
}
