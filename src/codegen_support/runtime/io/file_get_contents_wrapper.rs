//! Purpose:
//! Emits `__rt_file_get_contents_wrapper`, the `file_get_contents()` read path for a
//! `scheme://` URL backed by a registered userspace stream wrapper.
//!
//! Called from:
//! - `crate::codegen_support::runtime::io::file_get_contents_url` before its filesystem
//!   fallback.
//!
//! Key details:
//! - Opens through `__rt_fopen` so the wrapper's `stream_open` runs with the active stream
//!   context, drains through `__rt_stream_get_contents`, then closes the synthetic fd with
//!   `__rt_user_wrapper_fclose`.
//! - Returns the same owned string pointer/length pair as `__rt_file_get_contents`; a null
//!   pointer means PHP `false` and emits the standard failure warning.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use elephc_memoir::buffers::wrapper_read_owners::WrapperReadOwners;

/// Prefix of PHP's path-carrying wrapper failure warning.
const WRAPPER_FAILED_PREFIX: &str = "Warning: file_get_contents(";
/// Suffix of PHP's path-carrying wrapper failure warning.
const WRAPPER_FAILED_SUFFIX: &str = "): Failed to open stream: operation failed\n";

/// Emits the wrapper-backed `file_get_contents()` helper for the active target.
pub fn emit_file_get_contents_wrapper(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
        return;
    }
    emit_aarch64(emitter);
}

/// AArch64 helper: x1/x2 = path, x1/x2 = owned string on return.
fn emit_aarch64(emitter: &mut Emitter) {
    let owners = WrapperReadOwners::new(emitter.target.arch);
    emitter.blank();
    emitter.comment("--- runtime: file_get_contents_wrapper ---");
    emitter.label_global("__rt_file_get_contents_wrapper");

    abi::emit_frame_prologue(emitter, WrapperReadOwners::FRAME_BYTES);
    emitter.instruction("str x1, [sp, #0]");                                    // save the wrapper path pointer
    emitter.instruction("str x2, [sp, #8]");                                    // save the wrapper path length

    abi::emit_symbol_address(emitter, "x3", "_meta_mode_rb");                   // pass the shared "rb" read mode
    emitter.instruction("mov x4, #2");                                          // strlen("rb")
    emitter.instruction("bl __rt_fopen");                                       // x0 = synthetic wrapper fd, or -1 on failure
    emitter.instruction("cmp x0, #0");                                          // did the wrapper refuse the URL?
    emitter.instruction("b.lt __rt_fgcw_fail");                                 // return PHP false and warn
    owners.emit_publish_fd(emitter);
    owners.emit_load_fd(emitter);
    abi::emit_call_label(emitter, "__rt_stream_get_contents");
    owners.emit_close_and_take(emitter, "__rt_fgcw_result_adopted");
    abi::emit_frame_restore(emitter, WrapperReadOwners::FRAME_BYTES);
    abi::emit_return(emitter);

    emitter.label("__rt_fgcw_fail");
    abi::emit_symbol_address(emitter, "x1", "_diag_fgc_wrapper_prefix");        // warning prefix "Warning: file_get_contents("
    emitter.instruction(&format!("mov x2, #{}", WRAPPER_FAILED_PREFIX.len()));  // prefix byte length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // start the path-carrying warning
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload the wrapper path pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the wrapper path length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the failing URL
    abi::emit_symbol_address(emitter, "x1", "_diag_fgc_wrapper_suffix");        // warning suffix ": Failed to open stream: operation failed"
    emitter.instruction(&format!("mov x2, #{}", WRAPPER_FAILED_SUFFIX.len()));  // suffix byte length
    emitter.instruction("bl __rt_diag_warning");                                // finish and dispatch the warning
    emitter.instruction("mov x1, #0");                                          // null string pointer → PHP false
    emitter.instruction("mov x2, #0");                                          // zero failure length
    abi::emit_frame_restore(emitter, WrapperReadOwners::FRAME_BYTES);
    abi::emit_return(emitter);
}

/// x86_64 helper: rax/rdx = path, rax/rdx = owned string on return.
fn emit_x86_64(emitter: &mut Emitter) {
    let owners = WrapperReadOwners::new(emitter.target.arch);
    emitter.blank();
    emitter.comment("--- runtime: file_get_contents_wrapper ---");
    emitter.label_global("__rt_file_get_contents_wrapper");

    abi::emit_frame_prologue(emitter, WrapperReadOwners::FRAME_BYTES);
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the wrapper path pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the wrapper path length

    abi::emit_symbol_address(emitter, "rdi", "_meta_mode_rb");                  // pass the shared "rb" read mode
    emitter.instruction("mov rsi, 2");                                          // strlen("rb")
    emitter.instruction("call __rt_fopen");                                     // rax = synthetic wrapper fd, or -1 on failure
    emitter.instruction("cmp rax, 0");                                          // did the wrapper refuse the URL?
    emitter.instruction("jl __rt_fgcw_fail_x86");                               // return PHP false and warn
    owners.emit_publish_fd(emitter);
    owners.emit_load_fd(emitter);
    abi::emit_call_label(emitter, "__rt_stream_get_contents");
    owners.emit_close_and_take(emitter, "__rt_fgcw_result_adopted_x86");
    abi::emit_frame_restore(emitter, WrapperReadOwners::FRAME_BYTES);
    abi::emit_return(emitter);

    emitter.label("__rt_fgcw_fail_x86");
    abi::emit_symbol_address(emitter, "rdi", "_diag_fgc_wrapper_prefix");       // warning prefix "Warning: file_get_contents("
    emitter.instruction(&format!("mov esi, {}", WRAPPER_FAILED_PREFIX.len()));  // prefix byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // start the path-carrying warning
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the wrapper path pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the wrapper path length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the failing URL
    abi::emit_symbol_address(emitter, "rdi", "_diag_fgc_wrapper_suffix");       // warning suffix ": Failed to open stream: operation failed"
    emitter.instruction(&format!("mov esi, {}", WRAPPER_FAILED_SUFFIX.len()));  // suffix byte length
    emitter.instruction("call __rt_diag_warning");                              // finish and dispatch the warning
    emitter.instruction("xor eax, eax");                                        // null string pointer → PHP false
    emitter.instruction("xor edx, edx");                                        // zero failure length
    abi::emit_frame_restore(emitter, WrapperReadOwners::FRAME_BYTES);
    abi::emit_return(emitter);
}
