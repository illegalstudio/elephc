//! Purpose:
//! Adapts the SQLite collation C callback to the PHP descriptor invoker.
//!
//! Called from:
//! - The PDO runtime and the SQLite bridge's collation dispatcher.
//!
//! Key details:
//! - The argument boxes own copies of the foreign bytes.
//! - A failed callback, conversion or retirement returns the bridge's interrupt sentinel.
//! - Memoir contains unwinding and owns the temporary array and return cell.

use elephc_memoir::{
    FrameOffset, ValueTag,
    callables::argument_storage::{CallbackOwners, FramedArguments},
    cleanup::Scope,
    foreign_release::ForeignCleanup,
    frame_owners,
};

use crate::codegen_support::{
    abi, callable_descriptor::CALLABLE_DESC_INVOKER_OFFSET, emit::Emitter, platform::Arch,
};

const FRAME: usize = 352;
const HANDLER: usize = FRAME - 16;
const DESCRIPTOR: usize = 8;
const FIRST_BYTES: usize = 16;
const FIRST_LENGTH: usize = 24;
const SECOND_BYTES: usize = 32;
const SECOND_LENGTH: usize = 40;
const ARGUMENTS: usize = 48;
const RETURN: usize = 56;
const COMPARISON: usize = 64;
const PREVIOUS_EXCEPTION: usize = 80;
const PENDING_EXCEPTION: usize = 96;
const FAILED: usize = 104;
const ABORT_COMPARISON: i64 = i64::MIN;

/// Emits the collation C entry and returns the PHP comparison or the SQLite interrupt sentinel.
pub fn emit_pdo_call_collation(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let descriptor = abi::int_arg_reg_name(emitter.target, 0);
    let invoker = abi::secondary_scratch_reg(emitter);
    let arguments = FramedArguments(FrameOffset::new(ARGUMENTS));
    let cleanup = ForeignCleanup::new(
        Scope { arm: HANDLER - PENDING_EXCEPTION, x86: PENDING_EXCEPTION },
        FrameOffset::new(HANDLER),
        FrameOffset::new(PENDING_EXCEPTION),
        FrameOffset::new(PREVIOUS_EXCEPTION),
        FrameOffset::new(FAILED),
    );
    emitter.blank();
    emitter.comment("--- runtime: pdo_call_collation ---");
    emitter.label_global_c_entry("__rt_pdo_call_collation", 0);
    abi::emit_frame_prologue(emitter, FRAME);
    for (index, slot) in [DESCRIPTOR, FIRST_BYTES, FIRST_LENGTH, SECOND_BYTES, SECOND_LENGTH].into_iter().enumerate() {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), slot);
    }

    abi::emit_load_from_address(emitter, result, descriptor, CALLABLE_DESC_INVOKER_OFFSET);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_pdo_call_collation_return");

    frame_owners::emit_clear(emitter, FrameOffset::new(ARGUMENTS));
    frame_owners::emit_clear(emitter, FrameOffset::new(RETURN));
    cleanup.emit_enter(emitter);
    cleanup.emit_install_callback(emitter, "__rt_pdo_call_collation_threw");
    arguments.emit_allocate(emitter, 2);
    for (index, (bytes, length)) in [(FIRST_BYTES, FIRST_LENGTH), (SECOND_BYTES, SECOND_LENGTH)].into_iter().enumerate() {
        emit_copy_argument(emitter, bytes, length, index);
    }
    arguments.emit_box(emitter);
    abi::load_at_offset(emitter, descriptor, DESCRIPTOR);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 1), ARGUMENTS);
    abi::emit_load_from_address(emitter, invoker, descriptor, CALLABLE_DESC_INVOKER_OFFSET);
    abi::emit_call_reg(emitter, invoker);
    abi::store_at_offset(emitter, result, RETURN);
    abi::emit_call_label(emitter, "__rt_mixed_cast_int");
    abi::store_at_offset(emitter, result, COMPARISON);
    abi::emit_jump(emitter, "__rt_pdo_call_collation_retire");

    emitter.label("__rt_pdo_call_collation_threw");
    emit_abort_comparison(emitter);
    emitter.label("__rt_pdo_call_collation_retire");
    cleanup.emit_restore_callback(emitter);
    cleanup.emit_begin_retirement(emitter);
    cleanup.emit_retire(emitter, &[(RETURN, "__rt_decref_mixed"), (ARGUMENTS, "__rt_decref_any")]);
    cleanup.emit_finish(emitter, "__rt_pdo_call_collation", emit_abort_comparison);
    abi::load_at_offset(emitter, result, COMPARISON);
    emitter.label("__rt_pdo_call_collation_return");
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// Copies borrowed SQLite bytes into one initialized slot of the exclusive argument array.
fn emit_copy_argument(emitter: &mut Emitter, bytes: usize, length: usize, index: usize) {
    let result = abi::int_result_reg(emitter);
    let array = abi::secondary_scratch_reg(emitter);
    let (low, high) = match emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    abi::load_at_offset(emitter, low, bytes);
    abi::load_at_offset(emitter, high, length);
    elephc_memoir::emit_load_value_tag(emitter, result, ValueTag::STRING);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    abi::load_at_offset(emitter, array, ARGUMENTS);
    CallbackOwners::emit_store_element(emitter, array, result, index);
}

/// Stores the SQLite interrupt sentinel before any further cleanup can run.
fn emit_abort_comparison(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    abi::emit_load_int_immediate(emitter, result, ABORT_COMPARISON);
    abi::store_at_offset(emitter, result, COMPARISON);
}
