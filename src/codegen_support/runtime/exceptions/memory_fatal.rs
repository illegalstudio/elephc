//! Purpose:
//! Emits `__rt_memory_fatal_report`, the report written when the allocator runs out of
//! `memory_limit`: php's `Allowed memory size of N bytes exhausted (tried to allocate M bytes)`
//! fatal with its source location, `Stack trace:` block and exit status 255.
//!
//! Called from:
//! - `__rt_heap_exhausted` (`runtime/arrays/heap_alloc.rs`) by tail branch, with the tried size in
//!   `x0` (AArch64) or `rax` (x86_64), after it has checked the re-entry guard.
//!
//! Key details:
//! - Reference PHP 8.5, measured with `php -n -d memory_limit=16M file.php`:
//!
//!   ```text
//!   (blank line)
//!   Fatal error: Allowed memory size of 16777216 bytes exhausted (tried to allocate 100000032 bytes) in /path/f.php on line 3
//!   Stack trace:
//!   #0 /path/f.php(3): str_repeat('x', 100000000)
//!   #1 {main}
//!   ```
//!
//!   Open output buffers are DISCARDED (not flushed, unlike an uncaught exception): php writes the
//!   report after dropping them. Destructors do not run and a user error handler is not called.
//! - The report shares the uncaught-exception machinery: it writes through `__rt_stdout_write`
//!   (stdout, or the `--web` response body), ends with `__rt_fatal_site_trace` (the location and
//!   the frames `__rt_uncaught_write_trace` renders), and exits through `__rt_run_exit_hook` with
//!   status 255.
//! - The location is the last diagnostic site published by compiled code (`_php_diagnostic_file` /
//!   `_php_diagnostic_line`, the same slots a `Warning: ... on line N` reads). It is omitted when no
//!   site was ever published rather than invented. Calls publish a site, and so do the allocating
//!   operations that are not calls (concatenation, interpolation, integer-to-string, array append):
//!   `publish_allocation_site` in `codegen/lower_inst/core_builtins/backtrace.rs` stores the line
//!   alone in a single-file module and skips a repeat of the same line within a basic block.
//!   Measured against the previous compiler: +0.5% to +0.95% instructions on a concat-heavy loop,
//!   +0.6% on an append loop, 0% on a call-heavy one.
//! - php lifts the limit while it reports; the equivalent here raises `_heap_limit` to `_heap_max`
//!   before anything is written. The configured limit is kept in `_heap_fail_limit` for the text;
//!   it is `_heap_limit + _bridge_live`, because bridge charges lower the live ceiling.
//!   Under `--web` the report goes to the response body and the request ends with status 500
//!   through the request-wide exit handler; the worker is then recycled.
//!   The routine itself allocates nothing. The caller sets `_heap_fatal_active` first, so a second
//!   exhaustion while reporting falls back to the minimal stderr message instead of recursing.
//! - Never returns. The trace walker reads `_exc_call_frame_top`, so frames only appear in modules
//!   that publish frame readers (the same condition as an uncaught exception's trace).

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::data::{HEAP_FATAL_CLOSE, HEAP_FATAL_MIDDLE, HEAP_FATAL_PREFIX};
use crate::codegen_support::{abi, emit::Emitter};

use crate::codegen_support::try_handlers::TRY_HANDLER_JMP_BUF_OFFSET;

use super::fatal_site::{write_number_aarch64, write_number_x86_64, write_symbol_aarch64, write_symbol_x86_64};
use super::UNCAUGHT_EXIT_STATUS;

/// Emits `__rt_memory_fatal_report` for the target architecture. `web` adds the `--web` path,
/// which ends the request with its response instead of ending the worker process.
pub fn emit_memory_fatal_report(emitter: &mut Emitter, web: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter, web);
        return;
    }
    emitter.blank();
    emitter.comment("--- runtime: memory_fatal_report ---");
    emitter.label_global("__rt_memory_fatal_report");
    // -- lift the limit and capture the facts the text needs; nothing below allocates --
    abi::emit_store_reg_to_symbol(emitter, "x0", "_heap_fail_request", 0);      // remember the tried allocation size
    abi::emit_load_symbol_to_reg(emitter, "x10", "_heap_limit", 0);
    abi::emit_load_symbol_to_reg(emitter, "x11", "_bridge_live", 0);
    emitter.instruction("add x10, x10, x11");                                   // the live ceiling is net of bridge charges: add them back to get the configured limit
    abi::emit_store_reg_to_symbol(emitter, "x10", "_heap_fail_limit", 0);       // remember the limit that was exceeded
    abi::emit_load_symbol_to_reg(emitter, "x10", "_heap_max", 0);
    abi::emit_store_reg_to_symbol(emitter, "x10", "_heap_limit", 0);            // php lifts the limit while it reports
    emitter.instruction("mov x10, #0");                                         // zero clears the capture state below
    abi::emit_store_reg_to_symbol(emitter, "x10", "_print_r_mode", 0);          // abandon a print_r(..., true) capture
    abi::emit_store_reg_to_symbol(emitter, "x10", "_ob_in_handler", 0);         // output produced inside an ob handler is no longer discarded
    abi::emit_store_reg_to_symbol(emitter, "x10", "_ob_level", 0);              // php drops the open output buffers before the report
    emitter.instruction("bl __rt_fatal_route_enable");                          // the report text follows display_errors (stdout, stderr or nothing)
    emitter.instruction("sub sp, sp, #32");                                     // reserve the linkage, keeping the stack 16-byte aligned
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the frame pointer
    if web {
        emitter.bl_c("elephc_web_memory_exhausted");                            // before the report, so it goes out under status 500
        emitter.instruction("str x0, [sp]");                                    // 1 when this process serves the request, 0 in a forked child
    }
    write_symbol_aarch64(emitter, "_uncaught_exc_nl", 1);                       // php starts the report with a newline
    write_symbol_aarch64(emitter, "_heap_fatal_prefix", HEAP_FATAL_PREFIX.len());
    write_number_aarch64(emitter, "_heap_fail_limit");
    write_symbol_aarch64(emitter, "_heap_fatal_middle", HEAP_FATAL_MIDDLE.len());
    write_number_aarch64(emitter, "_heap_fail_request");
    write_symbol_aarch64(emitter, "_heap_fatal_close", HEAP_FATAL_CLOSE.len());
    emitter.instruction("bl __rt_fatal_site_trace");                            // ` in <file> on line <n>`, then the Stack trace: block
    if web {
        emit_web_request_end(emitter);
    }
    emitter.instruction(&format!("mov x0, #{}", UNCAUGHT_EXIT_STATUS));         // the exit hooks are told the exit status
    emitter.instruction("bl __rt_run_exit_hook");                               // shut hosted PHP extensions down (RSHUTDOWN, MSHUTDOWN)
    emitter.instruction(&format!("mov x0, #{}", UNCAUGHT_EXIT_STATUS));         // PHP exits 255 on a fatal error
    emitter.syscall(1);
}

/// Emits `__rt_memory_fatal_report` for Linux x86_64 (System V AMD64).
fn emit_x86_64(emitter: &mut Emitter, web: bool) {
    emitter.blank();
    emitter.comment("--- runtime: memory_fatal_report ---");
    emitter.label_global("__rt_memory_fatal_report");
    emitter.instruction("and rsp, -16");                                        // realign for the calls below; this helper never returns
    abi::emit_store_reg_to_symbol(emitter, "rax", "_heap_fail_request", 0);     // remember the tried allocation size
    abi::emit_load_symbol_to_reg(emitter, "r10", "_heap_limit", 0);
    abi::emit_load_symbol_to_reg(emitter, "r11", "_bridge_live", 0);
    emitter.instruction("add r10, r11");                                        // the live ceiling is net of bridge charges: add them back to get the configured limit
    abi::emit_store_reg_to_symbol(emitter, "r10", "_heap_fail_limit", 0);       // remember the limit that was exceeded
    abi::emit_load_symbol_to_reg(emitter, "r10", "_heap_max", 0);
    abi::emit_store_reg_to_symbol(emitter, "r10", "_heap_limit", 0);            // php lifts the limit while it reports
    emitter.instruction("xor r10d, r10d");                                      // zero clears the capture state below
    abi::emit_store_reg_to_symbol(emitter, "r10", "_print_r_mode", 0);          // abandon a print_r(..., true) capture
    abi::emit_store_reg_to_symbol(emitter, "r10", "_ob_in_handler", 0);         // output produced inside an ob handler is no longer discarded
    abi::emit_store_reg_to_symbol(emitter, "r10", "_ob_level", 0);              // php drops the open output buffers before the report
    emitter.instruction("call __rt_fatal_route_enable");                        // the report text follows display_errors (stdout, stderr or nothing)
    emitter.instruction("push rbp");                                            // save the frame pointer; also restores 16-byte alignment for calls
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 8");                                          // rsp lands on a 16-byte boundary for the calls below
    if web {
        emitter.bl_c("elephc_web_memory_exhausted");                            // before the report, so it goes out under status 500
        emitter.instruction("mov QWORD PTR [rsp], rax");                        // 1 when this process serves the request, 0 in a forked child
    }
    write_symbol_x86_64(emitter, "_uncaught_exc_nl", 1);                        // php starts the report with a newline
    write_symbol_x86_64(emitter, "_heap_fatal_prefix", HEAP_FATAL_PREFIX.len());
    write_number_x86_64(emitter, "_heap_fail_limit");
    write_symbol_x86_64(emitter, "_heap_fatal_middle", HEAP_FATAL_MIDDLE.len());
    write_number_x86_64(emitter, "_heap_fail_request");
    write_symbol_x86_64(emitter, "_heap_fatal_close", HEAP_FATAL_CLOSE.len());
    emitter.instruction("call __rt_fatal_site_trace");                          // ` in <file> on line <n>`, then the Stack trace: block
    if web {
        emit_web_request_end(emitter);
    }
    emitter.instruction(&format!("mov edi, {}", UNCAUGHT_EXIT_STATUS));         // the exit hooks are told the exit status
    emitter.instruction("call __rt_run_exit_hook");                             // shut hosted PHP extensions down (RSHUTDOWN, MSHUTDOWN)
    emitter.instruction(&format!("mov edi, {}", UNCAUGHT_EXIT_STATUS));         // PHP exits 255 on a fatal error
    emitter.instruction("mov eax, 231");                                        // Linux exit_group syscall
    emitter.instruction("syscall");                                             // terminate the process
    emitter.instruction("ud2");                                                 // terminate control flow if the exit syscall unexpectedly returns
}

/// Ends a `--web` request after the report: control lands on the request-wide exit handler,
/// which returns to the bridge so the response is sent. `elephc_web_memory_exhausted` has
/// already set status 500 and marked the worker for recycling, and left its answer in the
/// report's stack slot.
///
/// Nothing is unwound or released: the heap is exhausted and half built, which is why the worker
/// is replaced afterwards. The live ceiling and the report guard are put back first, so a request
/// still in flight on that worker is limited and reported like any other. Falls through when no
/// request handler is live (startup, worker shutdown) or in a process the handler forked, where the process exit below applies.
fn emit_web_request_end(emitter: &mut Emitter) {
    let exit = "__rt_memory_fatal_process_exit";
    let main_stack = "__rt_memory_fatal_on_main_stack";
    let result = abi::int_result_reg(emitter);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x0, [sp]");                                // did this process take the request?
            emitter.instruction(&format!("cbz x0, {exit}"));                    // a forked child ends itself, as in php
        }
        Arch::X86_64 => {
            emitter.instruction("cmp QWORD PTR [rsp], 0");                      // did this process take the request?
            emitter.instruction(&format!("je {exit}"));                         // a forked child ends itself, as in php
        }
    }
    abi::emit_symbol_address(emitter, result, "_web_exit_handler");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x0, [x0, #8]");                            // the record's activation word, zero once the handler returned
            emitter.instruction(&format!("cbz x0, {exit}"));                    // no live request: end the process
        }
        Arch::X86_64 => {
            emitter.instruction("cmp QWORD PTR [rax + 8], 0");                  // the record's activation word, zero once the handler returned
            emitter.instruction(&format!("je {exit}"));                         // no live request: end the process
        }
    }
    // -- put the live ceiling and the report guard back --
    let (limit, bridge) = match emitter.target.arch {
        Arch::AArch64 => ("x10", "x11"),
        Arch::X86_64 => ("r10", "r11"),
    };
    abi::emit_load_symbol_to_reg(emitter, limit, "_heap_fail_limit", 0);
    abi::emit_load_symbol_to_reg(emitter, bridge, "_bridge_live", 0);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("sub x10, x10, x11"),              // net the bridge charges out of the configured limit again
        Arch::X86_64 => emitter.instruction("sub r10, r11"),                    // net the bridge charges out of the configured limit again
    }
    abi::emit_store_reg_to_symbol(emitter, limit, "_heap_limit", 0);
    abi::emit_store_zero_to_symbol(emitter, "_heap_fatal_active", 0);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    // -- an exhaustion inside a fiber leaves its stack with the jump below --
    abi::emit_load_symbol_to_reg(emitter, result, "_fiber_current", 0);
    abi::emit_branch_if_int_result_zero(emitter, main_stack);
    abi::emit_store_zero_to_symbol(emitter, "_fiber_current", 0);
    abi::emit_store_zero_to_symbol(emitter, "_stack_limit", 0);
    emitter.label(main_stack);
    // -- land on the request-wide handler --
    abi::emit_symbol_address(emitter, result, "_web_exit_handler");
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_handler_top", 0);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("add x0, x0, #{TRY_HANDLER_JMP_BUF_OFFSET}"));// the jmp_buf inside the record
            emitter.instruction("mov x1, #1");                                  // longjmp return value: exceptional control flow
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("lea rdi, [rax + {TRY_HANDLER_JMP_BUF_OFFSET}]"));// the jmp_buf inside the record
            emitter.instruction("mov esi, 1");                                  // longjmp return value: exceptional control flow
        }
    }
    emitter.bl_c("longjmp");
    emitter.label(exit);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};

    /// Every supported target lifts the limit before writing, ends the text with the shared
    /// location and trace tail and exits with PHP's fatal status through the exit hook.
    #[test]
    fn memory_fatal_report_lifts_limit_then_reports_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_memory_fatal_report(&mut emitter, false);
            let asm = emitter.output();
            let lift = asm.find("_heap_max").expect("the arena size is read");
            let first_write = asm.find("__rt_stdout_write").expect("the report is written");
            assert!(lift < first_write, "{target:?}: the limit is lifted before any write");
            for needle in [
                "_heap_fail_limit", "_heap_fatal_close", "__rt_fatal_site_trace",
                "__rt_run_exit_hook", "_ob_level",
            ] {
                assert!(asm.contains(needle), "{target:?}: missing {needle}");
            }
            assert!(!asm.contains("__rt_heap_alloc"), "{target:?}: the report must not allocate");
            assert!(!asm.contains("__rt_ob_flush_all"), "{target:?}: buffers are discarded, not flushed");
        }
    }
}
