//! Purpose:
//! Emits status/header helpers and joins shared MIME state when mbstring is selected.
//! Web builds also forward accepted headers to their response sink.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - The EIR lowering of the `http_response_code` / `header` / `flush` builtins calls these labels.
//!
//! Key details:
//! - Web builds forward status/header operations through their bridge setters.
//! - Mbstring builds additionally track validated MIME metadata outside the web bridge.
//! - Non-web binaries never reference web bridge symbols.
//! - `__rt_http_response_code`: status code in the first int arg register
//!   (`x0`/`rdi`); returns the resulting status in `x0`/`rax`.
//! - `__rt_header`: the four `header()` C-ABI args are already in the integer
//!   argument registers (`x0`=line ptr, `x1`=len, `x2`=replace, `x3`=code; x86_64
//!   `rdi`/`rsi`/`rdx`/`rcx`); the routine forwards them unchanged. No result.
//! - `__rt_flush`: no arguments, no result. Under `--web` it freezes the headers as the
//!   first output would and sends them before any body; elsewhere it does nothing.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_http_response_code` runtime helper.
///
/// Input: the status code in the first integer argument register. Output: the
/// resulting status as an int in the result register. In `--web` it calls
/// `elephc_web_set_status` (which reads the code and returns the previous status);
/// in non-web it returns 0 without referencing the bridge.
pub fn emit_http_response_code(emitter: &mut Emitter, web: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_http_response_code_x86_64(emitter, web);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: http_response_code ---");
    emitter.label_global("__rt_http_response_code");

    emitter.instruction("sub sp, sp, #16");                                     // frame so the bridge call can clobber the link register
    emitter.instruction("str x30, [sp]");                                       // save the caller return address before the nested call

    if web {
        emitter.bl_c("elephc_web_set_status");                                  // x0 = previous status; sets the status when the code is > 0
    } else {
        emitter.instruction("mov x0, #0");                                      // non-web: no status machinery, return 0
    }

    emitter.instruction("ldr x30, [sp]");                                       // restore the caller return address
    emitter.instruction("add sp, sp, #16");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the caller (result in x0)
}

/// Emits the x86_64 Linux variant of `__rt_http_response_code`.
fn emit_http_response_code_x86_64(emitter: &mut Emitter, web: bool) {
    emitter.blank();
    emitter.comment("--- runtime: http_response_code ---");
    emitter.label_global("__rt_http_response_code");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer and align rsp for the call
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base

    if web {
        emitter.bl_c("elephc_web_set_status");                                  // rax = previous status; sets the status when the code is > 0
    } else {
        emitter.instruction("xor eax, eax");                                    // non-web: no status machinery, return 0
    }

    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller (result in rax)
}

/// Emits the `__rt_header` runtime helper.
///
/// The four `header()` C-ABI arguments (line pointer, line length, `$replace`,
/// `$response_code`) are already in the integer argument registers when this is
/// called. Mbstring builds validate response metadata before optional web publication.
/// Other builds retain their existing web-forwarding or CLI no-op behavior.
pub fn emit_header(emitter: &mut Emitter, web: bool, mbstring: bool) {
    if mbstring {
        super::response_metadata::emit_header(emitter, web);
        return;
    }
    if emitter.target.arch == Arch::X86_64 {
        emit_header_x86_64(emitter, web);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: header ---");
    emitter.label_global("__rt_header");

    if web {
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // save frame/link registers (the forward call clobbers x30)
        emitter.instruction("mov x29, sp");                                     // establish a frame pointer for the call
        emitter.bl_c("elephc_web_header");                                      // forward (x0=ptr, x1=len, x2=replace, x3=code) to the bridge
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore frame/link registers
    }

    emitter.instruction("ret");                                                 // return to the caller (header() is void)
}

/// Emits the x86_64 Linux variant of `__rt_header`.
fn emit_header_x86_64(emitter: &mut Emitter, web: bool) {
    emitter.blank();
    emitter.comment("--- runtime: header ---");
    emitter.label_global("__rt_header");

    if web {
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer and align rsp for the call
        emitter.instruction("mov rbp, rsp");                                    // establish a stable frame base
        emitter.bl_c("elephc_web_header");                                      // forward (rdi=ptr, rsi=len, rdx=replace, rcx=code) to the bridge
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
    }

    emitter.instruction("ret");                                                 // return to the caller (header() is void)
}

/// Emits the `__rt_flush` runtime helper behind PHP `flush()`.
///
/// Terminal output is written unbuffered, so the only thing left to flush is a web response's
/// head: `elephc_web_flush` sends the status and headers to the client before any body, and an
/// mbstring build first commits its header metadata as the first output does, so a later
/// `header()` reports that headers were already sent. Outside `--web` it is a no-op, as PHP's
/// CLI `flush()` leaves `headers_sent()` false.
pub fn emit_flush(emitter: &mut Emitter, web: bool, mbstring: bool) {
    // PHP's CLI `flush()` sends no headers, so only a web build has a response head to commit.
    let commit = web && mbstring;
    emitter.blank();
    emitter.comment("--- runtime: flush ---");
    emitter.label_global("__rt_flush");
    if emitter.target.arch == Arch::AArch64 {
        // -- set up the helper frame --
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // keep the caller linkage across the bridge calls
        emitter.instruction("mov x29, sp");                                     // establish the helper frame
        if commit {
            // -- commit the mbstring response head --
            emitter.instruction("mov x0, #1");                                  // commit as a nonempty terminal write would
            emitter.bl_c("elephc_mbstring_response_commit_v1");
            emitter.instruction("cbnz x0, __rt_flush_fatal");                   // stop after an invalid request-state boundary
        }
        if web {
            // -- send the web response head --
            emitter.bl_c("elephc_web_flush");                                   // send the status and headers if no output has yet
        }
        // -- tear down the frame and return --
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore the caller linkage
        emitter.instruction("ret");                                             // return without a PHP value
        if commit {
            emitter.label("__rt_flush_fatal");
            // -- exit on a fatal bridge failure --
            emitter.instruction("mov x0, #1");                                  // preserve a nonzero exit status for a fatal bridge failure
            emitter.bl_c("exit");
        }
    } else {
        // -- set up the helper frame --
        emitter.instruction("push rbp");                                        // keep the caller frame and align rsp for the bridge calls
        emitter.instruction("mov rbp, rsp");                                    // establish the helper frame
        if commit {
            // -- commit the mbstring response head --
            emitter.instruction("mov edi, 1");                                  // commit as a nonempty terminal write would
            emitter.bl_c("elephc_mbstring_response_commit_v1");
            emitter.instruction("test eax, eax");                               // detect a fatal request-state boundary
            emitter.instruction("jnz __rt_flush_fatal");                        // stop rather than continue without response state
        }
        if web {
            // -- send the web response head --
            emitter.bl_c("elephc_web_flush");                                   // send the status and headers if no output has yet
        }
        // -- tear down the frame and return --
        emitter.instruction("pop rbp");                                         // restore the caller frame
        emitter.instruction("ret");                                             // return without a PHP value
        if commit {
            emitter.label("__rt_flush_fatal");
            // -- exit on a fatal bridge failure --
            emitter.instruction("mov edi, 1");                                  // preserve a nonzero exit status for a fatal bridge failure
            emitter.bl_c("exit");
        }
    }
}
