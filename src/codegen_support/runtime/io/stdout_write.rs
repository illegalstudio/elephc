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

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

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
    emit_note_output_start(emitter, web, mbstring);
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
    //    2 raw stderr) so the text follows php's display_errors decision. Zero is every
    //    ordinary write and costs one load and one branch. --
    crate::codegen::abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_fatal_route", 0); // load the fatal-report route
    emitter.instruction("cbz x9, __rt_stdout_write_route_normal");              // no fatal report is routing: take the ordinary output path
    emitter.instruction("cmp x9, #2");                                          // does display_errors=stderr send the report to fd 2?
    emitter.instruction("b.ne __rt_stdout_write_done");                         // display_errors=0: the report prints nothing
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

    // Real output has escaped every active PHP output buffer. From this point onward PHP cannot
    // mutate response headers, including when the final sink is the `--web` capture bridge.
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_headers_sent");
    emitter.instruction("ldr x10, [x9]");                                       // has output already started?
    emitter.instruction("cbnz x10, __rt_stdout_write_started");                 // only the first real byte names php's "output started at"
    emitter.instruction("stp x0, x1, [sp, #-16]!");                             // keep the output span across the site record
    emitter.instruction("bl __rt_note_output_start");                           // record file:line once, for headers_sent() and the late-header warnings
    emitter.instruction("ldp x0, x1, [sp], #16");                               // restore the output span
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_headers_sent");
    emitter.label("__rt_stdout_write_started");
    emitter.instruction("mov x10, #1");
    emitter.instruction("str x10, [x9]");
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
        emit_terminal_arm(emitter, web, mbstring, "__rt_stdout_write_done");
    }

    emitter.label("__rt_stdout_write_done");
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore frame pointer and return address
    emitter.instruction("ret");                                                 // return to caller

    if ffi {
        emitter.label("__rt_stdout_write_builtin");
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // save frame pointer and return address for the terminal call
        emitter.instruction("mov x29, sp");                                     // establish a frame pointer for the capture call
        emit_terminal_arm(emitter, web, mbstring, "__rt_stdout_write_builtin_done");
        emitter.label("__rt_stdout_write_builtin_done");
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore frame pointer and return address
        emitter.instruction("ret");                                             // return to the default writer
    }
}

/// Emits the AArch64 web/syscall terminal path.
fn emit_terminal_arm(emitter: &mut Emitter, web: bool, mbstring: bool, done_label: &str) {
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
    // A captured `--web` response is committed by elephc-web when it streams the first byte, and
    // `header()` after that point warns there; only bytes that reach the terminal freeze the
    // response metadata here. Committing at capture made every `header()` after an `echo` fail in
    // any web program that links the mbstring bridge.
    if mbstring { super::response_metadata::commit(emitter); }
    if emitter.phpext_output {
        emitter.bl_c("elephc_php_write");                                        // park native state while PHP handles output and possible reentry
        crate::codegen_support::cdylib::emit_host_callback_check(emitter, done_label);
    }
    emitter.instruction("mov x2, x1");                                          // syscall len = incoming length
    emitter.instruction("mov x1, x0");                                          // syscall buf = incoming byte pointer
    emitter.instruction("mov x0, #1");                                          // syscall fd = stdout
    emitter.syscall(4);
}

/// Emits `__rt_note_output_start`: records the file and line of the first real output byte (php's
/// "output started at FILE:LINE") from the published site, once per request.
///
/// The record feeds `headers_sent($file, $line)` and, through the bridge entry points, the
/// mbstring response state and elephc-web's late-header diagnostics, so every reader names the
/// same location. Preserves nothing: the caller saves the output span.
fn emit_note_output_start(emitter: &mut Emitter, web: bool, mbstring: bool) {
    use crate::codegen_support::abi;
    emitter.blank();
    emitter.comment("--- runtime: note_output_start ---");
    emitter.label_global("__rt_note_output_start");
    let arm = emitter.target.arch == Arch::AArch64;
    let (file, len, line) = if arm { ("x0", "x1", "x2") } else { ("rdi", "rsi", "rdx") };
    if arm {
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // frame for the nested helper and bridge calls
        emitter.instruction("mov x29, sp");                                     // establish the frame pointer
        emitter.instruction("bl __rt_diag_resolve_site");                       // decode the published site into the diagnostic file/line words
    } else {
        emitter.instruction("push rbp");                                        // frame for the nested helper and bridge calls (keeps rsp aligned)
        emitter.instruction("mov rbp, rsp");                                    // establish the frame pointer
        emitter.instruction("call __rt_diag_resolve_site");                     // decode the published site into the diagnostic file/line words
    }
    abi::emit_load_symbol_to_reg(emitter, file, "_php_diagnostic_file", 0);
    abi::emit_load_symbol_to_reg(emitter, len, "_php_diagnostic_file_len", 0);
    abi::emit_load_symbol_to_reg(emitter, line, "_php_diagnostic_line", 0);
    abi::emit_store_reg_to_symbol(emitter, file, "_output_start_file", 0);
    abi::emit_store_reg_to_symbol(emitter, len, "_output_start_file_len", 0);
    abi::emit_store_reg_to_symbol(emitter, line, "_output_start_line", 0);
    let mut bridges = Vec::new();
    if mbstring { bridges.push("elephc_mbstring_response_origin_v1"); }
    if web { bridges.push("elephc_web_note_output_start"); }
    for bridge in bridges {
        abi::emit_load_symbol_to_reg(emitter, file, "_output_start_file", 0);
        abi::emit_load_symbol_to_reg(emitter, len, "_output_start_file_len", 0);
        abi::emit_load_symbol_to_reg(emitter, line, "_output_start_line", 0);
        emitter.bl_c(bridge);                                                   // tell the Rust side where the response started
    }
    if arm {
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore the caller's frame
    } else {
        emitter.instruction("pop rbp");                                         // restore the caller's frame
    }
    emitter.instruction("ret");                                                 // the location is recorded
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
    emitter.instruction("cmp r11, 2");                                          // does display_errors=stderr send the report to fd 2?
    emitter.instruction("jne __rt_stdout_write_done");                          // display_errors=0: the report prints nothing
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

    // Real output has escaped every active PHP output buffer.
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_headers_sent");
    emitter.instruction("cmp QWORD PTR [r11], 0");                              // has output already started?
    emitter.instruction("jne __rt_stdout_write_started");                       // only the first real byte names php's "output started at"
    emitter.instruction("push rdi");                                            // keep the output span across the site record
    emitter.instruction("push rsi");
    emitter.instruction("call __rt_note_output_start");                         // record file:line once, for headers_sent() and the late-header warnings
    emitter.instruction("pop rsi");                                             // restore the output span
    emitter.instruction("pop rdi");
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_headers_sent");
    emitter.label("__rt_stdout_write_started");
    emitter.instruction("mov QWORD PTR [r11], 1");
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
        emit_terminal_x86(emitter, web, mbstring, "__rt_stdout_write_done");
    }

    emitter.label("__rt_stdout_write_done");
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to caller

    if ffi {
        emitter.label("__rt_stdout_write_builtin");
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer for the terminal call
        emitter.instruction("mov rbp, rsp");                                    // establish a frame base
        emit_terminal_x86(emitter, web, mbstring, "__rt_stdout_write_builtin_done");
        emitter.label("__rt_stdout_write_builtin_done");
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
        emitter.instruction("ret");                                             // return to the default writer
    }
}

/// Emits the x86_64 web/syscall terminal path.
fn emit_terminal_x86(emitter: &mut Emitter, web: bool, mbstring: bool, done_label: &str) {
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
    // A captured `--web` response is committed by elephc-web when it streams the first byte, and
    // `header()` after that point warns there; only bytes that reach the terminal freeze the
    // response metadata here. Committing at capture made every `header()` after an `echo` fail in
    // any web program that links the mbstring bridge.
    if mbstring { super::response_metadata::commit(emitter); }
    if emitter.phpext_output {
        emitter.bl_c("elephc_php_write");                                        // park native state while PHP handles output and possible reentry
        crate::codegen_support::cdylib::emit_host_callback_check(emitter, done_label);
    }
    emitter.instruction("mov rdx, rsi");                                        // syscall len = incoming length
    emitter.instruction("mov rsi, rdi");                                        // syscall buf = incoming byte pointer
    emitter.instruction("mov edi, 1");                                          // syscall fd = stdout
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
    emitter.instruction("syscall");                                             // write the bytes to stdout
}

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
}
