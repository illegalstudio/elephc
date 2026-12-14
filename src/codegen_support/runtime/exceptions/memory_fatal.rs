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
//!   (stdout, or the `--web` response body), renders the frames with `__rt_uncaught_write_trace`,
//!   and exits through `__rt_run_exit_hook` with status 255.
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
    emitter.instruction("sub sp, sp, #32");                                     // reserve the frame count slot and linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the frame pointer
    write_symbol_aarch64(emitter, "_uncaught_exc_nl", 1);                       // php starts the report with a newline
    write_symbol_aarch64(emitter, "_heap_fatal_prefix", HEAP_FATAL_PREFIX.len());
    write_number_aarch64(emitter, "_heap_fail_limit");
    write_symbol_aarch64(emitter, "_heap_fatal_middle", HEAP_FATAL_MIDDLE.len());
    write_number_aarch64(emitter, "_heap_fail_request");
    write_symbol_aarch64(emitter, "_heap_fatal_close", HEAP_FATAL_CLOSE.len());
    // -- ` in <file> on line <n>` from the last published diagnostic site --
    abi::emit_load_symbol_to_reg(emitter, "x10", "_php_diagnostic_line", 0);
    emitter.instruction("cbz x10, __rt_memory_fatal_trace");                    // no site was ever published: omit the location rather than invent one
    abi::emit_load_symbol_to_reg(emitter, "x11", "_php_diagnostic_file", 0);
    emitter.instruction("cbnz x11, __rt_memory_fatal_file_ready");              // a published file names the site
    abi::emit_symbol_address(emitter, "x11", "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, "x12", "_script_source_file_len", 0);
    emitter.instruction("b __rt_memory_fatal_file_len");                        // the program entry file is the fallback site file
    emitter.label("__rt_memory_fatal_file_ready");
    abi::emit_load_symbol_to_reg(emitter, "x12", "_php_diagnostic_file_len", 0);
    emitter.label("__rt_memory_fatal_file_len");
    emitter.instruction("cbz x12, __rt_memory_fatal_trace");                    // a module with no source path has no filename to print
    write_symbol_aarch64(emitter, "_uncaught_exc_in", 4);                       // " in "
    abi::emit_load_symbol_to_reg(emitter, "x11", "_php_diagnostic_file", 0);
    emitter.instruction("cbnz x11, __rt_memory_fatal_file_write");              // use the published file when there is one
    abi::emit_symbol_address(emitter, "x11", "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, "x12", "_script_source_file_len", 0);
    emitter.instruction("b __rt_memory_fatal_file_emit");                       // write the fallback entry file
    emitter.label("__rt_memory_fatal_file_write");
    abi::emit_load_symbol_to_reg(emitter, "x12", "_php_diagnostic_file_len", 0);
    emitter.label("__rt_memory_fatal_file_emit");
    emitter.instruction("mov x0, x11");                                         // the write funnel takes the filename pointer in x0
    emitter.instruction("mov x1, x12");                                         // and its length in x1
    emitter.instruction("bl __rt_stdout_write");                                // write the site file
    write_symbol_aarch64(emitter, "_uncaught_exc_on_line", 9);                  // " on line "
    write_number_aarch64(emitter, "_php_diagnostic_line");
    // -- the trace block: live frames, then the closing {main} line --
    emitter.label("__rt_memory_fatal_trace");
    write_symbol_aarch64(emitter, "_uncaught_exc_stack_trace", 14);             // "\nStack trace:\n"
    emitter.instruction("mov x0, #0");                                          // no synthetic builtin frame: numbering starts at zero
    emitter.instruction("bl __rt_uncaught_write_trace");                        // one `#n file(line): call(args)` line per live frame; x0 = frame count
    emitter.instruction("str x0, [sp]");                                        // keep the count: it is the index of the closing {main} line
    write_symbol_aarch64(emitter, "_uncaught_exc_hash", 1);                     // "#"
    emitter.instruction("ldr x0, [sp]");                                        // reload the frame count the writers may have clobbered
    emitter.instruction("bl __rt_itoa");                                        // returns pointer in x1 and length in x2
    emitter.instruction("mov x0, x1");                                          // the write funnel takes the digits pointer in x0
    emitter.instruction("mov x1, x2");                                          // and their length in x1
    emitter.instruction("bl __rt_stdout_write");                                // write the {main} frame index
    write_symbol_aarch64(emitter, "_uncaught_exc_main", 7);                     // " {main}"
    write_symbol_aarch64(emitter, "_uncaught_exc_nl", 1);                       // terminating newline
    emitter.instruction(&format!("mov x0, #{}", UNCAUGHT_EXIT_STATUS));         // the exit hooks are told the exit status
    emitter.instruction("bl __rt_run_exit_hook");                               // shut hosted PHP extensions down (RSHUTDOWN, MSHUTDOWN)
    emitter.instruction(&format!("mov x0, #{}", UNCAUGHT_EXIT_STATUS));         // PHP exits 255 on a fatal error
    emitter.syscall(1);
}

/// Writes `len` bytes starting at `symbol` through `__rt_stdout_write` (AArch64).
fn write_symbol_aarch64(emitter: &mut Emitter, symbol: &str, len: usize) {
    abi::emit_symbol_address(emitter, "x0", symbol);
    emitter.instruction(&format!("mov x1, #{}", len));                          // byte length of the fixed text
    emitter.instruction("bl __rt_stdout_write");                                // write it through the echo funnel
}

/// Writes the decimal digits of the 64-bit value stored at `symbol` (AArch64).
fn write_number_aarch64(emitter: &mut Emitter, symbol: &str) {
    abi::emit_load_symbol_to_reg(emitter, "x0", symbol, 0);
    emitter.instruction("bl __rt_itoa");                                        // returns pointer in x1 and length in x2
    emitter.instruction("mov x0, x1");                                          // the write funnel takes the digits pointer in x0
    emitter.instruction("mov x1, x2");                                          // and their length in x1
    emitter.instruction("bl __rt_stdout_write");                                // write the decimal digits
}

/// Emits `__rt_memory_fatal_report` for Linux x86_64 (System V AMD64).
fn emit_x86_64(emitter: &mut Emitter) {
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
    emitter.instruction("sub rsp, 8");                                          // reserve the frame count slot; rsp lands on a 16-byte boundary for the calls below
    write_symbol_x86_64(emitter, "_uncaught_exc_nl", 1);                        // php starts the report with a newline
    write_symbol_x86_64(emitter, "_heap_fatal_prefix", HEAP_FATAL_PREFIX.len());
    write_number_x86_64(emitter, "_heap_fail_limit");
    write_symbol_x86_64(emitter, "_heap_fatal_middle", HEAP_FATAL_MIDDLE.len());
    write_number_x86_64(emitter, "_heap_fail_request");
    write_symbol_x86_64(emitter, "_heap_fatal_close", HEAP_FATAL_CLOSE.len());
    // -- ` in <file> on line <n>` from the last published diagnostic site --
    abi::emit_load_symbol_to_reg(emitter, "r10", "_php_diagnostic_line", 0);
    emitter.instruction("test r10, r10");                                       // was a diagnostic site ever published?
    emitter.instruction("jz __rt_memory_fatal_trace");                          // no site: omit the location rather than invent one
    abi::emit_load_symbol_to_reg(emitter, "r11", "_php_diagnostic_file", 0);
    emitter.instruction("test r11, r11");                                       // did a call site publish its own file?
    emitter.instruction("jnz __rt_memory_fatal_file_ready");                    // a published file names the site
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_script_source_file_len", 0);
    emitter.instruction("jmp __rt_memory_fatal_file_len");                      // the program entry file is the fallback site file
    emitter.label("__rt_memory_fatal_file_ready");
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_php_diagnostic_file_len", 0);
    emitter.label("__rt_memory_fatal_file_len");
    emitter.instruction("test rcx, rcx");                                       // a module with no source path has no filename to print
    emitter.instruction("jz __rt_memory_fatal_trace");                          // omit the location
    write_symbol_x86_64(emitter, "_uncaught_exc_in", 4);                        // " in "
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_php_diagnostic_file", 0);
    emitter.instruction("test rdi, rdi");                                       // did a call site publish its own file?
    emitter.instruction("jnz __rt_memory_fatal_file_write");                    // use the published file when there is one
    abi::emit_symbol_address(emitter, "rdi", "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_script_source_file_len", 0);
    emitter.instruction("jmp __rt_memory_fatal_file_emit");                     // write the fallback entry file
    emitter.label("__rt_memory_fatal_file_write");
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_php_diagnostic_file_len", 0);
    emitter.label("__rt_memory_fatal_file_emit");
    emitter.instruction("call __rt_stdout_write");                              // write the site file (pointer in rdi, length in rsi)
    write_symbol_x86_64(emitter, "_uncaught_exc_on_line", 9);                   // " on line "
    write_number_x86_64(emitter, "_php_diagnostic_line");
    // -- the trace block: live frames, then the closing {main} line --
    emitter.label("__rt_memory_fatal_trace");
    write_symbol_x86_64(emitter, "_uncaught_exc_stack_trace", 14);              // "\nStack trace:\n"
    emitter.instruction("xor eax, eax");                                        // no synthetic builtin frame: numbering starts at zero
    emitter.instruction("call __rt_uncaught_write_trace");                      // one `#n file(line): call(args)` line per live frame; rax = frame count
    emitter.instruction("mov QWORD PTR [rsp], rax");                            // keep the count: it is the index of the closing {main} line
    write_symbol_x86_64(emitter, "_uncaught_exc_hash", 1);                      // "#"
    emitter.instruction("mov rax, QWORD PTR [rsp]");                            // reload the frame count the writers may have clobbered
    emitter.instruction("call __rt_itoa");                                      // returns pointer in rax and length in rdx
    emitter.instruction("mov rdi, rax");                                        // the write funnel takes the digits pointer in rdi
    emitter.instruction("mov rsi, rdx");                                        // and their length in rsi
    emitter.instruction("call __rt_stdout_write");                              // write the {main} frame index
    write_symbol_x86_64(emitter, "_uncaught_exc_main", 7);                      // " {main}"
    write_symbol_x86_64(emitter, "_uncaught_exc_nl", 1);                        // terminating newline
    emitter.instruction(&format!("mov edi, {}", UNCAUGHT_EXIT_STATUS));         // the exit hooks are told the exit status
    emitter.instruction("call __rt_run_exit_hook");                             // shut hosted PHP extensions down (RSHUTDOWN, MSHUTDOWN)
    emitter.instruction(&format!("mov edi, {}", UNCAUGHT_EXIT_STATUS));         // PHP exits 255 on a fatal error
    emitter.instruction("mov eax, 231");                                        // Linux exit_group syscall
    emitter.instruction("syscall");                                             // terminate the process
    emitter.instruction("ud2");                                                 // terminate control flow if the exit syscall unexpectedly returns
}

/// Writes `len` bytes starting at `symbol` through `__rt_stdout_write` (x86_64).
fn write_symbol_x86_64(emitter: &mut Emitter, symbol: &str, len: usize) {
    abi::emit_symbol_address(emitter, "rdi", symbol);
    emitter.instruction(&format!("mov esi, {}", len));                          // byte length of the fixed text
    emitter.instruction("call __rt_stdout_write");                              // write it through the echo funnel
}

/// Writes the decimal digits of the 64-bit value stored at `symbol` (x86_64).
fn write_number_x86_64(emitter: &mut Emitter, symbol: &str) {
    abi::emit_load_symbol_to_reg(emitter, "rax", symbol, 0);
    emitter.instruction("call __rt_itoa");                                      // returns pointer in rax and length in rdx
    emitter.instruction("mov rdi, rax");                                        // the write funnel takes the digits pointer in rdi
    emitter.instruction("mov rsi, rdx");                                        // and their length in rsi
    emitter.instruction("call __rt_stdout_write");                              // write the decimal digits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};

    /// Every supported target lifts the limit before writing, reuses the uncaught trace walker
    /// and exits with PHP's fatal status through the exit hook.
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
                "_heap_fail_limit", "_heap_fatal_close", "__rt_uncaught_write_trace",
                "__rt_run_exit_hook", "_php_diagnostic_line", "_ob_level",
            ] {
                assert!(asm.contains(needle), "{target:?}: missing {needle}");
            }
            assert!(!asm.contains("__rt_heap_alloc"), "{target:?}: the report must not allocate");
            assert!(!asm.contains("__rt_ob_flush_all"), "{target:?}: buffers are discarded, not flushed");
        }
    }
}
