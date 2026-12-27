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
//!   (`x0`/`rdi`); returns a boxed `int|bool` in `x0`/`rax`.
//! - `__rt_header`: the four `header()` C-ABI args are already in the integer
//!   argument registers (`x0`=line ptr, `x1`=len, `x2`=replace, `x3`=code; x86_64
//!   `rdi`/`rsi`/`rdx`/`rcx`); the routine forwards them unchanged. No result.
//! - `__rt_flush`: no arguments, no result. Under `--web` it freezes the headers as the
//!   first output would and sends them before any body; elsewhere it does nothing.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

use super::headers_sent::{branch_if_nonzero, branch_if_zero, CLI_STATUS, HEADERS_SENT};

/// Emits the `__rt_http_response_code` runtime helper.
///
/// Input: the new status in the first integer argument register, zero to read the current one.
/// Output: a fresh Mixed cell the caller owns, PHP's `int|bool`. Reading answers the status, or
/// false before one is set outside `--web`. Setting answers the previous status, or true when
/// there was none, and warns and answers false once the headers are sent.
pub fn emit_http_response_code(emitter: &mut Emitter, web: bool) {
    let arm = emitter.target.arch == Arch::AArch64;
    let code = abi::int_arg_reg_name(emitter.target, 0);
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    emitter.blank();
    emitter.comment("--- runtime: http_response_code ---");
    emitter.label_global("__rt_http_response_code");
    abi::emit_frame_prologue(emitter, 32);
    branch_if_zero(emitter, code, "__rt_http_response_code_apply");
    // -- a status set after the headers were sent changes nothing --
    abi::emit_load_symbol_to_reg(emitter, scratch, HEADERS_SENT, 0);
    branch_if_zero(emitter, scratch, "__rt_http_response_code_apply");
    abi::emit_call_label(emitter, "__rt_status_sent_warning");
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_jump(emitter, "__rt_http_response_code_bool");
    emitter.label("__rt_http_response_code_apply");
    if web {
        // -- the bridge answers the previous status and ignores a zero code --
        emitter.bl_c("elephc_web_set_status");
        abi::emit_jump(emitter, "__rt_http_response_code_int");
    } else {
        // -- without a web response the status is only remembered --
        abi::emit_store_to_sp(emitter, code, 0);
        abi::emit_load_symbol_to_reg(emitter, result, CLI_STATUS, 0);
        abi::emit_load_temporary_stack_slot(emitter, scratch, 0);
        branch_if_zero(emitter, scratch, "__rt_http_response_code_known");
        abi::emit_store_reg_to_symbol(emitter, scratch, CLI_STATUS, 0);
        branch_if_nonzero(emitter, result, "__rt_http_response_code_int");
        abi::emit_load_int_immediate(emitter, result, 1);
        abi::emit_jump(emitter, "__rt_http_response_code_bool");
        emitter.label("__rt_http_response_code_known");
        branch_if_nonzero(emitter, result, "__rt_http_response_code_int");
    }
    // -- box the answer --
    for (label, tag) in [("__rt_http_response_code_bool", 3), ("__rt_http_response_code_int", 0)] {
        emitter.label(label);
        if arm {
            emitter.instruction("mov x1, x0");                                  // the answer becomes the box payload
            emitter.instruction("mov x2, xzr");                                 // scalars do not use the high payload word
        } else {
            emitter.instruction("mov rdi, rax");                                // the answer becomes the box payload
            emitter.instruction("xor esi, esi");                                // scalars do not use the high payload word
        }
        abi::emit_load_int_immediate(emitter, result, tag);
        if tag != 0 {
            abi::emit_jump(emitter, "__rt_http_response_code_box");
        }
    }
    emitter.label("__rt_http_response_code_box");
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Emits the `__rt_header` runtime helper.
///
/// The four `header()` C-ABI arguments (line pointer, line length, `$replace`,
/// `$response_code`) are already in the integer argument registers when this is called. A call
/// made after the headers were sent warns and changes nothing. Mbstring builds then validate
/// response metadata before optional web publication; other builds forward to the web bridge.
/// Outside `--web` the line is checked and its status remembered, for `http_response_code()`.
pub fn emit_header(emitter: &mut Emitter, web: bool, mbstring: bool) {
    emitter.blank();
    emitter.comment("--- runtime: header ---");
    emitter.label_global("__rt_header");
    let scratch = abi::secondary_scratch_reg(emitter);
    // -- refuse the header once output has sent the others --
    abi::emit_load_symbol_to_reg(emitter, scratch, HEADERS_SENT, 0);
    branch_if_zero(emitter, scratch, "__rt_header_open");
    abi::emit_jump(emitter, "__rt_headers_sent_warning");
    emitter.label("__rt_header_open");
    if mbstring {
        super::response_metadata::emit_header(emitter, web);
        if !web {
            super::header_line::emit_status(emitter);
        }
        return;
    }
    if web {
        abi::emit_frame_prologue(emitter, 16);
        emitter.bl_c("elephc_web_header");
        abi::emit_frame_restore(emitter, 16);
        abi::emit_return(emitter);
        return;
    }
    // -- check the line, then remember the status it sets --
    let [pointer, length, status, code] = [0, 1, 2, 3].map(|index| abi::int_arg_reg_name(emitter.target, index));
    abi::emit_frame_prologue(emitter, 48);
    branch_if_zero(emitter, length, "__rt_header_done");
    for (register, offset) in [(pointer, 0), (length, 8), (code, 16)] {
        abi::emit_store_to_sp(emitter, register, offset);
    }
    abi::emit_call_label(emitter, "__rt_header_check");
    branch_if_zero(emitter, abi::int_result_reg(emitter), "__rt_header_done");
    for (register, offset) in [(pointer, 0), (length, 8), (status, 16)] {
        abi::emit_load_temporary_stack_slot(emitter, register, offset);
    }
    abi::emit_call_label(emitter, "__rt_header_status");
    emitter.label("__rt_header_done");
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
    super::header_line::emit_check(emitter);
    super::header_line::emit_status(emitter);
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
    if web {
        // -- the head leaves without any output, so no start location is recorded --
        let scratch = abi::secondary_scratch_reg(emitter);
        abi::emit_load_int_immediate(emitter, scratch, 1);
        abi::emit_store_reg_to_symbol(emitter, scratch, HEADERS_SENT, 0);
    }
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
