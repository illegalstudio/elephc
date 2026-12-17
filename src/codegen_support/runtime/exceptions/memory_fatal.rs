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
//!   The routine itself allocates nothing. The caller sets `_heap_fatal_active` first, so a second
//!   exhaustion while reporting falls back to the minimal stderr message instead of recursing.
//! - Never returns. The trace walker reads `_exc_call_frame_top`, so frames only appear in modules
//!   that publish frame readers (the same condition as an uncaught exception's trace).

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::data::{HEAP_FATAL_CLOSE, HEAP_FATAL_MIDDLE, HEAP_FATAL_PREFIX};
use crate::codegen_support::{abi, emit::Emitter};

use super::fatal_site::{write_number_aarch64, write_number_x86_64, write_symbol_aarch64, write_symbol_x86_64};
use super::UNCAUGHT_EXIT_STATUS;

/// Emits `__rt_memory_fatal_report` for the target architecture.
pub fn emit_memory_fatal_report(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
        return;
    }
    emitter.blank();
    emitter.comment("--- runtime: memory_fatal_report ---");
    emitter.label_global("__rt_memory_fatal_report");
    // -- lift the limit and capture the facts the text needs; nothing below allocates --
    elephc_memoir::memory::emit_begin_allocation_failure_report(emitter);
    elephc_memoir::strings::capture_buffer::emit_reset(emitter);
    elephc_memoir::buffers::output::emit_clear_control(
        emitter, elephc_memoir::buffers::output::ControlField::InHandler,
    );
    elephc_memoir::buffers::output::emit_reset_depth(emitter);
    emitter.instruction("bl __rt_fatal_route_enable");                          // the report text follows display_errors (stdout, stderr or nothing)
    emitter.instruction("sub sp, sp, #32");                                     // reserve the linkage, keeping the stack 16-byte aligned
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the frame pointer
    write_symbol_aarch64(emitter, "_uncaught_exc_nl", 1);                       // php starts the report with a newline
    write_symbol_aarch64(emitter, "_heap_fatal_prefix", HEAP_FATAL_PREFIX.len());
    write_number_aarch64(emitter, "_heap_fail_limit");
    write_symbol_aarch64(emitter, "_heap_fatal_middle", HEAP_FATAL_MIDDLE.len());
    write_number_aarch64(emitter, "_heap_fail_request");
    write_symbol_aarch64(emitter, "_heap_fatal_close", HEAP_FATAL_CLOSE.len());
    emitter.instruction("bl __rt_fatal_site_trace");                            // ` in <file> on line <n>`, then the Stack trace: block
    emitter.instruction(&format!("mov x0, #{}", UNCAUGHT_EXIT_STATUS));         // the exit hooks are told the exit status
    emitter.instruction("bl __rt_run_exit_hook");                               // shut hosted PHP extensions down (RSHUTDOWN, MSHUTDOWN)
    emitter.instruction(&format!("mov x0, #{}", UNCAUGHT_EXIT_STATUS));         // PHP exits 255 on a fatal error
    emitter.syscall(1);
}

/// Emits `__rt_memory_fatal_report` for Linux x86_64 (System V AMD64).
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: memory_fatal_report ---");
    emitter.label_global("__rt_memory_fatal_report");
    emitter.instruction("and rsp, -16");                                        // realign for the calls below; this helper never returns
    elephc_memoir::memory::emit_begin_allocation_failure_report(emitter);
    elephc_memoir::strings::capture_buffer::emit_reset(emitter);
    elephc_memoir::buffers::output::emit_clear_control(
        emitter, elephc_memoir::buffers::output::ControlField::InHandler,
    );
    elephc_memoir::buffers::output::emit_reset_depth(emitter);
    emitter.instruction("call __rt_fatal_route_enable");                        // the report text follows display_errors (stdout, stderr or nothing)
    emitter.instruction("push rbp");                                            // save the frame pointer; also restores 16-byte alignment for calls
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 8");                                          // rsp lands on a 16-byte boundary for the calls below
    write_symbol_x86_64(emitter, "_uncaught_exc_nl", 1);                        // php starts the report with a newline
    write_symbol_x86_64(emitter, "_heap_fatal_prefix", HEAP_FATAL_PREFIX.len());
    write_number_x86_64(emitter, "_heap_fail_limit");
    write_symbol_x86_64(emitter, "_heap_fatal_middle", HEAP_FATAL_MIDDLE.len());
    write_number_x86_64(emitter, "_heap_fail_request");
    write_symbol_x86_64(emitter, "_heap_fatal_close", HEAP_FATAL_CLOSE.len());
    emitter.instruction("call __rt_fatal_site_trace");                          // ` in <file> on line <n>`, then the Stack trace: block
    emitter.instruction(&format!("mov edi, {}", UNCAUGHT_EXIT_STATUS));         // the exit hooks are told the exit status
    emitter.instruction("call __rt_run_exit_hook");                             // shut hosted PHP extensions down (RSHUTDOWN, MSHUTDOWN)
    emitter.instruction(&format!("mov edi, {}", UNCAUGHT_EXIT_STATUS));         // PHP exits 255 on a fatal error
    emitter.instruction("mov eax, 231");                                        // Linux exit_group syscall
    emitter.instruction("syscall");                                             // terminate the process
    emitter.instruction("ud2");                                                 // terminate control flow if the exit syscall unexpectedly returns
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
            emit_memory_fatal_report(&mut emitter);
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
