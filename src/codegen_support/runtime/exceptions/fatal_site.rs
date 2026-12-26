//! Purpose:
//! Emits `__rt_fatal_site_trace`, the tail every located runtime fatal report shares: php's
//! ` in <file> on line <n>` after the message, then the `Stack trace:` block and its closing
//! `#<n> {main}` line.
//!
//! Called from:
//! - `__rt_stack_overflow` (`super::stack_fatal`), for the trace block alone.
//! - `__rt_memory_fatal_report` (`super::memory_fatal`) and `__rt_ob_handler_fatal`
//!   (`crate::codegen_support::runtime::io::ob_handler_fatal`), once the message is written.
//!
//! Key details:
//! - The location is the last diagnostic site compiled code published (`_php_diagnostic_file` /
//!   `_php_diagnostic_line`, the slots a `Warning: ... on line N` reads); the program's entry file
//!   stands in when a site published only its line. No site, or a module without a source path,
//!   omits the location rather than inventing one.
//! - The frames come from `__rt_uncaught_write_trace` with no synthetic builtin frame, so the
//!   builtin that raised the fatal is not listed, as for an uncaught exception's live trace.
//! - Writes go through `__rt_stdout_write`; nothing here allocates. Returns to the caller.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::{abi, emit::Emitter};

/// Emits `__rt_fatal_site_trace` for the target architecture.
pub fn emit_fatal_site_trace(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fatal_site_trace ---");
    emitter.label_global("__rt_fatal_site_trace");
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
        emit_trace_block_x86_64(emitter);
    } else {
        emit_aarch64(emitter);
        emit_trace_block_aarch64(emitter);
    }
}

/// Emits the AArch64 body: the location, then the trace block.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #32");                                     // reserve the frame count slot and linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the frame pointer
    // -- ` in <file> on line <n>` from the last published diagnostic site --
    abi::emit_load_symbol_to_reg(emitter, "x10", "_php_diagnostic_line", 0);
    emitter.instruction("cbz x10, __rt_fatal_site_trace_block");                // no site was ever published: omit the location rather than invent one
    abi::emit_load_symbol_to_reg(emitter, "x11", "_php_diagnostic_file", 0);
    emitter.instruction("cbnz x11, __rt_fatal_site_file_ready");                // a published file names the site
    abi::emit_symbol_address(emitter, "x11", "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, "x12", "_script_source_file_len", 0);
    emitter.instruction("b __rt_fatal_site_file_len");                          // the program entry file is the fallback site file
    emitter.label("__rt_fatal_site_file_ready");
    abi::emit_load_symbol_to_reg(emitter, "x12", "_php_diagnostic_file_len", 0);
    emitter.label("__rt_fatal_site_file_len");
    emitter.instruction("cbz x12, __rt_fatal_site_trace_block");                // a module with no source path has no filename to print
    write_symbol_aarch64(emitter, "_uncaught_exc_in", 4);                       // " in "
    abi::emit_load_symbol_to_reg(emitter, "x11", "_php_diagnostic_file", 0);
    emitter.instruction("cbnz x11, __rt_fatal_site_file_write");                // use the published file when there is one
    abi::emit_symbol_address(emitter, "x11", "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, "x12", "_script_source_file_len", 0);
    emitter.instruction("b __rt_fatal_site_file_emit");                         // write the fallback entry file
    emitter.label("__rt_fatal_site_file_write");
    abi::emit_load_symbol_to_reg(emitter, "x12", "_php_diagnostic_file_len", 0);
    emitter.label("__rt_fatal_site_file_emit");
    emitter.instruction("mov x0, x11");                                         // the write funnel takes the filename pointer in x0
    emitter.instruction("mov x1, x12");                                         // and its length in x1
    emitter.instruction("bl __rt_stdout_write");                                // write the site file
    write_symbol_aarch64(emitter, "_uncaught_exc_on_line", 9);                  // " on line "
    write_number_aarch64(emitter, "_php_diagnostic_line");
    emitter.label("__rt_fatal_site_trace_block");
    emitter.instruction("bl __rt_fatal_trace_block");                           // the trace block: live frames, then the closing {main} line
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.instruction("ret");                                                 // back to the report, which exits
}

/// Emits `__rt_fatal_trace_block` for AArch64: the live frames, then the closing `{main}` line.
fn emit_trace_block_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fatal_trace_block ---");
    emitter.label_global("__rt_fatal_trace_block");
    emitter.instruction("sub sp, sp, #32");                                     // reserve the frame count slot and linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the frame pointer
    // -- the trace block: live frames, then the closing {main} line --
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
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.instruction("ret");                                                 // back to the report, which exits
}

/// Emits the x86_64 body: the location, then the trace block.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // save the frame pointer; also restores 16-byte alignment for calls
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve the frame count slot, alignment intact
    // -- ` in <file> on line <n>` from the last published diagnostic site --
    abi::emit_load_symbol_to_reg(emitter, "r10", "_php_diagnostic_line", 0);
    emitter.instruction("test r10, r10");                                       // was a diagnostic site ever published?
    emitter.instruction("jz __rt_fatal_site_trace_block");                      // no site: omit the location rather than invent one
    abi::emit_load_symbol_to_reg(emitter, "r11", "_php_diagnostic_file", 0);
    emitter.instruction("test r11, r11");                                       // did a call site publish its own file?
    emitter.instruction("jnz __rt_fatal_site_file_ready");                      // a published file names the site
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_script_source_file_len", 0);
    emitter.instruction("jmp __rt_fatal_site_file_len");                        // the program entry file is the fallback site file
    emitter.label("__rt_fatal_site_file_ready");
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_php_diagnostic_file_len", 0);
    emitter.label("__rt_fatal_site_file_len");
    emitter.instruction("test rcx, rcx");                                       // a module with no source path has no filename to print
    emitter.instruction("jz __rt_fatal_site_trace_block");                      // omit the location
    write_symbol_x86_64(emitter, "_uncaught_exc_in", 4);                        // " in "
    abi::emit_load_symbol_to_reg(emitter, "rdi", "_php_diagnostic_file", 0);
    emitter.instruction("test rdi, rdi");                                       // did a call site publish its own file?
    emitter.instruction("jnz __rt_fatal_site_file_write");                      // use the published file when there is one
    abi::emit_symbol_address(emitter, "rdi", "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_script_source_file_len", 0);
    emitter.instruction("jmp __rt_fatal_site_file_emit");                       // write the fallback entry file
    emitter.label("__rt_fatal_site_file_write");
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_php_diagnostic_file_len", 0);
    emitter.label("__rt_fatal_site_file_emit");
    emitter.instruction("call __rt_stdout_write");                              // write the site file (pointer in rdi, length in rsi)
    write_symbol_x86_64(emitter, "_uncaught_exc_on_line", 9);                   // " on line "
    write_number_x86_64(emitter, "_php_diagnostic_line");
    emitter.label("__rt_fatal_site_trace_block");
    emitter.instruction("call __rt_fatal_trace_block");                         // the trace block: live frames, then the closing {main} line
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // back to the report, which exits
}

/// Emits `__rt_fatal_trace_block` for x86_64: the live frames, then the closing `{main}` line.
fn emit_trace_block_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fatal_trace_block ---");
    emitter.label_global("__rt_fatal_trace_block");
    emitter.instruction("push rbp");                                            // save the frame pointer; also restores 16-byte alignment for calls
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve the frame count slot, alignment intact
    // -- the trace block: live frames, then the closing {main} line --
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
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // back to the report, which exits
}

/// Writes `len` bytes starting at `symbol` through `__rt_stdout_write` (AArch64).
pub(crate) fn write_symbol_aarch64(emitter: &mut Emitter, symbol: &str, len: usize) {
    abi::emit_symbol_address(emitter, "x0", symbol);
    emitter.instruction(&format!("mov x1, #{}", len));                          // byte length of the fixed text
    emitter.instruction("bl __rt_stdout_write");                                // write it through the echo funnel
}

/// Writes the decimal digits of the 64-bit value stored at `symbol` (AArch64).
pub(crate) fn write_number_aarch64(emitter: &mut Emitter, symbol: &str) {
    abi::emit_load_symbol_to_reg(emitter, "x0", symbol, 0);
    emitter.instruction("bl __rt_itoa");                                        // returns pointer in x1 and length in x2
    emitter.instruction("mov x0, x1");                                          // the write funnel takes the digits pointer in x0
    emitter.instruction("mov x1, x2");                                          // and their length in x1
    emitter.instruction("bl __rt_stdout_write");                                // write the decimal digits
}

/// Writes `len` bytes starting at `symbol` through `__rt_stdout_write` (x86_64).
pub(crate) fn write_symbol_x86_64(emitter: &mut Emitter, symbol: &str, len: usize) {
    abi::emit_symbol_address(emitter, "rdi", symbol);
    emitter.instruction(&format!("mov esi, {}", len));                          // byte length of the fixed text
    emitter.instruction("call __rt_stdout_write");                              // write it through the echo funnel
}

/// Writes the decimal digits of the 64-bit value stored at `symbol` (x86_64).
pub(crate) fn write_number_x86_64(emitter: &mut Emitter, symbol: &str) {
    abi::emit_load_symbol_to_reg(emitter, "rax", symbol, 0);
    emitter.instruction("call __rt_itoa");                                      // returns pointer in rax and length in rdx
    emitter.instruction("mov rdi, rax");                                        // the write funnel takes the digits pointer in rdi
    emitter.instruction("mov rsi, rdx");                                        // and their length in rsi
    emitter.instruction("call __rt_stdout_write");                              // write the decimal digits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target reads the published site, walks the live frames and returns.
    #[test]
    fn fatal_site_trace_reads_the_site_and_walks_the_frames_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("a supported target");
            let mut emitter = Emitter::new(target);
            emit_fatal_site_trace(&mut emitter);
            let asm = emitter.output();
            for needle in [
                "__rt_fatal_site_trace", "_php_diagnostic_line", "_php_diagnostic_file",
                "_script_source_file", "__rt_uncaught_write_trace", "_uncaught_exc_main",
            ] {
                assert!(asm.contains(needle), "{name}: missing {needle}");
            }
            assert!(asm.trim_end().ends_with("ret"), "{name}: the tail returns to its report");
            assert!(!asm.contains("__rt_heap_alloc"), "{name}: the tail must not allocate");
        }
    }
}
