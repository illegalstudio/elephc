//! Purpose:
//! Emits `__rt_stack_overflow`, the controlled fatal reached when a function prologue finds the
//! stack pointer below `_stack_limit`: php's uncaught `Error` report naming the stack size.
//!
//! Called from:
//! - Compiled function prologues, by a plain branch, never a call.
//!
//! Key details:
//! - Reference PHP 8.5:
//!
//!   ```text
//!   (blank line)
//!   Fatal error: Uncaught Error: Maximum call stack size of 8339456 bytes (zend.max_allowed_stack_size - zend.reserved_stack_size) reached. Infinite recursion? in /path/f.php:3
//!   Stack trace:
//!   #0 /path/f.php(3): f(1)
//!   #1 {main}
//!     thrown in /path/f.php on line 3
//!   ```
//!
//! - php throws a catchable `Error`; here the condition ends the program, because it is found with
//!   only the reserve of `runtime::system::stack_guard` left. That reserve is what the report runs
//!   on: the published floor is lowered by `REPORT_STACK_BYTES` first, so an output handler or a
//!   shutdown function may still run, and one that recurses in turn ends the program quietly
//!   through `_stack_fatal_active`.
//! - The size is `_stack_limit_bytes`, written by `__rt_stack_limit_init`.
//! - The location is the last published diagnostic site, the entry file standing in for its file.
//! - A library or PHP extension host receives a recoverable error instead of a report.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::data::{STACK_FATAL_MIDDLE, STACK_FATAL_PREFIX};
use crate::codegen_support::{abi, emit::Emitter};

use super::fatal_site::{write_number_aarch64, write_number_x86_64, write_symbol_aarch64, write_symbol_x86_64};
use super::UNCAUGHT_EXIT_STATUS;

/// How far the published stack floor moves down while the report and the shutdown run: half of
/// the guard's reserve, leaving the other half to the runtime helpers.
const REPORT_STACK_BYTES: i64 = crate::codegen_support::runtime::system::STACK_GUARD_RESERVE_BYTES / 2;

/// Emits `__rt_stack_overflow` for the target architecture.
pub fn emit_stack_overflow(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stack_overflow (controlled call-depth fatal) ---");
    emitter.label_global("__rt_stack_overflow");
    // A library or PHP extension host receives the recoverable error after native cleanup,
    // without a report: the process and its output are the host's. The call falls through in a
    // program, or with no host boundary active.
    abi::emit_cdylib_exit_escape(emitter);
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 body of `__rt_stack_overflow`.
fn emit_aarch64(emitter: &mut Emitter) {
    abi::emit_load_symbol_to_reg(emitter, "x10", "_stack_fatal_active", 0);
    emitter.instruction("cbnz x10, __rt_stack_overflow_exit");                  // the report or a shutdown function recursed too: end quietly
    emitter.instruction("mov x10, #1");                                         // mark the report as running
    abi::emit_store_reg_to_symbol(emitter, "x10", "_stack_fatal_active", 0);
    abi::emit_load_symbol_to_reg(emitter, "x10", "_stack_limit", 0);
    abi::emit_load_int_immediate(emitter, "x11", REPORT_STACK_BYTES);
    emitter.instruction("sub x10, x10, x11");                                   // let the report and the shutdown use part of the reserve
    abi::emit_store_reg_to_symbol(emitter, "x10", "_stack_limit", 0);
    emitter.instruction("mov x10, #0");                                         // zero clears the capture flags below
    abi::emit_store_reg_to_symbol(emitter, "x10", "_print_r_mode", 0);          // abandon a print_r(..., true) capture
    abi::emit_store_reg_to_symbol(emitter, "x10", "_ob_in_handler", 0);         // output produced inside an ob handler is no longer discarded
    emitter.instruction("sub sp, sp, #16");                                     // reserve the linkage, keeping the stack 16-byte aligned
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the frame pointer
    emitter.instruction("bl __rt_ob_flush_all");                                // buffered output precedes the report, as for any uncaught Error
    emitter.instruction("bl __rt_fatal_route_enable");                          // the report text follows display_errors (stdout, stderr or nothing)
    // -- the entry file stands in for a site that published only its line --
    abi::emit_load_symbol_to_reg(emitter, "x10", "_php_diagnostic_file", 0);
    emitter.instruction("cbnz x10, __rt_stack_overflow_site");                  // the published file names the site
    abi::emit_symbol_address(emitter, "x10", "_script_source_file");
    abi::emit_store_reg_to_symbol(emitter, "x10", "_php_diagnostic_file", 0);
    abi::emit_load_symbol_to_reg(emitter, "x10", "_script_source_file_len", 0);
    abi::emit_store_reg_to_symbol(emitter, "x10", "_php_diagnostic_file_len", 0);
    emitter.label("__rt_stack_overflow_site");
    write_symbol_aarch64(emitter, "_stack_fatal_prefix", STACK_FATAL_PREFIX.len());
    write_number_aarch64(emitter, "_stack_limit_bytes");
    write_symbol_aarch64(emitter, "_stack_fatal_middle", STACK_FATAL_MIDDLE.len());
    write_site_file_aarch64(emitter);
    write_symbol_aarch64(emitter, "_uncaught_exc_colon", 1);                    // ":"
    write_number_aarch64(emitter, "_php_diagnostic_line");
    emitter.instruction("bl __rt_fatal_trace_block");                           // the Stack trace: block, one line per live frame
    write_symbol_aarch64(emitter, "_stack_fatal_thrown_in", 12);                // "  thrown in "
    write_site_file_aarch64(emitter);
    write_symbol_aarch64(emitter, "_uncaught_exc_on_line", 9);                  // " on line "
    write_number_aarch64(emitter, "_php_diagnostic_line");
    write_symbol_aarch64(emitter, "_uncaught_exc_nl", 1);                       // terminating newline
    abi::emit_cdylib_exit_escape(emitter);
    emitter.instruction(&format!("mov x0, #{}", UNCAUGHT_EXIT_STATUS));         // PHP exits 255 for an uncaught Error
    emitter.instruction("b __rt_uncaught_exit_with_status");                    // shutdown functions, output buffers, exit hooks and exit
    emitter.label("__rt_stack_overflow_exit");
    abi::emit_cdylib_exit_escape(emitter);
    emitter.instruction(&format!("mov x0, #{}", UNCAUGHT_EXIT_STATUS));         // the status of the report that was under way
    emitter.syscall(1);
}

/// Writes the published site file through the echo funnel (AArch64).
fn write_site_file_aarch64(emitter: &mut Emitter) {
    abi::emit_load_symbol_to_reg(emitter, "x0", "_php_diagnostic_file", 0);
    abi::emit_load_symbol_to_reg(emitter, "x1", "_php_diagnostic_file_len", 0);
    emitter.instruction("bl __rt_stdout_write");                                // write the source file name
}

/// Emits the Linux x86_64 body of `__rt_stack_overflow`.
fn emit_x86_64(emitter: &mut Emitter) {
    abi::emit_load_symbol_to_reg(emitter, "r10", "_stack_fatal_active", 0);
    emitter.instruction("test r10, r10");                                       // is the report already running?
    emitter.instruction("jnz __rt_stack_overflow_exit");                        // the report or a shutdown function recursed too: end quietly
    emitter.instruction("mov r10d, 1");                                         // mark the report as running
    abi::emit_store_reg_to_symbol(emitter, "r10", "_stack_fatal_active", 0);
    abi::emit_load_symbol_to_reg(emitter, "r10", "_stack_limit", 0);
    emitter.instruction(&format!("sub r10, {}", REPORT_STACK_BYTES));           // let the report and the shutdown use part of the reserve
    abi::emit_store_reg_to_symbol(emitter, "r10", "_stack_limit", 0);
    emitter.instruction("xor r10d, r10d");                                      // zero clears the capture flags below
    abi::emit_store_reg_to_symbol(emitter, "r10", "_print_r_mode", 0);          // abandon a print_r(..., true) capture
    abi::emit_store_reg_to_symbol(emitter, "r10", "_ob_in_handler", 0);         // output produced inside an ob handler is no longer discarded
    emitter.instruction("and rsp, -16");                                        // entered by a jump: realign for the calls below
    emitter.instruction("call __rt_ob_flush_all");                              // buffered output precedes the report, as for any uncaught Error
    emitter.instruction("call __rt_fatal_route_enable");                        // the report text follows display_errors (stdout, stderr or nothing)
    // -- the entry file stands in for a site that published only its line --
    abi::emit_load_symbol_to_reg(emitter, "r10", "_php_diagnostic_file", 0);
    emitter.instruction("test r10, r10");                                       // did the site publish its own file?
    emitter.instruction("jnz __rt_stack_overflow_site");                        // the published file names the site
    abi::emit_symbol_address(emitter, "r10", "_script_source_file");
    abi::emit_store_reg_to_symbol(emitter, "r10", "_php_diagnostic_file", 0);
    abi::emit_load_symbol_to_reg(emitter, "r10", "_script_source_file_len", 0);
    abi::emit_store_reg_to_symbol(emitter, "r10", "_php_diagnostic_file_len", 0);
    emitter.label("__rt_stack_overflow_site");
    write_symbol_x86_64(emitter, "_stack_fatal_prefix", STACK_FATAL_PREFIX.len());
    write_number_x86_64(emitter, "_stack_limit_bytes");
    write_symbol_x86_64(emitter, "_stack_fatal_middle", STACK_FATAL_MIDDLE.len());
    write_site_file_x86_64(emitter);
    write_symbol_x86_64(emitter, "_uncaught_exc_colon", 1);                     // ":"
    write_number_x86_64(emitter, "_php_diagnostic_line");
    emitter.instruction("call __rt_fatal_trace_block");                         // the Stack trace: block, one line per live frame
    write_symbol_x86_64(emitter, "_stack_fatal_thrown_in", 12);                 // "  thrown in "
    write_site_file_x86_64(emitter);
    write_symbol_x86_64(emitter, "_uncaught_exc_on_line", 9);                   // " on line "
    write_number_x86_64(emitter, "_php_diagnostic_line");
    write_symbol_x86_64(emitter, "_uncaught_exc_nl", 1);                        // terminating newline
    abi::emit_cdylib_exit_escape(emitter);
    emitter.instruction(&format!("mov edi, {}", UNCAUGHT_EXIT_STATUS));         // PHP exits 255 for an uncaught Error
    emitter.instruction("jmp __rt_uncaught_exit_with_status");                  // shutdown functions, output buffers, exit hooks and exit
    emitter.label("__rt_stack_overflow_exit");
    abi::emit_cdylib_exit_escape(emitter);
    emitter.instruction(&format!("mov edi, {}", UNCAUGHT_EXIT_STATUS));         // the status of the report that was under way
    emitter.instruction("mov eax, 231");                                        // Linux exit_group syscall
    emitter.instruction("syscall");                                             // terminate the process
}

/// Writes the published site file through the echo funnel (x86_64).
fn write_site_file_x86_64(emitter: &mut Emitter) {
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_php_diagnostic_file", 0);
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_php_diagnostic_file_len", 0);
    emitter.instruction("call __rt_stdout_write");                              // write the source file name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Every supported target guards against re-entry, reports the stack size with its location
    /// and trace, and leaves through the uncaught exception's shutdown sequence.
    #[test]
    fn stack_overflow_reports_an_uncaught_error_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).expect("a supported target"));
            emit_stack_overflow(&mut emitter);
            let asm = emitter.output();
            for needle in [
                "_stack_fatal_active", "_stack_limit_bytes", "_stack_fatal_middle",
                "__rt_fatal_route_enable", "__rt_fatal_trace_block", "_php_diagnostic_line",
                "__rt_uncaught_exit_with_status", "255",
            ] {
                assert!(asm.contains(needle), "{name}: missing {needle}");
            }
            assert!(!asm.contains("__rt_heap_alloc"), "{name}: the report must not allocate");
        }
    }

    /// Cdylib stack exhaustion must unwind through the active host boundary while
    /// retaining the standalone exit sequence as the inactive-boundary fallback.
    #[test]
    fn test_stack_overflow_escapes_active_cdylib_boundary() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            emit_stack_overflow(&mut emitter);
            let asm = emitter.output();
            assert!(
                asm.contains(crate::codegen_support::cdylib::BOUNDARY_ACTIVE),
                "{target:?}: {asm}"
            );
            assert!(
                asm.contains(crate::codegen_support::cdylib::BOUNDARY_STATUS),
                "{target:?}: {asm}"
            );
            assert!(asm.contains("__rt_throw_current"), "{target:?}: {asm}");
            assert!(
                asm.contains(if target.arch == Arch::X86_64 {
                    "mov edi, 255"
                } else {
                    "mov x0, #255"
                }),
                "{target:?}: {asm}"
            );
        }
    }
}
