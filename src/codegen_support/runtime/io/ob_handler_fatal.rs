//! Purpose:
//! Emits `__rt_ob_handler_fatal(name, name_len)`, php's fatal for an output buffer started
//! while an output handler runs: `Fatal error: <name>(): Cannot use output buffering in output
//! buffering display handlers in <file> on line <n>`, its `Stack trace:` block, the shutdown
//! functions and exit status 255.
//!
//! Called from:
//! - `__rt_ob_start_ex` (`super::ob_buffer`), naming `ob_start`.
//! - `__rt_highlight` (`crate::codegen_support::runtime::system::highlight`), naming the
//!   highlight builtin whose return mode, or strip, would start its internal buffer.
//!
//! Key details:
//! - Reference PHP 8.5 (`php_output_lock_error()`): `php_output_deactivate()` drops every open
//!   buffer without flushing it, then the error is displayed and the request shuts down, so
//!   the shutdown functions run with no buffer open.
//! - The text follows `display_errors` through `__rt_fatal_route_enable`, ends with the shared
//!   `__rt_fatal_site_trace` tail, and the exit is the uncaught exception's shutdown sequence
//!   (`__rt_uncaught_exit_with_status`). Never returns.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::data::{OB_FATAL_IN_HANDLER, OB_FATAL_PREFIX};
use crate::codegen_support::runtime::exceptions::UNCAUGHT_EXIT_STATUS;
use crate::codegen_support::{abi, emit::Emitter};

/// The fatal's symbol.
pub(crate) const OB_HANDLER_FATAL: &str = "__rt_ob_handler_fatal";

/// The words a fatal clears before it writes: a print_r() capture, the handler guard that
/// discards output, the open buffers, and a highlight body's held exception.
const CLEARED: [&str; 5] = ["_print_r_mode", "_ob_in_handler", "_ob_level", "_ob_hold", "_ob_held_exc"];

/// Emits `__rt_ob_handler_fatal` for the target architecture.
pub fn emit_ob_handler_fatal(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ob_handler_fatal ---");
    emitter.label_global(OB_HANDLER_FATAL);
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
    } else {
        emit_aarch64(emitter);
    }
}

/// Emits the AArch64 body; the builtin's name arrives in `x0` / `x1`.
fn emit_aarch64(emitter: &mut Emitter) {
    use crate::codegen_support::runtime::exceptions::fatal_site::write_symbol_aarch64;
    emitter.instruction("sub sp, sp, #32");                                     // reserve the name and linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the frame pointer
    emitter.instruction("stp x0, x1, [sp]");                                    // keep the builtin's name across the writes
    // -- php_output_deactivate(): the open buffers are dropped, not flushed --
    for word in CLEARED {
        abi::emit_store_zero_to_symbol(emitter, word, 0);
    }
    emitter.instruction("bl __rt_fatal_route_enable");                          // the report text follows display_errors (stdout, stderr or nothing)
    write_symbol_aarch64(emitter, "_uncaught_exc_nl", 1);                       // php starts the report with a newline
    write_symbol_aarch64(emitter, "_ob_fatal_prefix", OB_FATAL_PREFIX.len());
    emitter.instruction("ldp x0, x1, [sp]");                                    // the builtin's name
    emitter.instruction("bl __rt_stdout_write");                                // write it
    write_symbol_aarch64(emitter, "_ob_fatal_in_handler", OB_FATAL_IN_HANDLER.len());
    emitter.instruction("bl __rt_fatal_site_trace");                            // ` in <file> on line <n>`, then the Stack trace: block
    emitter.instruction(&format!("mov x0, #{}", UNCAUGHT_EXIT_STATUS));         // PHP exits 255 on a fatal error
    emitter.instruction("b __rt_uncaught_exit_with_status");                    // shutdown functions, extension shutdown, exit
}

/// Emits the x86_64 body; the builtin's name arrives in `rdi` / `rsi`.
fn emit_x86_64(emitter: &mut Emitter) {
    use crate::codegen_support::runtime::exceptions::fatal_site::write_symbol_x86_64;
    emitter.instruction("push rbp");                                            // save the frame pointer; also restores 16-byte alignment for calls
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve the name, alignment intact
    emitter.instruction("mov QWORD PTR [rsp], rdi");                            // keep the builtin's name pointer across the writes
    emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                        // and its length
    // -- php_output_deactivate(): the open buffers are dropped, not flushed --
    for word in CLEARED {
        abi::emit_store_zero_to_symbol(emitter, word, 0);
    }
    emitter.instruction("call __rt_fatal_route_enable");                        // the report text follows display_errors (stdout, stderr or nothing)
    write_symbol_x86_64(emitter, "_uncaught_exc_nl", 1);                        // php starts the report with a newline
    write_symbol_x86_64(emitter, "_ob_fatal_prefix", OB_FATAL_PREFIX.len());
    emitter.instruction("mov rdi, QWORD PTR [rsp]");                            // the builtin's name
    emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                        // and its length
    emitter.instruction("call __rt_stdout_write");                              // write it
    write_symbol_x86_64(emitter, "_ob_fatal_in_handler", OB_FATAL_IN_HANDLER.len());
    emitter.instruction("call __rt_fatal_site_trace");                          // ` in <file> on line <n>`, then the Stack trace: block
    emitter.instruction(&format!("mov edi, {}", UNCAUGHT_EXIT_STATUS));         // PHP exits 255 on a fatal error
    emitter.instruction("jmp __rt_uncaught_exit_with_status");                  // shutdown functions, extension shutdown, exit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target drops the buffers before it writes, ends the text with the
    /// shared location and trace tail, and leaves through the uncaught exit sequence.
    #[test]
    fn ob_handler_fatal_drops_buffers_then_reports_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("a supported target");
            let mut emitter = Emitter::new(target);
            emit_ob_handler_fatal(&mut emitter);
            let asm = emitter.output();
            let dropped = asm.find("_ob_level").expect("the buffers are dropped");
            let first_write = asm.find("__rt_stdout_write").expect("the report is written");
            assert!(dropped < first_write, "{name}: the buffers go before any write");
            for needle in ["_ob_fatal_prefix", "_ob_fatal_in_handler", "__rt_fatal_site_trace", "__rt_uncaught_exit_with_status"] {
                assert!(asm.contains(needle), "{name}: missing {needle}");
            }
            assert!(!asm.contains("__rt_ob_flush_all"), "{name}: buffers are discarded, not flushed");
        }
    }
}
