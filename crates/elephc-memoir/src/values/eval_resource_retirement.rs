//! Purpose:
//! Bridges the final owner release of a boxed eval resource back to its interpreter.
//!
//! Called from:
//! - Mixed deep release and the optional Magician bridge.
//!
//! Key details:
//! - The resource cell stays allocated throughout the callback.
//! - An owned Throwable is raised only after the Rust callback has returned.

use crate::{Arch, Emitter, abi, data::StaticStorage};

/// Optional address of the Magician final resource owner callback.
pub const CALLBACK: StaticStorage = StaticStorage {
    symbol: "_elephc_eval_resource_retire_fn",
    bytes: 8,
};

/// Native cleanup entry used by the bounded Mixed release scope.
pub const RETIRE: &str = "__rt_eval_retire_resource";

/// Emits the versioned installer and the bounded native callback trampoline.
pub fn emit_runtime(emitter: &mut impl Emitter, installer: &str) {
    let result = emitter.int_result_reg();
    let resource = emitter.int_arg_reg_name(0);
    let output = emitter.int_arg_reg_name(1);
    let callback = emitter.secondary_scratch_reg();
    let done = "__rt_eval_retire_resource_done";
    let normal = "__rt_eval_retire_resource_return";
    let frame = 32;

    emitter.label_global(installer);
    emitter.emit_store_reg_to_symbol(resource, CALLBACK.symbol, 0);
    emitter.emit_return();

    emitter.label_global(RETIRE);
    emitter.emit_load_symbol_to_reg(callback, CALLBACK.symbol, 0);
    emitter.emit_branch_if_zero_wide(callback, done);
    abi::emit_frame_prologue(emitter, frame);
    let stack = if emitter.arch() == Arch::AArch64 { "sp" } else { "rsp" };
    emitter.emit_store_zero_to_address(stack, 0);
    emitter.emit_temporary_stack_address(output, 0);
    emitter.emit_call_reg(callback);
    emitter.emit_load_temporary_stack_slot(result, 0);
    emitter.emit_branch_if_int_result_zero(normal);
    abi::emit_frame_restore(emitter, frame);
    emitter.emit_jump("__rt_throw_boxed_destructor_exception");
    emitter.label(normal);
    abi::emit_frame_restore(emitter, frame);
    emitter.label(done);
    emitter.emit_return();
}

/// Invokes a registered resource close before the cell's storage can be reused.
pub(super) fn emit_close_owner(emitter: &mut impl Emitter) {
    let cell = emitter.int_result_reg();
    let callback = emitter.secondary_scratch_reg();
    let done = "__rt_mixed_free_deep_resource_eval_done";
    emitter.emit_load_symbol_to_reg(callback, CALLBACK.symbol, 0);
    emitter.emit_branch_if_zero_wide(callback, done);
    super::deep_cleanup::invoke(emitter, RETIRE, cell);
    match emitter.arch() {
        Arch::AArch64 => emitter.emit_load_temporary_stack_slot(cell, 0),
        Arch::X86_64 => emitter.load_at_offset(cell, 8),
    }
    emitter.label(done);
}
