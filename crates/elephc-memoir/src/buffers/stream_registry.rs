//! Purpose:
//! Releases the owned strings stored in userspace stream wrapper and filter registrations.
//!
//! Called from:
//! - The compiler runtime uses these emitters for unregistration and shutdown.
//!
//! Key details:
//! - A retired row is cleared before releasing either string, so reuse cannot observe stale owners.
//! - Filter registrations remain available until shutdown, after user close callbacks finish.
//! - Application orphan pruning preserves registrations across requests.

use super::stream_tables::{self, RegistrationField};
use crate::{Arch, Emitter, abi};

/// Emits registration retirement and process-shutdown cleanup for both supported architectures.
pub fn emit_stream_registry(emitter: &mut impl Emitter) {
    emit_retire(emitter);
    emit_cleanup(emitter);
}

/// Saves caller linkage and reserves three pointer-sized state slots.
fn prologue(emitter: &mut impl Emitter) {
    // -- reserve aligned state while preserving the native caller linkage --
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("sub sp, sp, #48");                                 // reserve aligned state and caller linkage
        emitter.instruction("stp x29, x30, [sp, #32]");                         // preserve the caller frame and return address
    } else {
        emitter.instruction("push rbp");                                        // preserve the SysV caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the cleanup frame pointer
        emitter.instruction("sub rsp, 32");                                     // reserve aligned state across string release calls
    }
}

/// Restores the caller linkage while retaining the integer result register.
fn epilogue(emitter: &mut impl Emitter) {
    // -- restore the native caller after all registration owners have retired --
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("ldp x29, x30, [sp, #32]");                         // restore the original caller linkage
        emitter.instruction("add sp, sp, #48");                                 // release the aligned cleanup state
    } else {
        emitter.instruction("add rsp, 32");                                     // release the aligned state slots
        emitter.instruction("pop rbp");                                         // restore the SysV caller frame pointer
    }
    emitter.instruction("ret");                                                 // return to unregistration or normal shutdown
}

/// Consumes one registration row through the native integer ABI and returns PHP true.
fn emit_retire(emitter: &mut impl Emitter) {
    let arm = emitter.arch() == Arch::AArch64;
    let (result, frame, scratch) = if arm { ("x0", "sp", "x9") } else { ("rax", "rsp", "r9") };
    emitter.label_global("__rt_stream_registry_retire");
    // -- retain both string owners before clearing the complete registration row --
    prologue(emitter);
    crate::strings::owner_pair::emit_retire_row(emitter, result, frame, scratch);
    abi::emit_load_int_immediate(emitter, result, 1);
    epilogue(emitter);
}

/// Drains occupied registrations after the caller has finished PHP callbacks.
fn emit_cleanup(emitter: &mut impl Emitter) {
    let arm = emitter.arch() == Arch::AArch64;
    let (result, frame, scratch) = if arm { ("x0", "sp", "x9") } else { ("rax", "rsp", "r9") };
    emitter.label_global("__rt_stream_registry_cleanup");
    // -- preserve table cursors across each registration's owned-string releases --
    prologue(emitter);
    for (storage, count, suffix) in [
        (stream_tables::USER_WRAPPERS, stream_tables::WRAPPER_REGISTRATION_CAPACITY, "wrapper"),
        (stream_tables::USER_FILTER_REGISTRY, stream_tables::FILTER_REGISTRATION_CAPACITY, "filter"),
    ] {
        let scan = format!("__rt_stream_registry_{suffix}_scan");
        let next = format!("__rt_stream_registry_{suffix}_next");
        storage.emit_address(emitter, result);
        abi::emit_store_to_address(emitter, result, frame, 0);
        abi::emit_load_int_immediate(emitter, scratch, count as i64);
        abi::emit_store_to_address(emitter, scratch, frame, 8);
        // -- visit occupied fixed-width rows without invoking PHP code --
        emitter.label(&scan);
        abi::emit_load_from_address(emitter, result, frame, 0);
        stream_tables::emit_load_registration_field(emitter, scratch, result, RegistrationField::NamePointer);
        emitter.instruction(if arm { "cmp x9, #0" } else { "test r9, r9" });    // skip vacant registration rows
        emitter.instruction(&format!("{} {next}", if arm { "b.eq" } else { "jz" })); // keep empty slots free of release work
        abi::emit_call_label(emitter, "__rt_stream_registry_retire");
        emitter.label(&next);
        abi::emit_load_from_address(emitter, scratch, frame, 0);
        let step = if arm { "add x9, x9, #" } else { "add r9, " };
        emitter.instruction(&format!("{step}{}", stream_tables::REGISTRATION_BYTES)); // advance by one four-word registration row
        abi::emit_store_to_address(emitter, scratch, frame, 0);
        abi::emit_load_from_address(emitter, scratch, frame, 8);
        emitter.instruction(if arm { "sub x9, x9, #1" } else { "sub r9, 1" });  // consume one slot from the bounded table scan
        abi::emit_store_to_address(emitter, scratch, frame, 8);
        emitter.instruction(if arm { "cmp x9, #0" } else { "test r9, r9" });    // stop once every registration slot has been visited
        emitter.instruction(&format!("{} {scan}", if arm { "b.ne" } else { "jnz" })); // inspect the next slot while any remain
    }
    // -- restore the executable's shutdown frame after all registry owners retire --
    epilogue(emitter);
}
