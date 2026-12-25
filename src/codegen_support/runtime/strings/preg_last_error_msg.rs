//! Purpose:
//! Emits the `__rt_preg_last_error_msg` and `__rt_preg_last_error` runtime helpers.
//! Both delegate to the `elephc-pcre2` shim, which tracks the PREG_* error code of
//! the most recent PCRE2 operation exactly like php-src's `pcre_handle_exec_error()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::strings`
//!   (only when the regex runtime feature is enabled, so the shim is always linked).
//!
//! Key details:
//! - AArch64 output: x1=ptr, x2=len for string; x0=int for error code.
//! - x86_64 output: rax=ptr, rdx=len for string; rax=int for error code.

use crate::codegen::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_preg_last_error_msg` — asks the shim for the static message of the
/// last recorded PREG_* error and returns it in the string-result registers.
///
/// # Output registers
/// - AArch64: x1 = string pointer, x2 = string length
/// - x86_64: rax = string pointer, rdx = string length
pub fn emit_preg_last_error_msg(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_last_error_msg_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: preg_last_error_msg ---");
    emitter.label_global("__rt_preg_last_error_msg");
    emitter.instruction("sub sp, sp, #16");                                     // reserve two out-parameter slots for the shim's (ptr, len) pair
    emitter.instruction("mov x0, sp");                                          // x0 = &msg_ptr
    emitter.instruction("add x1, sp, #8");                                      // x1 = &msg_len
    emitter.bl_c("elephc_pcre2_last_error_msg");                                // ask the shim for the message of the last PREG_* error
    emitter.instruction("ldr x1, [sp]");                                        // x1 = message pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // x2 = message length
    emitter.instruction("add sp, sp, #16");                                     // release the out-parameter slots
    emitter.instruction("ret");                                                 // return ptr in x1, len in x2
}

/// Emits the x86_64 `__rt_preg_last_error_msg`.
fn emit_preg_last_error_msg_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: preg_last_error_msg ---");
    emitter.label_global("__rt_preg_last_error_msg");
    emitter.instruction("sub rsp, 24");                                         // reserve aligned out-parameter slots for the shim's (ptr, len) pair
    emitter.instruction("mov rdi, rsp");                                        // rdi = &msg_ptr
    emitter.instruction("lea rsi, [rsp + 8]");                                  // rsi = &msg_len
    emitter.bl_c("elephc_pcre2_last_error_msg");                                // ask the shim for the message of the last PREG_* error
    emitter.instruction("mov rax, [rsp]");                                      // rax = message pointer
    emitter.instruction("mov rdx, [rsp + 8]");                                  // rdx = message length
    emitter.instruction("add rsp, 24");                                         // release the out-parameter slots
    emitter.instruction("ret");                                                 // return ptr in rax, len in rdx
}

/// Emits `__rt_preg_last_error` — returns the shim's last PREG_* error code.
///
/// # Output registers
/// - AArch64: x0 = PREG_* code
/// - x86_64: rax = PREG_* code
pub fn emit_preg_last_error(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: preg_last_error ---");
    emitter.label_global("__rt_preg_last_error");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.bl_c("elephc_pcre2_last_error");                            // x0 = last PREG_* code from the shim
            emitter.instruction("ret");
        }
        Arch::X86_64 => {
            emitter.bl_c("elephc_pcre2_last_error");                            // rax = last PREG_* code from the shim
            emitter.instruction("ret");
        }
    }
}
