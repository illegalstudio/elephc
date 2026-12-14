//! Purpose:
//! Emits the `__rt_php_input` runtime helper: backs `file_get_contents('php://input')`
//! in `--web` builds by copying the captured HTTP request body into an owned PHP
//! string. Mirrors the `__rt_stdout_write` web-gating discipline.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - The EIR lowering of a literal `file_get_contents("php://input")` calls this label.
//!
//! Key details:
//! - The result follows the `box_owned_string_or_false_result` convention: a string
//!   pointer/length in `x1`/`x2` (AArch64) or `rax`/`rdx` (x86_64); a null pointer
//!   boxes to PHP `false`.
//! - In a `--web` build it reads the body via the bridge getters `elephc_web_body_ptr`
//!   / `elephc_web_body_len` and copies it with `__rt_ptr_read_string` (always emitted
//!   under `--web` because the web prelude's $_POST path uses `ptr_read_string`). In a
//!   non-web build it returns a null pointer (→ `false`) and never references the
//!   web-only bridge symbols, so non-web binaries link without them.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_php_input` runtime helper for the active target.
///
/// When `web` is true, returns the captured request body as an owned PHP string. When `web` is
/// false there is no body to return — and php answers the EMPTY STRING for that, in CLI, whether
/// or not stdin holds anything. Both arms end at the same place: a real pointer of length zero,
/// which is how `file_get_contents()` already tells `""` from `false`.
pub fn emit_php_input(emitter: &mut Emitter, web: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_php_input_x86_64(emitter, web);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: php_input (file_get_contents('php://input')) ---");
    emitter.label_global("__rt_php_input");

    emitter.instruction("sub sp, sp, #16");                                     // frame: save the return address and spill the body length across calls
    emitter.instruction("str x30, [sp]");                                       // preserve the caller return address before the nested helper calls

    if web {
        emitter.bl_c("elephc_web_body_len");                                    // x0 = request body length (i64) from the bridge
        emitter.instruction("str x0, [sp, #8]");                                // spill the length across the body-pointer call
        emitter.bl_c("elephc_web_body_ptr");                                    // x0 = pointer to the request body bytes from the bridge
        emitter.instruction("ldr x1, [sp, #8]");                                // reload the body length into the ptr_read_string length argument
        emitter.instruction("bl __rt_ptr_read_string");                         // copy the body into an owned PHP string (x1=ptr, x2=len out)
        emitter.instruction("cbnz x1, __rt_php_input_ret");                     // a body of its own: hand it back
    }
    // No body at all, in either build: php answers "" and not false.
    crate::codegen::abi::emit_symbol_address(emitter, "x1", "_rt_diag_nl");     // any real address; the length is what makes it empty
    emitter.instruction("mov x2, #0");                                          // move the value
    emitter.label("__rt_php_input_ret");

    emitter.instruction("ldr x30, [sp]");                                       // restore the caller return address
    emitter.instruction("add sp, sp, #16");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the x86_64 Linux variant of `__rt_php_input`.
fn emit_php_input_x86_64(emitter: &mut Emitter, web: bool) {
    emitter.blank();
    emitter.comment("--- runtime: php_input (file_get_contents('php://input')) ---");
    emitter.label_global("__rt_php_input");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before any nested helper calls
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the helper
    emitter.instruction("sub rsp, 16");                                         // reserve an aligned spill slot for the body length

    if web {
        emitter.bl_c("elephc_web_body_len");                                    // rax = request body length (i64) from the bridge
        emitter.instruction("mov QWORD PTR [rbp - 8], rax");                    // spill the length across the body-pointer call
        emitter.bl_c("elephc_web_body_ptr");                                    // rax = pointer to the request body bytes from the bridge
        emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                    // reload the body length into the ptr_read_string length argument
        emitter.instruction("call __rt_ptr_read_string");                       // copy the body into an owned PHP string (rax=ptr, rdx=len out)
        emitter.instruction("test rax, rax");                                   // test the flag or mask
        emitter.instruction("jnz __rt_php_input_ret_x86");                      // a body of its own: hand it back
    }
    // No body at all, in either build: php answers "" and not false.
    crate::codegen::abi::emit_symbol_address(emitter, "rax", "_rt_diag_nl");    // any real address; the length is what makes it empty
    emitter.instruction("xor edx, edx");                                        // apply the arithmetic operation
    emitter.label("__rt_php_input_ret_x86");

    emitter.instruction("add rsp, 16");                                         // release the aligned spill slot
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller
}
