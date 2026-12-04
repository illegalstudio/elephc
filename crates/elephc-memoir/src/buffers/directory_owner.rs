//! Purpose:
//! Keeps the last opened native directory cell alive as a distinct runtime owner.
//!
//! Called from:
//! - Native directory operations and request shutdown.
//!
//! Key details:
//! - A successful replacement is visible before closing the displaced directory.
//! - The result cell stays rooted even when the previous close invokes PHP.

use super::stream_tables;
use crate::{Arch, Emitter, FrameOffset, ValueTag, abi, data::StaticStorage, guarded_owners::GuardedFrameOwners};
use crate::values::deep_cleanup;

/// The request's default directory resource cell.
pub const DEFAULT: StaticStorage = StaticStorage { symbol: "_default_directory_owner", bytes: 8 };

/// Adopts another reference to a successful directory result.
pub const PUBLISH: &str = "__rt_directory_default_publish";
/// Drops the global owner after an explicit close has invalidated its cell.
pub const FORGET_CLOSED: &str = "__rt_directory_default_forget_closed";
/// Cleans up the request's remaining default directory and any reentrant replacements.
pub const SHUTDOWN: &str = "__rt_directory_default_shutdown";

/// Emits normal replacement, explicit retirement and terminal retirement.
pub fn emit_runtime(emitter: &mut impl Emitter, wrappers: bool) {
    emit_publish(emitter);
    emit_forget_closed(emitter);
    emit_shutdown(emitter, wrappers);
}

/// Returns the original result, adding a separate root when it is a directory cell.
fn emit_publish(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    let scratch = emitter.secondary_scratch_reg();
    let stack = if emitter.arch() == Arch::AArch64 { "sp" } else { "rsp" };
    let owned = "__rt_directory_default_publish_resource";
    let done = "__rt_directory_default_publish_done";
    const FRAME: usize = 64;
    const VALUE: usize = 32;
    const GUARD: GuardedFrameOwners = GuardedFrameOwners::new(FrameOffset::new(0), 1, FRAME);
    emitter.label_global(PUBLISH);
    emitter.emit_branch_if_int_result_zero(done);
    crate::layout::emit_load_mixed_tag(emitter, scratch, result);
    crate::emit_compare_value_tag(emitter, scratch, ValueTag::RESOURCE);
    emitter.emit_branch_if_equal_wide(owned);
    emitter.emit_jump(done);
    emitter.label(owned);
    abi::emit_frame_prologue(emitter, FRAME);
    emitter.emit_store_to_address(result, stack, VALUE);
    GUARD.emit_publish_empty(emitter);
    emitter.emit_load_temporary_stack_slot(result, VALUE);
    GUARD.emit_save(emitter, 0);
    emitter.emit_call_label("__rt_incref");
    emitter.emit_load_temporary_stack_slot(result, VALUE);
    crate::symbol_owners::emit_replace_result_owner(emitter, DEFAULT.symbol, |_| {}, |emitter| {
        emitter.emit_call_label("__rt_decref_mixed");
    });
    GUARD.emit_detach(emitter);
    emitter.emit_load_temporary_stack_slot(result, VALUE);
    abi::emit_frame_restore(emitter, FRAME);
    emitter.label(done);
    emitter.emit_return();
}

/// Detaches the default if an earlier explicit close has encoded its stable closed identity.
fn emit_forget_closed(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    let payload = emitter.secondary_scratch_reg();
    let done = "__rt_directory_default_forget_done";
    emitter.label_global(FORGET_CLOSED);
    emitter.emit_load_symbol_to_reg(result, DEFAULT.symbol, 0);
    emitter.emit_branch_if_int_result_zero(done);
    crate::layout::emit_load_mixed_low(emitter, payload, result);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("tbz {payload}, #63, {done}")), // keep an unrelated still-live default
        Arch::X86_64 => {
            emitter.instruction(&format!("test {payload}, {payload}"));         // test for the negative closed identity
            emitter.instruction(&format!("jns {done}"));                       // keep an unrelated still-live default
        }
    }
    emitter.emit_store_zero_to_symbol(DEFAULT.symbol, 0);
    emitter.emit_jump("__rt_decref_mixed");
    emitter.label(done);
    emitter.emit_return();
}

/// Runs the wrapper destructor before terminal resource close, then drains reentrant replacements.
fn emit_shutdown(emitter: &mut impl Emitter, wrappers: bool) {
    const ROOT: usize = 32;
    const RECEIVER: usize = 24;
    let result = emitter.int_result_reg();
    let receiver = emitter.int_arg_reg_name(0);
    let scratch = emitter.secondary_scratch_reg();
    let scan = "__rt_directory_default_shutdown_scan";
    let release = "__rt_directory_default_shutdown_release";
    let release_pin = "__rt_directory_default_shutdown_release_pin";
    let done = "__rt_directory_default_shutdown_done";
    let returned = "__rt_directory_default_shutdown_return";
    emitter.label_global(SHUTDOWN);
    abi::emit_frame_prologue(emitter, 64);
    deep_cleanup::begin(emitter);
    emitter.label(scan);
    emitter.emit_load_symbol_to_reg(result, DEFAULT.symbol, 0);
    emitter.emit_branch_if_int_result_zero(done);
    emitter.store_at_offset(result, ROOT);
    emitter.emit_call_label("__rt_incref");
    if wrappers {
        emitter.load_at_offset(result, ROOT);
        crate::layout::emit_load_mixed_low(emitter, receiver, result);
        stream_tables::emit_borrow_wrapper_owner(emitter, release);
        crate::values::destructor_header::emit_skip_running(emitter, release);
        emitter.store_at_offset(receiver, RECEIVER);
        emitter.emit_reg_move(result, receiver);
        emitter.emit_call_label("__rt_incref");
        emitter.load_at_offset(receiver, RECEIVER);
        deep_cleanup::invoke(emitter, "__rt_call_object_destructor", receiver);
        emitter.load_at_offset(receiver, RECEIVER);
        crate::values::destructor_header::emit_clear_running(emitter);
        emitter.emit_reg_move(result, receiver);
        deep_cleanup::invoke(emitter, "__rt_decref_object", result);
    }
    emitter.label(release);
    emitter.emit_load_symbol_to_reg(result, DEFAULT.symbol, 0);
    emitter.load_at_offset(scratch, ROOT);
    emitter.instruction(&format!("cmp {result}, {scratch}"));                  // preserve a new default opened from the shutdown callback
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("b.ne {release_pin}")),    // leave the replacement for its own shutdown iteration
        Arch::X86_64 => emitter.instruction(&format!("jne {release_pin}")),     // leave the replacement for its own shutdown iteration
    }
    emitter.emit_store_zero_to_symbol(DEFAULT.symbol, 0);
    deep_cleanup::invoke(emitter, "__rt_decref_mixed", result);
    emitter.label(release_pin);
    emitter.load_at_offset(result, ROOT);
    deep_cleanup::invoke(emitter, "__rt_decref_mixed", result);
    emitter.emit_jump(scan);
    emitter.label(done);
    deep_cleanup::finish(emitter, returned);
}
