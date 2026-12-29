//! Purpose:
//! Emits the `__rt_stdout_write` runtime helper: the single indirection every
//! terminal stdout write travels through. Keeps the plain `write(1, …)` syscall
//! and the print_r, output-buffering (`ob_*`), and optional `--web` capture
//! branches in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - Calling convention (matches the C ABI of `elephc_web_write`): byte pointer
//!   in `x0`/`rdi`, length in `x1`/`rsi`. No return value.
//! - The `--web` capture branch (flag load + `elephc_web_write` call) is emitted
//!   ONLY when `web == true`. Non-web binaries never reference `_elephc_web_capture`
//!   or `elephc_web_write`, so they link without the (web-only) bridge symbol.
//! - The capture branch calls a C function, so a minimal frame is set up on every
//!   path: save/restore `x29`/`x30` (AArch64) and keep `rsp` 16-byte aligned across
//!   the `call` (x86_64), then `ret`.
//! - Mbstring response commitment follows return-mode capture, handler suppression, and buffers.
//! - `--web` drops terminal bytes while `_web_output_discard` is set (the per-request reset runs
//!   destructors), after the capture branches, so `ob_*` and `print_r(..., true)` still capture.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

use super::fwrite::EINTR;

/// Emits the `__rt_stdout_write` runtime helper.
///
/// Inputs: byte pointer in `x0`/`rdi`, length in `x1`/`rsi`. No result.
///
/// After capture and buffering, non-web output uses the platform `write(1, ptr, len)`
/// syscall. Mbstring builds first commit response metadata for nonempty terminal bytes.
/// When `web` is true, the terminal path loads the
/// `_elephc_web_capture` flag: a zero flag takes the same syscall path, while a
/// non-zero flag tail-calls `elephc_web_write(ptr, len)` so the `--web` bridge can
/// capture the per-request response body.
///
/// Dispatches to `emit_stdout_write_x86_64` on x86_64; uses the AArch64 path
/// for every supported AArch64 target otherwise.
pub fn emit_stdout_write(emitter: &mut Emitter, web: bool, mbstring: bool, ffi: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_stdout_write_x86_64(emitter, web, mbstring, ffi);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: stdout_write ---");
    emitter.label_global("__rt_stdout_write");

    // -- set up a minimal frame so the capture branch can call a C function --
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save frame pointer and return address (the capture branch clobbers x30)
    emitter.instruction("mov x29, sp");                                         // establish a frame pointer for the call

    // -- fatal display_errors route: a runtime fatal report sets _rt_fatal_route (1 discard,
    //    2 raw stderr, 3 raw stderr dropping the report's leading newline) so the text
    //    follows php's display_errors decision. Zero is every ordinary write and costs one
    //    load and one branch. --
    crate::codegen::abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_fatal_route", 0); // load the fatal-report route
    emitter.instruction("cbz x9, __rt_stdout_write_route_normal");              // no fatal report is routing: take the ordinary output path
    emitter.instruction("cmp x9, #1");                                          // does display_errors=0 discard the report?
    emitter.instruction("b.eq __rt_stdout_write_done");                         // display_errors=0: the report prints nothing
    emitter.instruction("cmp x9, #3");                                          // is this the report's first stderr write?
    emitter.instruction("b.ne __rt_stdout_write_route_stderr");                 // later writes go to stderr unchanged
    emitter.instruction("mov x9, #2");                                          // route 2 = raw stderr for the rest of the report
    crate::codegen::abi::emit_store_reg_to_symbol(emitter, "x9", "_rt_fatal_route", 0); // the leading newline is handled once
    emitter.instruction("cbz x1, __rt_stdout_write_route_stderr");              // an empty write has no newline to drop
    emitter.instruction("ldrb w9, [x0]");                                       // inspect the report's first byte
    emitter.instruction("cmp w9, #10");                                         // is it the stdout-form leading newline?
    emitter.instruction("b.ne __rt_stdout_write_route_stderr");                 // keep any other first byte
    emitter.instruction("add x0, x0, #1");                                      // php's stderr form starts at `Fatal error:`, without the blank line
    emitter.instruction("sub x1, x1, #1");                                      // one byte fewer to write
    emitter.label("__rt_stdout_write_route_stderr");
    emitter.instruction("mov x2, x1");                                          // syscall len = incoming length
    emitter.instruction("mov x1, x0");                                          // syscall buf = incoming byte pointer
    emitter.instruction("mov x0, #2");                                          // syscall fd = stderr
    emitter.syscall(4);
    emitter.instruction("b __rt_stdout_write_done");                            // the report bytes are written
    emitter.label("__rt_stdout_write_route_normal");

    // -- print_r return-mode capture: when _print_r_mode is set, append the
    //    bytes to the capture buffer instead of writing to stdout. The flag is
    //    only ever non-zero during an active print_r($value, true) rendering,
    //    so non-print_r output is unaffected. --
    crate::codegen::abi::emit_symbol_address(emitter, "x9", "_print_r_mode");   // materialize the address of the print_r capture-mode flag
    emitter.instruction("ldr x9, [x9]");                                        // load the print_r capture-mode flag
    emitter.instruction("cbz x9, __rt_stdout_write_pr_inactive");               // capture disabled - fall through to the web/syscall path
    emitter.instruction("bl __rt_pr_append");                                   // capture enabled - append the bytes (ptr=x0, len=x1) to the capture buffer
    emitter.instruction("b __rt_stdout_write_done");                            // capture handled the bytes - skip the syscall path
    emitter.label("__rt_stdout_write_pr_inactive");

    // -- user output-handler guard: PHP discards output produced inside an
    //    ob_start() handler; drop the bytes while _ob_in_handler is set. --
    crate::codegen::abi::emit_symbol_address(emitter, "x9", "_ob_in_handler");  // materialize the address of the in-handler flag
    emitter.instruction("ldr x9, [x9]");                                        // load the in-handler flag
    emitter.instruction("cbnz x9, __rt_stdout_write_done");                     // inside a handler - discard the bytes entirely

    // -- output-buffering capture: while the ob_* stack is non-empty, append the
    //    bytes to the top output buffer instead of writing to the terminal. The
    //    flush helpers temporarily decrement _ob_level before re-entering this
    //    routine so parent-buffer routing keeps working. --
    crate::codegen::abi::emit_symbol_address(emitter, "x9", "_ob_level");       // materialize the address of the output-buffer stack depth
    emitter.instruction("ldr x9, [x9]");                                        // load the output-buffer stack depth
    emitter.instruction("cbz x9, __rt_stdout_write_ob_inactive");               // no active output buffer - fall through to the web/syscall path
    emitter.instruction("bl __rt_ob_append");                                   // append the bytes (ptr=x0, len=x1) to the top output buffer
    emitter.instruction("b __rt_stdout_write_done");                            // capture handled the bytes - skip the syscall path
    emitter.label("__rt_stdout_write_ob_inactive");

    if web {
        // -- the web reset runs destructors between two responses: what reaches the terminal
        //    then belongs to neither response and is dropped (captures above still ran) --
        let discard = crate::codegen_support::runtime::data::WEB_OUTPUT_DISCARD;
        crate::codegen::abi::emit_load_symbol_to_reg(emitter, "x9", discard, 0); // load the web reset's output-discard flag
        emitter.instruction("cbnz x9, __rt_stdout_write_done");                 // inside the web reset: drop the terminal bytes
    }

    if mbstring { super::response_metadata::commit(emitter); }

    if ffi {
        // -- publish the built-in terminal writer for the bridge's default zend_write --
        let sink = emitter.target.extern_symbol("elephc_stdout_terminal");
        crate::codegen::abi::emit_symbol_address(emitter, "x9", &sink);          // resolve the terminal-writer slot
        crate::codegen::abi::emit_local_symbol_address(emitter, "x10", "__rt_stdout_write_builtin"); // address of the built-in terminal writer
        emitter.instruction("str x10, [x9]");                                   // publish the terminal writer for the default zend_write

        // -- replaceable zend_write hook (FFI programs): call the current C function --
        let hook = emitter.target.extern_symbol("elephc_zend_write_current");
        crate::codegen::abi::emit_symbol_address(emitter, "x9", &hook);         // resolve the replaceable zend_write slot
        emitter.instruction("ldr x9, [x9]");                                    // load the current writer (0 = built-in terminal)
        emitter.instruction("cbz x9, __rt_stdout_write_no_hook");               // no hook - use the built-in terminal writer
        emitter.instruction("blr x9");                                          // call the writer with (ptr=x0, len=x1)
        emitter.instruction("b __rt_stdout_write_done");                        // the writer handled the bytes
        emitter.label("__rt_stdout_write_no_hook");
        emitter.instruction("bl __rt_stdout_write_builtin");                    // no writer installed - use the built-in terminal path
        emitter.instruction("b __rt_stdout_write_done");                        // the terminal path handled the bytes
    } else {
        emit_terminal_arm(emitter, web, "__rt_stdout_write_done");
    }

    emitter.label("__rt_stdout_write_done");
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore frame pointer and return address
    emitter.instruction("ret");                                                 // return to caller

    if ffi {
        emitter.label("__rt_stdout_write_builtin");
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // save frame pointer and return address for the terminal call
        emitter.instruction("mov x29, sp");                                     // establish a frame pointer for the capture call
        emit_terminal_arm(emitter, web, "__rt_stdout_write_builtin_done");
        emitter.label("__rt_stdout_write_builtin_done");
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore frame pointer and return address
        emitter.instruction("ret");                                             // return to the default writer
    }
}

/// Emits the AArch64 web/syscall terminal path.
fn emit_terminal_arm(emitter: &mut Emitter, web: bool, done_label: &str) {
    if web {
        // -- web build: route through elephc_web_write when capture is enabled --
        let capture_symbol = emitter.target.extern_symbol("elephc_web_capture");
        crate::codegen_support::abi::emit_symbol_address(emitter, "x9", &capture_symbol);
        emitter.instruction("ldrb w9, [x9]");                                   // load the low byte of the output-capture flag
        emitter.instruction("cbz x9, __rt_stdout_write_syscall");               // capture disabled - fall through to the plain write syscall
        emitter.bl_c("elephc_web_write");                                       // capture enabled - append the bytes to the current request's response body
        emitter.instruction(&format!("b {done_label}"));                        // capture handled the bytes - skip the syscall path
    }

    // -- plain write(1, ptr, len) syscall path --
    emitter.label("__rt_stdout_write_syscall");
    if emitter.phpext_output {
        emitter.bl_c("elephc_php_write");                                        // park native state while PHP handles output and possible reentry
        crate::codegen_support::cdylib::emit_host_callback_check(emitter, done_label);
    }
    if aborts_on_write_failure(emitter, web) {
        emit_checked_write_aarch64(emitter);
    } else {
        emitter.instruction("mov x2, x1");                                      // syscall len = incoming length (move before x1 is overwritten)
        emitter.instruction("mov x1, x0");                                      // syscall buf = incoming byte pointer
        emitter.instruction("mov x0, #1");                                      // syscall fd = stdout
        emitter.syscall(4);
    }
}

/// Emits the x86_64 Linux variant of the `__rt_stdout_write` runtime helper.
///
/// Inputs: byte pointer in `rdi`, length in `rsi`. No result. Establishes an
/// `rbp` frame (which leaves `rsp` 16-byte aligned for the capture branch's
/// `call`), then either tail-calls `elephc_web_write` or performs the Linux
/// `write` syscall (`rax=1`, `rdi=fd`, `rsi=buf`, `rdx=len`).
fn emit_stdout_write_x86_64(emitter: &mut Emitter, web: bool, mbstring: bool, ffi: bool) {
    emitter.blank();
    emitter.comment("--- runtime: stdout_write ---");
    emitter.label_global("__rt_stdout_write");

    // -- set up a minimal frame; after `push rbp` rsp is 16-byte aligned for the call --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer and align rsp for the capture-branch call
    emitter.instruction("mov rbp, rsp");                                        // establish a frame base

    // -- fatal display_errors route: see the AArch64 variant (1 discard, 2 raw stderr) --
    crate::codegen::abi::emit_load_symbol_to_reg(emitter, "r11", "_rt_fatal_route", 0); // load the fatal-report route
    emitter.instruction("test r11, r11");                                       // is a fatal report routing its text?
    emitter.instruction("jz __rt_stdout_write_route_normal");                   // no fatal report is routing: take the ordinary output path
    emitter.instruction("cmp r11, 1");                                          // does display_errors=0 discard the report?
    emitter.instruction("je __rt_stdout_write_done");                           // display_errors=0: the report prints nothing
    emitter.instruction("cmp r11, 3");                                          // is this the report's first stderr write?
    emitter.instruction("jne __rt_stdout_write_route_stderr");                  // later writes go to stderr unchanged
    emitter.instruction("mov r11d, 2");                                         // route 2 = raw stderr for the rest of the report
    crate::codegen::abi::emit_store_reg_to_symbol(emitter, "r11", "_rt_fatal_route", 0); // the leading newline is handled once
    emitter.instruction("test rsi, rsi");                                       // an empty write has no newline to drop
    emitter.instruction("jz __rt_stdout_write_route_stderr");                   // write nothing extra for an empty report chunk
    emitter.instruction("cmp BYTE PTR [rdi], 10");                              // is the first byte the stdout-form leading newline?
    emitter.instruction("jne __rt_stdout_write_route_stderr");                  // keep any other first byte
    emitter.instruction("add rdi, 1");                                          // php's stderr form starts at `Fatal error:`, without the blank line
    emitter.instruction("sub rsi, 1");                                          // one byte fewer to write
    emitter.label("__rt_stdout_write_route_stderr");
    emitter.instruction("mov rdx, rsi");                                        // syscall len = incoming length
    emitter.instruction("mov rsi, rdi");                                        // syscall buf = incoming byte pointer
    emitter.instruction("mov edi, 2");                                          // syscall fd = stderr
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
    emitter.instruction("syscall");                                             // write the report bytes to stderr
    emitter.instruction("jmp __rt_stdout_write_done");                          // the report bytes are written
    emitter.label("__rt_stdout_write_route_normal");

    // -- print_r return-mode capture: when _print_r_mode is set, append the
    //    bytes to the capture buffer instead of writing to stdout. --
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_print_r_mode");  // materialize the address of the print_r capture-mode flag
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // load the print_r capture-mode flag
    emitter.instruction("test r11, r11");                                       // is print_r return-mode capture enabled?
    emitter.instruction("jz __rt_stdout_write_pr_inactive");                    // capture disabled - fall through to the web/syscall path
    emitter.instruction("call __rt_pr_append");                                 // capture enabled - append the bytes (ptr=rdi, len=rsi) to the capture buffer
    emitter.instruction("jmp __rt_stdout_write_done");                          // capture handled the bytes - skip the syscall path
    emitter.label("__rt_stdout_write_pr_inactive");

    // -- user output-handler guard: PHP discards output produced inside an
    //    ob_start() handler; drop the bytes while _ob_in_handler is set. --
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_in_handler"); // materialize the address of the in-handler flag
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // load the in-handler flag
    emitter.instruction("test r11, r11");                                       // is a user output handler running?
    emitter.instruction("jnz __rt_stdout_write_done");                          // inside a handler - discard the bytes entirely

    // -- output-buffering capture: while the ob_* stack is non-empty, append the
    //    bytes to the top output buffer instead of writing to the terminal. --
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_level");      // materialize the address of the output-buffer stack depth
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // load the output-buffer stack depth
    emitter.instruction("test r11, r11");                                       // is any output buffer active?
    emitter.instruction("jz __rt_stdout_write_ob_inactive");                    // no active output buffer - fall through to the web/syscall path
    emitter.instruction("call __rt_ob_append");                                 // append the bytes (ptr=rdi, len=rsi) to the top output buffer
    emitter.instruction("jmp __rt_stdout_write_done");                          // capture handled the bytes - skip the syscall path
    emitter.label("__rt_stdout_write_ob_inactive");

    if web {
        // -- the web reset's output discard: see the AArch64 variant --
        let discard = crate::codegen_support::runtime::data::WEB_OUTPUT_DISCARD;
        crate::codegen::abi::emit_load_symbol_to_reg(emitter, "r11", discard, 0); // load the web reset's output-discard flag
        emitter.instruction("test r11, r11");                                   // is the web reset running destructors?
        emitter.instruction("jnz __rt_stdout_write_done");                      // inside the web reset: drop the terminal bytes
    }

    if mbstring { super::response_metadata::commit(emitter); }

    if ffi {
        // -- publish the built-in terminal writer for the bridge's default zend_write --
        let sink = emitter.target.extern_symbol("elephc_stdout_terminal");
        crate::codegen::abi::emit_symbol_address(emitter, "r11", &sink);        // resolve the terminal-writer slot
        crate::codegen::abi::emit_local_symbol_address(emitter, "r10", "__rt_stdout_write_builtin"); // address of the built-in terminal writer
        emitter.instruction("mov QWORD PTR [r11], r10");                        // publish the terminal writer for the default zend_write

        // -- replaceable zend_write hook (FFI programs): call the current C function --
        let hook = emitter.target.extern_symbol("elephc_zend_write_current");
        crate::codegen::abi::emit_symbol_address(emitter, "r11", &hook);        // resolve the replaceable zend_write slot
        emitter.instruction("mov r11, QWORD PTR [r11]");                        // load the current writer (0 = built-in terminal)
        emitter.instruction("test r11, r11");                                   // is a writer installed?
        emitter.instruction("jz __rt_stdout_write_no_hook");                    // no hook - use the built-in terminal writer
        emitter.instruction("call r11");                                        // call the writer with (ptr=rdi, len=rsi)
        emitter.instruction("jmp __rt_stdout_write_done");                      // the writer handled the bytes
        emitter.label("__rt_stdout_write_no_hook");
        emitter.instruction("call __rt_stdout_write_builtin");                  // no writer installed - use the built-in terminal path
        emitter.instruction("jmp __rt_stdout_write_done");                      // the terminal path handled the bytes
    } else {
        emit_terminal_x86(emitter, web, "__rt_stdout_write_done");
    }

    emitter.label("__rt_stdout_write_done");
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to caller

    if ffi {
        emitter.label("__rt_stdout_write_builtin");
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer for the terminal call
        emitter.instruction("mov rbp, rsp");                                    // establish a frame base
        emit_terminal_x86(emitter, web, "__rt_stdout_write_builtin_done");
        emitter.label("__rt_stdout_write_builtin_done");
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
        emitter.instruction("ret");                                             // return to the default writer
    }
}

/// Emits the x86_64 web/syscall terminal path.
fn emit_terminal_x86(emitter: &mut Emitter, web: bool, done_label: &str) {
    if web {
        // -- web build: route through elephc_web_write when capture is enabled --
        let capture_symbol = emitter.target.extern_symbol("elephc_web_capture");
        crate::codegen_support::abi::emit_symbol_address(emitter, "r11", &capture_symbol);
        emitter.instruction("movzx r11d, BYTE PTR [r11]");                      // load the low byte of the output-capture flag, zero-extended
        emitter.instruction("test r11d, r11d");                                 // is per-request output capture enabled?
        emitter.instruction("jz __rt_stdout_write_syscall");                    // capture disabled - fall through to the plain write syscall
        emitter.bl_c("elephc_web_write");                                       // capture enabled - append the bytes to the current request's response body
        emitter.instruction(&format!("jmp {done_label}"));                      // capture handled the bytes - skip the syscall path
    }

    // -- plain write(1, ptr, len) syscall path --
    emitter.label("__rt_stdout_write_syscall");
    if emitter.phpext_output {
        emitter.bl_c("elephc_php_write");                                        // park native state while PHP handles output and possible reentry
        crate::codegen_support::cdylib::emit_host_callback_check(emitter, done_label);
    }
    if aborts_on_write_failure(emitter, web) {
        emit_checked_write_x86_64(emitter);
    } else {
        emitter.instruction("mov rdx, rsi");                                    // syscall len = incoming length (move before rsi is overwritten)
        emitter.instruction("mov rsi, rdi");                                    // syscall buf = incoming byte pointer
        emitter.instruction("mov edi, 1");                                      // syscall fd = stdout
        emitter.instruction("mov eax, 1");                                      // Linux x86_64 syscall 1 = write
        emitter.instruction("syscall");                                         // write the bytes to stdout
    }
}

/// PHP's exit status after the CLI SAPI fails to write echo/print output.
const STDOUT_WRITE_FAILURE_STATUS: u32 = 255;

/// Returns whether the terminal write path aborts the process on a write failure.
///
/// Only standalone executables do: the PHP CLI treats a failed stdout write as an aborted
/// connection and exits with status 255. Libraries leave their host's process alone, and
/// `--web` / `--emit phpext` output keeps its own transport semantics.
fn aborts_on_write_failure(emitter: &Emitter, web: bool) -> bool {
    !web && !emitter.cdylib_boundary && !emitter.phpext_output
}

/// Emits the AArch64 checked `write(1, ptr, len)` loop (incoming x0 = ptr, x1 = len).
///
/// Mirrors php-cli's `sapi_cli_ub_write`: partial writes continue with the remainder,
/// `EINTR` retries, `EAGAIN` waits in `poll(POLLOUT)` before retrying, and any other
/// failure (typically `EPIPE` once `SIGPIPE` is ignored) disables output, runs the
/// `register_shutdown_function()` callbacks and the hosted-extension exit hook, and exits
/// with status 255, as php-src's aborted connection does. macOS reports
/// failure through the carry flag with a positive errno; Linux returns `-errno`.
fn emit_checked_write_aarch64(emitter: &mut Emitter) {
    let (eintr, eagain) = (EINTR, emitter.platform.would_block_errno());
    // -- checked write loop: [sp] = remaining pointer, [sp, #8] = remaining length --
    emitter.instruction("stp x0, x1, [sp, #-16]!");                             // keep the unwritten pointer and length across the syscall
    // -- after an aborted write php-src disables output: drop the bytes of every later write --
    crate::codegen::abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_stdout_aborted", 0); // load the aborted-output flag
    emitter.instruction("cbnz x9, __rt_stdout_write_complete");                 // stdout already failed for good: discard these bytes
    emitter.label("__rt_stdout_write_retry");
    emitter.instruction("ldp x1, x2, [sp]");                                    // syscall buf/len = the bytes still waiting to reach stdout
    emitter.instruction("cbz x2, __rt_stdout_write_complete");                  // everything has been written
    emitter.instruction("mov x0, #1");                                          // syscall fd = stdout
    emitter.syscall(4);
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: a negative result is -errno
        emitter.instruction("b.lt __rt_stdout_write_failed_neg");               // normalize the failure to a positive errno
    } else {
        emitter.instruction("b.cs __rt_stdout_write_failed");                   // macOS: carry set means x0 holds a positive errno
    }
    emitter.instruction("cbz x0, __rt_stdout_write_complete");                  // a zero-byte write makes no progress: stop instead of spinning
    emitter.instruction("ldp x1, x2, [sp]");                                    // reload the unwritten pointer and length
    emitter.instruction("add x1, x1, x0");                                      // skip the bytes the kernel accepted
    emitter.instruction("sub x2, x2, x0");                                      // shrink the remaining length accordingly
    emitter.instruction("stp x1, x2, [sp]");                                    // publish the new remainder for the next attempt
    emitter.instruction("b __rt_stdout_write_retry");                           // write the rest (a full write exits on the zero check)
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.label("__rt_stdout_write_failed_neg");
        emitter.instruction("neg x0, x0");                                      // turn Linux -errno into errno
    }
    emitter.label("__rt_stdout_write_failed");
    emitter.instruction(&format!("cmp x0, #{}", eintr));                        // interrupted by a signal before writing?
    emitter.instruction("b.eq __rt_stdout_write_retry");                        // retry the same bytes, as php-cli does
    emitter.instruction(&format!("cmp x0, #{}", eagain));                       // non-blocking stdout is momentarily full?
    emitter.instruction("b.eq __rt_stdout_write_wait");                         // wait for room instead of spinning
    // -- unrecoverable stdout failure: PHP aborts the script with status 255, after disabling
    //    output and running the shutdown functions like php_request_shutdown() --
    emitter.instruction("mov x9, #1");                                          // aborted = 1
    crate::codegen::abi::emit_store_reg_to_symbol(emitter, "x9", "_rt_stdout_aborted", 0); // disable output: later writes drop their bytes
    crate::codegen::abi::emit_shutdown_functions_call(emitter, false);
    emitter.instruction("bl __rt_ob_flush_all");                                // end buffers a shutdown function opened (their bytes are dropped)
    emitter.instruction(&format!("mov x0, #{}", STDOUT_WRITE_FAILURE_STATUS));  // the exit hook is told the exit status
    emitter.instruction("bl __rt_run_exit_hook");                               // shut hosted PHP extensions down before leaving
    emitter.instruction(&format!("mov x0, #{}", STDOUT_WRITE_FAILURE_STATUS));  // PHP exits 255 when echo output cannot be written
    emitter.syscall(1);
    // -- EAGAIN: block in poll(stdout, POLLOUT) like php-cli's select() wait, then retry --
    emitter.label("__rt_stdout_write_wait");
    emitter.instruction("sub sp, sp, #16");                                     // reserve one struct pollfd, keeping sp 16-byte aligned
    emitter.instruction("mov w9, #1");                                          // pollfd.fd = stdout
    emitter.instruction("str w9, [sp]");                                        // store the descriptor to wait on
    emitter.instruction(&format!("mov w9, #{}", POLLOUT));                      // pollfd.events = POLLOUT
    emitter.instruction("strh w9, [sp, #4]");                                   // wait until stdout accepts more bytes
    emitter.instruction("strh wzr, [sp, #6]");                                  // pollfd.revents = 0
    emitter.instruction("mov x0, sp");                                          // fds = the single pollfd
    emitter.instruction("mov x1, #1");                                          // nfds = 1
    emitter.instruction("mov x2, #-1");                                         // timeout = infinite
    emitter.bl_c("poll");                                                       // sleep until stdout is writable (or errors, which the retry reports)
    emitter.instruction("add sp, sp, #16");                                     // release the pollfd
    emitter.instruction("b __rt_stdout_write_retry");                           // retry the pending bytes
    emitter.label("__rt_stdout_write_complete");
    emitter.instruction("add sp, sp, #16");                                     // release the remaining-bytes scratch slot
}

/// Emits the x86_64 Linux checked `write(1, ptr, len)` loop (incoming rdi = ptr, rsi = len).
///
/// Same contract as the AArch64 loop: partial writes continue, `EINTR` retries, `EAGAIN`
/// polls, any other `-errno` disables output, runs the shutdown functions and the exit hook,
/// and exits with status 255.
fn emit_checked_write_x86_64(emitter: &mut Emitter) {
    let (eintr, eagain) = (EINTR, emitter.platform.would_block_errno());
    // -- checked write loop: [rsp] = remaining pointer, [rsp + 8] = remaining length --
    emitter.instruction("sub rsp, 16");                                         // reserve the remaining-bytes scratch slot, keeping rsp 16-byte aligned
    emitter.instruction("mov QWORD PTR [rsp], rdi");                            // remember the unwritten pointer across the syscall
    emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                        // remember the unwritten length across the syscall
    // -- after an aborted write php-src disables output: drop the bytes of every later write --
    crate::codegen::abi::emit_load_symbol_to_reg(emitter, "r11", "_rt_stdout_aborted", 0); // load the aborted-output flag
    emitter.instruction("test r11, r11");                                       // has stdout already failed for good?
    emitter.instruction("jnz __rt_stdout_write_complete");                      // yes: discard these bytes
    emitter.label("__rt_stdout_write_retry");
    emitter.instruction("mov rsi, QWORD PTR [rsp]");                            // syscall buf = the bytes still waiting to reach stdout
    emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                        // syscall len = the remaining byte count
    emitter.instruction("test rdx, rdx");                                       // has everything been written?
    emitter.instruction("jz __rt_stdout_write_complete");                       // yes: leave the loop
    emitter.instruction("mov edi, 1");                                          // syscall fd = stdout
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
    emitter.instruction("syscall");                                             // write the remaining bytes to stdout
    emitter.instruction("test rax, rax");                                       // negative = -errno, zero = no progress
    emitter.instruction("js __rt_stdout_write_failed");                         // inspect the failure
    emitter.instruction("jz __rt_stdout_write_complete");                       // a zero-byte write makes no progress: stop instead of spinning
    emitter.instruction("add QWORD PTR [rsp], rax");                            // skip the bytes the kernel accepted
    emitter.instruction("sub QWORD PTR [rsp + 8], rax");                        // shrink the remaining length accordingly
    emitter.instruction("jmp __rt_stdout_write_retry");                         // write the rest (a full write exits on the zero check)
    emitter.label("__rt_stdout_write_failed");
    emitter.instruction(&format!("cmp rax, -{}", eintr));                       // interrupted by a signal before writing?
    emitter.instruction("je __rt_stdout_write_retry");                          // retry the same bytes, as php-cli does
    emitter.instruction(&format!("cmp rax, -{}", eagain));                      // non-blocking stdout is momentarily full?
    emitter.instruction("je __rt_stdout_write_wait");                           // wait for room instead of spinning
    // -- unrecoverable stdout failure: PHP aborts the script with status 255, after disabling
    //    output and running the shutdown functions like php_request_shutdown() --
    emitter.instruction("mov r11, 1");                                          // aborted = 1
    crate::codegen::abi::emit_store_reg_to_symbol(emitter, "r11", "_rt_stdout_aborted", 0); // disable output: later writes drop their bytes
    crate::codegen::abi::emit_shutdown_functions_call(emitter, false);
    emitter.instruction("call __rt_ob_flush_all");                              // end buffers a shutdown function opened (their bytes are dropped)
    emitter.instruction(&format!("mov edi, {}", STDOUT_WRITE_FAILURE_STATUS));  // the exit hook is told the exit status
    emitter.instruction("call __rt_run_exit_hook");                             // shut hosted PHP extensions down before leaving
    emitter.instruction(&format!("mov edi, {}", STDOUT_WRITE_FAILURE_STATUS));  // PHP exits 255 when echo output cannot be written
    emitter.instruction("mov eax, 231");                                        // Linux x86_64 syscall 231 = exit_group
    emitter.instruction("syscall");                                             // terminate the process like an aborted PHP CLI request
    // -- EAGAIN: block in poll(stdout, POLLOUT) like php-cli's select() wait, then retry --
    emitter.label("__rt_stdout_write_wait");
    emitter.instruction("sub rsp, 16");                                         // reserve one struct pollfd, keeping rsp 16-byte aligned
    emitter.instruction("mov DWORD PTR [rsp], 1");                              // pollfd.fd = stdout
    emitter.instruction(&format!("mov WORD PTR [rsp + 4], {}", POLLOUT));       // pollfd.events = POLLOUT
    emitter.instruction("mov WORD PTR [rsp + 6], 0");                           // pollfd.revents = 0
    emitter.instruction("mov rdi, rsp");                                        // fds = the single pollfd
    emitter.instruction("mov esi, 1");                                          // nfds = 1
    emitter.instruction("mov edx, -1");                                         // timeout = infinite
    emitter.bl_c("poll");                                                       // sleep until stdout is writable (or errors, which the retry reports)
    emitter.instruction("add rsp, 16");                                         // release the pollfd
    emitter.instruction("jmp __rt_stdout_write_retry");                         // retry the pending bytes
    emitter.label("__rt_stdout_write_complete");
    emitter.instruction("add rsp, 16");                                         // release the remaining-bytes scratch slot
}

/// `POLLOUT` event bit on every supported target.
const POLLOUT: u32 = 4;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Renders the `__rt_stdout_write` helper for one target and web mode.
    fn render(platform: Platform, arch: Arch, web: bool) -> String {
        let mut emitter = Emitter::new(Target::new(platform, arch));
        emit_stdout_write(&mut emitter, web, false, false);
        emitter.output()
    }

    /// Renders the helper with the FFI `zend_write` hook enabled.
    fn render_ffi(platform: Platform, arch: Arch, web: bool) -> String {
        let mut emitter = Emitter::new(Target::new(platform, arch));
        emit_stdout_write(&mut emitter, web, false, true);
        emitter.output()
    }

    /// Verifies the helper always exports the global label every echo path calls.
    #[test]
    fn emits_global_label_for_all_targets() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            for web in [false, true] {
                let asm = render(platform, arch, web);
                assert!(
                    asm.contains(".globl __rt_stdout_write\n"),
                    "missing global label for {:?}/{:?} web={}",
                    platform,
                    arch,
                    web
                );
            }
        }
    }

    /// HARD GATE: non-web emission must never name the web-only bridge symbol or the
    /// capture flag, so non-web binaries link without the (web-only) `elephc_web_write`.
    #[test]
    fn non_web_never_references_web_symbols() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let asm = render(platform, arch, false);
            assert!(
                !asm.contains("elephc_web_write"),
                "non-web {:?}/{:?} must not reference elephc_web_write",
                platform,
                arch
            );
            assert!(
                !asm.contains("elephc_web_capture"),
                "non-web {:?}/{:?} must not reference the capture flag",
                platform,
                arch
            );
        }
    }

    /// Verifies web emission loads the capture flag and calls the bridge symbol,
    /// with the platform C-ABI mangling applied via `extern_symbol`/`bl_c`. The
    /// capture flag and the `elephc_web_write` symbol both carry the leading
    /// underscore on macOS and drop it on Linux, so the runtime references match
    /// the bridge's `extern "C"` declarations on every target.
    #[test]
    fn web_references_capture_flag_and_bridge() {
        let mac = render(Platform::MacOS, Arch::AArch64, true);
        assert!(mac.contains("_elephc_web_capture"));
        assert!(mac.contains("bl _elephc_web_write"));

        let linux_arm = render(Platform::Linux, Arch::AArch64, true);
        assert!(linux_arm.contains("elephc_web_capture"));
        assert!(!linux_arm.contains("_elephc_web_capture"));
        assert!(linux_arm.contains("bl elephc_web_write"));

        let linux_x86 = render(Platform::Linux, Arch::X86_64, true);
        assert!(linux_x86.contains("elephc_web_capture"));
        assert!(!linux_x86.contains("_elephc_web_capture"));
        assert!(linux_x86.contains("call elephc_web_write"));
    }

    /// Verifies web + FFI output honors the zend_write hook first, then falls back to the
    /// web response sink when no hook is installed.
    #[test]
    fn web_ffi_routes_through_the_hook_then_web_sink() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let asm = render_ffi(platform, arch, true);
            let sink = asm.find("elephc_stdout_terminal").expect("terminal sink");
            let hook = asm.find("elephc_zend_write_current").expect("hook symbol");
            let fallback = asm.find("__rt_stdout_write_no_hook:").expect("no-hook label");
            let builtin = asm.find("__rt_stdout_write_builtin:").expect("builtin terminal");
            let web = asm.find("elephc_web_write").expect("web sink");
            assert!(sink < hook, "terminal sink must be published before the hook for {:?}/{:?}", platform, arch);
            assert!(hook < fallback, "hook block must precede its web fallback for {:?}/{:?}", platform, arch);
            assert!(fallback < builtin, "builtin terminal must follow its no-hook branch for {:?}/{:?}", platform, arch);
            assert!(builtin < web, "web sink must live in the builtin terminal for {:?}/{:?}", platform, arch);
            assert!(asm.contains("__rt_stdout_write_no_hook"), "missing no-hook branch for {:?}/{:?}", platform, arch);
        }
    }

    /// Verifies non-web FFI output still honors the hook and never names web symbols.
    #[test]
    fn non_web_ffi_keeps_the_hook_without_web_symbols() {
        let asm = render_ffi(Platform::Linux, Arch::X86_64, false);
        assert!(asm.contains("elephc_zend_write_current"));
        assert!(asm.contains("elephc_stdout_terminal"));
        assert!(asm.contains("__rt_stdout_write_builtin"));
        assert!(!asm.contains("elephc_web_write"));
        assert!(!asm.contains("elephc_web_capture"));
        assert!(asm.contains("__rt_stdout_write_syscall"));
    }

    /// Verifies both web and non-web emissions keep the plain `write(1, …)` syscall
    /// path, since the capture flag defaults to 0 and must fall through to the syscall.
    #[test]
    fn always_keeps_the_write_syscall_path() {
        // AArch64 (macOS): fd loaded into x0, then the macOS write trap.
        let mac = render(Platform::MacOS, Arch::AArch64, true);
        assert!(mac.contains("mov x0, #1"));
        assert!(mac.contains("mov x16, #4"));
        assert!(mac.contains("svc #0x80"));
        // x86_64 (Linux): syscall number 1 (write) in eax.
        let linux_x86 = render(Platform::Linux, Arch::X86_64, false);
        assert!(linux_x86.contains("mov eax, 1"));
        assert!(linux_x86.contains("syscall"));
    }

    /// Executables abort with status 255 on a failed stdout write (php-cli's aborted
    /// connection); library and `--web` runtimes keep the unchecked single write so a
    /// host process or server worker is never terminated by echo.
    #[test]
    fn only_executables_abort_on_stdout_write_failure() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let exe = render(platform, arch, false);
            assert!(exe.contains("__rt_stdout_write_retry"), "{platform:?}/{arch:?}");
            assert!(exe.contains("call __rt_run_exit_hook") || exe.contains("bl __rt_run_exit_hook"));
            assert!(!render(platform, arch, true).contains("__rt_stdout_write_retry"));
            assert!(render_ffi(platform, arch, false).contains("__rt_stdout_write_retry"));
            let mut lib = Emitter::new_cdylib(Target::new(platform, arch));
            emit_stdout_write(&mut lib, false, false, false);
            assert!(!lib.output().contains("__rt_stdout_write_retry"), "{platform:?}/{arch:?}");
        }
    }

    /// A failed stdout write disables output first, then runs the shutdown functions and the
    /// buffer drain before the extension exit hook, as php-src's aborted connection does; the
    /// checked loop drops later writes once the flag is set, so shutdown output cannot fail again.
    #[test]
    fn stdout_write_failure_runs_shutdown_functions_with_output_disabled() {
        for (platform, arch, call) in [
            (Platform::MacOS, Arch::AArch64, "bl"),
            (Platform::Linux, Arch::AArch64, "bl"),
            (Platform::Linux, Arch::X86_64, "call"),
        ] {
            let asm = render(platform, arch, false);
            let position = |needle: &str| {
                asm.find(needle).unwrap_or_else(|| panic!("{platform:?}/{arch:?}: missing {needle}"))
            };
            let retry = position("__rt_stdout_write_retry:");
            let aborted_check = asm[..retry].rfind("_rt_stdout_aborted").expect("aborted flag read before the loop");
            assert!(aborted_check > position("__rt_stdout_write_route_normal:"), "{platform:?}/{arch:?}");
            let failed = position("__rt_stdout_write_failed:");
            let after = |needle: &str| failed + asm[failed..].find(needle).unwrap_or_else(|| panic!("{platform:?}/{arch:?}: missing {needle}"));
            let flag = after("_rt_stdout_aborted");
            let shutdown = after(&format!("{call} __rt_shutdown_hook"));
            let flush = after(&format!("{call} __rt_ob_flush_all"));
            let exit_hook = after(&format!("{call} __rt_run_exit_hook"));
            assert!(flag < shutdown && shutdown < flush && flush < exit_hook, "{platform:?}/{arch:?}");
        }
    }

    /// A full non-blocking stdout waits in `poll(POLLOUT)` before retrying instead of
    /// spinning on EAGAIN, using each platform's EAGAIN value.
    #[test]
    fn stdout_eagain_waits_in_poll() {
        for (platform, arch, poll, eagain) in [
            (Platform::MacOS, Arch::AArch64, "bl _poll", "cmp x0, #35"),
            (Platform::Linux, Arch::AArch64, "bl poll", "cmp x0, #11"),
            (Platform::Linux, Arch::X86_64, "call poll", "cmp rax, -11"),
        ] {
            let asm = render(platform, arch, false);
            assert!(asm.contains(poll), "{platform:?}/{arch:?}");
            assert!(asm.contains(eagain), "{platform:?}/{arch:?}");
        }
    }
}
