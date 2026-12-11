//! Purpose:
//! Contains native callbacks behind complete PHP exception-handler records.
//!
//! Called from:
//! - Owned-value exception guards and the mbstring diagnostic/release callback emitters.
//!
//! Key details:
//! - Memoir retains four C inputs behind a typed protected-callback layout.
//! - Handler, activation, diagnostic suppression, and GC suppression are restored on both returns.
//! - A pending throwable returns status two; recursive deep-free completion needs separate GC handling.

use elephc_memoir::protected_callback::ProtectedCallbackFrame;

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits an exception-contained callback around a body using the retained C input slots.
pub(crate) fn emit(emitter: &mut Emitter, name: &str, body: fn(&mut Emitter)) {
    emit_inner(emitter, name, body, false);
}

/// Contains PHP exceptions while preserving an ordinary C status returned by the callback body.
pub(crate) fn emit_status(emitter: &mut Emitter, name: &str, body: fn(&mut Emitter)) {
    emit_inner(emitter, name, body, true);
}

/// Selects the target boundary and whether its body already supplies the success/failure status.
fn emit_inner(emitter: &mut Emitter, name: &str, body: fn(&mut Emitter), body_status: bool) {
    emitter.label_global(name);
    if emitter.target.arch == Arch::AArch64 { aarch64(emitter, name, body, body_status); }
    else { x86_64(emitter, name, body, body_status); }
}

/// Installs an AArch64 exception boundary and restores every captured runtime state after a throw.
fn aarch64(emitter: &mut Emitter, name: &str, body: fn(&mut Emitter), body_status: bool) {
    ProtectedCallbackFrame::emit_enter(emitter);
    ProtectedCallbackFrame::emit_jump_buffer_argument(emitter);
    emitter.save_exception_handler();
    emitter.instruction(&format!("cbnz x0, {name}_throw"));                     // convert PHP longjmp into a returned callback status
    body(emitter);
    if !body_status {
        emitter.instruction("mov x0, #0");                                      // successful callback completion transfers no pending exception
    }
    emitter.instruction(&format!("b {name}_done"));                             // share runtime-state restoration with the exceptional return
    emitter.label(&format!("{name}_throw"));
    emitter.instruction("mov x0, #2");                                          // preserve the throwable already published by the PHP unwinder
    emitter.label(&format!("{name}_done"));
    ProtectedCallbackFrame::emit_leave(emitter);
    emitter.instruction("ret");                                                 // return success or PendingThrowable without unwinding through Rust
}

/// Installs the equivalent SysV boundary with aligned C calls and explicit GC-state restoration.
fn x86_64(emitter: &mut Emitter, name: &str, body: fn(&mut Emitter), body_status: bool) {
    ProtectedCallbackFrame::emit_enter(emitter);
    ProtectedCallbackFrame::emit_jump_buffer_argument(emitter);
    emitter.save_exception_handler();
    emitter.instruction("test eax, eax");                                       // distinguish initial callback execution from an escaping PHP throw
    emitter.instruction(&format!("jnz {name}_throw"));                          // return a pending status after restoring the caller's runtime state
    body(emitter);
    if !body_status {
        emitter.instruction("xor eax, eax");                                    // report successful callback completion
    }
    emitter.instruction(&format!("jmp {name}_done"));                           // share state restoration with the exceptional callback return
    emitter.label(&format!("{name}_throw"));
    emitter.instruction("mov eax, 2");                                          // retain the native unwinder's published pending throwable
    emitter.label(&format!("{name}_done"));
    ProtectedCallbackFrame::emit_leave(emitter);
    emitter.instruction("ret");                                                 // return success or PendingThrowable without crossing Rust via longjmp
}
