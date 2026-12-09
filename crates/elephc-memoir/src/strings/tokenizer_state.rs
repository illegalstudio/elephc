//! Purpose:
//! Owns the string retained across calls to the native tokenizer.
//!
//! Called from:
//! - Tokenizer runtime emission, fixed runtime data and request shutdown.
//!
//! Key details:
//! - An active subject owns its persisted bytes and carries a resume offset.
//! - Tokens published by the caller have storage independent of the subject.

use crate::{Emitter, data::{DataTarget, StaticStorage}};

const POINTER: StaticStorage = StaticStorage { symbol: "_strtok_ptr", bytes: 8 };
const LENGTH: StaticStorage = StaticStorage { symbol: "_strtok_len", bytes: 8 };
const POSITION: StaticStorage = StaticStorage { symbol: "_strtok_pos", bytes: 8 };
const ACTIVE: StaticStorage = StaticStorage { symbol: "_strtok_active", bytes: 8 };

/// Shutdown entry for a request or process that may still hold a tokenizer subject.
pub const SHUTDOWN: &str = "__rt_strtok_release";

/// Declares the retained subject and its cursor.
pub fn append_storage(out: &mut String, target: &impl DataTarget) {
    for slot in [POINTER, LENGTH, POSITION, ACTIVE] {
        slot.append(out, target);
    }
}

/// Persists the input string pair and replaces any prior subject.
///
/// The destination registers are callee-saved because release may clobber volatile registers.
pub fn emit_replace(emitter: &mut impl Emitter, pointer: &str, length: &str, vacant: &str) {
    emitter.emit_call_label("__rt_str_persist");
    let (result_pointer, result_length) = emitter.string_result_regs();
    emitter.emit_reg_move(pointer, result_pointer);
    emitter.emit_reg_move(length, result_length);
    emit_branch_inactive(emitter, vacant);
    emit_release_active(emitter);
    emitter.label(vacant);
    emitter.emit_store_reg_to_symbol(pointer, POINTER.symbol, 0);
    emitter.emit_store_reg_to_symbol(length, LENGTH.symbol, 0);
    emitter.emit_store_zero_to_symbol(POSITION.symbol, 0);
    let scratch = emitter.secondary_scratch_reg();
    emitter.emit_load_int_immediate(scratch, 1);
    emitter.emit_store_reg_to_symbol(scratch, ACTIVE.symbol, 0);
}

/// Borrows the active subject and resumes at its cursor, or branches if no subject is held.
pub fn emit_borrow(
    emitter: &mut impl Emitter, pointer: &str, length: &str, position: &str, inactive: &str,
) {
    emit_branch_inactive(emitter, inactive);
    emitter.emit_load_symbol_to_reg(pointer, POINTER.symbol, 0);
    emitter.emit_load_symbol_to_reg(length, LENGTH.symbol, 0);
    emitter.emit_load_symbol_to_reg(position, POSITION.symbol, 0);
}

/// Records the next byte to scan.
pub fn emit_save_position(emitter: &mut impl Emitter, position: &str) {
    emitter.emit_store_reg_to_symbol(position, POSITION.symbol, 0);
}

/// Detaches and releases a subject that the caller has already checked is active.
pub fn emit_release_active(emitter: &mut impl Emitter) {
    let pointer = emitter.int_result_reg();
    emitter.emit_load_symbol_to_reg(pointer, POINTER.symbol, 0);
    emitter.emit_store_zero_to_symbol(ACTIVE.symbol, 0);
    emitter.emit_store_zero_to_symbol(POINTER.symbol, 0);
    emitter.emit_call_label("__rt_heap_free_safe");
}

/// Emits the no-argument cleanup entry shared by program exit and web workers.
pub fn emit_shutdown(emitter: &mut impl Emitter) {
    let done = "__rt_strtok_release_done";
    emitter.blank();
    emitter.comment("--- runtime: strtok_release ---");
    emitter.label_global(SHUTDOWN);
    emitter.emit_frame_prologue(16);
    emit_branch_inactive(emitter, done);
    emit_release_active(emitter);
    emitter.label(done);
    emitter.emit_frame_restore(16);
    emitter.emit_return();
}

/// Branches when the retained subject is absent.
fn emit_branch_inactive(emitter: &mut impl Emitter, inactive: &str) {
    let scratch = emitter.secondary_scratch_reg();
    emitter.emit_load_symbol_to_reg(scratch, ACTIVE.symbol, 0);
    emitter.emit_branch_if_zero_wide(scratch, inactive);
}
