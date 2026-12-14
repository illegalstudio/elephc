//! Purpose:
//! Emits `__rt_context_option_present`, which asks whether a stream-context option KEY exists
//! at all, regardless of the value's shape.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through the I/O runtime.
//! - The HTTPS pin check, which must fail CLOSED for an option shape its string reader cannot
//!   represent instead of treating the key as absent.
//!
//! Key details:
//! - Two nested `__rt_hash_get` calls walk `_stream_context_options[wrapper][option]`, exactly
//!   like `__rt_get_string_context_option`; only the final tag gate differs.
//! - The request-default context is the fallback when no fopen scope is active, matching the
//!   string reader's rule.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// `__rt_context_option_present`:
/// Input:  AArch64 x0 = wrapper_ptr, x1 = wrapper_len, x2 = opt_ptr, x3 = opt_len.
///         x86_64  rdi = wrapper_ptr, rsi = wrapper_len, rdx = opt_ptr, rcx = opt_len.
/// Output: x0/rax = 1 when the option key exists, 0 otherwise.
pub(crate) fn emit_context_option_present(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_context_option_present_linux_x86_64(emitter);
        return;
    }
    emit_context_option_present_aarch64(emitter);
}

/// Emits the AArch64 presence probe.
fn emit_context_option_present_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: context_option_present ---");
    emitter.label_global("__rt_context_option_present");

    // Frame (48 bytes):
    //   [sp,  0] wrapper_ptr      [sp,  8] wrapper_len
    //   [sp, 16] opt_ptr          [sp, 24] opt_len
    //   [sp, 32] saved x29        [sp, 40] saved x30
    emitter.instruction("sub sp, sp, #48");                                     // reserve the lookup spill frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // wrapper_ptr
    emitter.instruction("str x1, [sp, #8]");                                    // wrapper_len
    emitter.instruction("str x2, [sp, #16]");                                   // opt_ptr
    emitter.instruction("str x3, [sp, #24]");                                   // opt_len

    // -- load the active or request-default options hash --
    abi::emit_symbol_address(emitter, "x9", "_stream_context_options");
    emitter.instruction("ldr x0, [x9]");                                        // the active scope's options
    emitter.instruction("cbnz x0, __rt_cop_have_options");                      // an explicit scope wins
    abi::emit_symbol_address(emitter, "x9", "_stream_current_context_handle");
    emitter.instruction("ldr x9, [x9]");                                        // is a context scope active?
    emitter.instruction("cbnz x9, __rt_cop_have_options");                      // an explicit empty scope masks the default
    abi::emit_symbol_address(emitter, "x9", "_stream_default_context_handle");
    emitter.instruction("ldr x0, [x9]");                                        // the request-default context handle
    emitter.instruction("cbz x0, __rt_cop_miss");                               // no default context was ever created
    abi::emit_call_label(emitter, "__rt_context_state");                        // resolve its ContextState
    emitter.instruction("cbz x0, __rt_cop_miss");                               // a closed default context has no options
    emitter.instruction("ldr x0, [x0, #0]");                                    // CONTEXT_OPTIONS_OFFSET
    emitter.label("__rt_cop_have_options");
    emitter.instruction("cbz x0, __rt_cop_miss");                               // no options table means the key is absent

    // -- hash_get(top, wrapper) → sub-hash --
    emitter.instruction("ldr x1, [sp, #0]");                                    // wrapper_ptr
    emitter.instruction("ldr x2, [sp, #8]");                                    // wrapper_len
    abi::emit_call_label(emitter, "__rt_hash_get");                             // look the wrapper's option map up
    emitter.instruction("cbz x0, __rt_cop_miss");                               // the wrapper has no option map

    // -- hash_get(sub, option) → any value shape counts --
    emitter.instruction("mov x0, x1");                                          // the wrapper's option hash
    emitter.instruction("ldr x1, [sp, #16]");                                   // opt_ptr
    emitter.instruction("ldr x2, [sp, #24]");                                   // opt_len
    abi::emit_call_label(emitter, "__rt_hash_get");                             // look the option key up
    emitter.instruction("b __rt_cop_done");                                     // x0 is already the found flag

    emitter.label("__rt_cop_miss");
    emitter.instruction("mov x0, #0");                                          // the key does not exist
    emitter.label("__rt_cop_done");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the presence flag
}

/// Emits the Linux x86_64 presence probe.
fn emit_context_option_present_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: context_option_present ---");
    emitter.label_global("__rt_context_option_present");

    // rbp-relative frame:
    //   [rbp -  8] wrapper_ptr    [rbp - 16] wrapper_len
    //   [rbp - 24] opt_ptr        [rbp - 32] opt_len
    emitter.instruction("push rbp");                                            // save caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish runtime frame pointer
    emitter.instruction("sub rsp, 32");                                         // reserve the lookup spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // wrapper_ptr
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // wrapper_len
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // opt_ptr
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // opt_len

    // -- load the active or request-default options hash --
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_stream_context_options", 0);
    emitter.instruction("test rdi, rdi");                                       // an explicit scope wins
    emitter.instruction("jnz __rt_cop_have_options_x");                         // an explicit scope wins
    abi::emit_load_symbol_to_reg(emitter, "r10", "_stream_current_context_handle", 0);
    emitter.instruction("test r10, r10");                                       // is a context scope active?
    emitter.instruction("jnz __rt_cop_have_options_x");                         // an explicit empty scope masks the default
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_stream_default_context_handle", 0);
    emitter.instruction("test rdi, rdi");                                       // was a default context ever created?
    emitter.instruction("jz __rt_cop_miss_x");                                  // no default context
    abi::emit_call_label(emitter, "__rt_context_state");                        // resolve its ContextState
    emitter.instruction("test rax, rax");                                       // did the default context resolve?
    emitter.instruction("jz __rt_cop_miss_x");                                  // a closed default context has no options
    emitter.instruction("mov rdi, QWORD PTR [rax]");                            // CONTEXT_OPTIONS_OFFSET
    emitter.label("__rt_cop_have_options_x");
    emitter.instruction("test rdi, rdi");                                       // no options table means the key is absent
    emitter.instruction("jz __rt_cop_miss_x");                                  // no options table means the key is absent

    // -- hash_get(top, wrapper) → sub-hash --
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // wrapper_ptr
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // wrapper_len
    abi::emit_call_label(emitter, "__rt_hash_get");                             // look the wrapper's option map up
    emitter.instruction("test rax, rax");                                       // the wrapper has no option map
    emitter.instruction("jz __rt_cop_miss_x");                                  // the wrapper has no option map

    // -- hash_get(sub, option) → any value shape counts --
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // opt_ptr
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // opt_len
    abi::emit_call_label(emitter, "__rt_hash_get");                             // look the option key up
    emitter.instruction("jmp __rt_cop_done_x");                                 // rax is already the found flag

    emitter.label("__rt_cop_miss_x");
    emitter.instruction("xor eax, eax");                                        // the key does not exist
    emitter.label("__rt_cop_done_x");
    emitter.instruction("add rsp, 32");                                         // release the spill slots
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return the presence flag
}
