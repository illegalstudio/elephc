//! Purpose:
//! Emits the display_errors routing shared by every runtime fatal report: the one-shot
//! `__rt_fatal_route_enable` switch the report entry points call, and the raw-syscall
//! `__rt_fatal_raw_write` the frame-reader-less uncaught paths use.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` for the helper emission.
//! - `__rt_report_uncaught_exception` and `__rt_memory_fatal_report` call the switch once the
//!   output buffers are settled; `lower_inst/exceptions.rs` calls the raw writer.
//!
//! Key details:
//! - php sends a fatal through the same display_errors decision as a warning: `1` writes it to the
//!   output layer (stdout, or the `--web` response body), `stderr` writes it to fd 2, `0` prints
//!   nothing. `_rt_display_errors` already holds that mode (compile-time `--ini`, runtime `ini_set`).
//! - `_rt_fatal_route` is the per-report translation read by `__rt_stdout_write`: 0 normal output
//!   path, 1 discard, 2 raw stderr, 3 raw stderr whose first write still carries the
//!   stdout-form leading newline (php-src's stderr form starts at `Fatal error:`). The report writers keep calling `__rt_stdout_write`, so this
//!   file never changes how a report's text or location is produced.
//! - Both helpers are leaves that clobber only caller-saved scratch registers (`x9`-`x11`,
//!   `r10`/`r11`), so they can run before the reports have built any frame.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::abi;

/// Emits `__rt_fatal_route_enable` and `__rt_fatal_raw_write` for the target architecture.
///
/// `__rt_fatal_route_enable` translates `_rt_display_errors` into `_rt_fatal_route`
/// (0 -> discard, 2 -> stderr with the leading newline still pending (route 3), anything else ->
/// the normal output layer).
/// `__rt_fatal_raw_write` writes `x1`/`rsi` (pointer) and `x2`/`rdx` (length) to the stream
/// the same mode selects, or nothing when display_errors is off. On stderr it drops the leading
/// newline of a report, as route 3 does for the reports written in parts.
pub fn emit_fatal_route(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
        return;
    }
    emitter.blank();
    emitter.comment("--- runtime: fatal_route (display_errors routing for fatals) ---");
    emitter.label_global("__rt_fatal_route_enable");
    abi::emit_load_symbol_to_reg(emitter, "x10", "_rt_display_errors", 0);
    emitter.instruction("mov x9, #0");                                          // route 0 = ordinary output layer (display_errors=1)
    emitter.instruction("cmp x10, #2");                                         // does php send the fatal to stderr?
    emitter.instruction("b.ne 1f");                                             // other modes are decided below
    emitter.instruction("mov x9, #3");                                          // route 3 = raw stderr write, first byte newline dropped
    emitter.instruction("b 2f");                                                // publish the stderr route
    emitter.label("1");
    emitter.instruction("cbnz x10, 2f");                                        // display_errors=1 keeps the ordinary route
    emitter.instruction("mov x9, #1");                                          // route 1 = discard: display_errors=0 prints nothing
    emitter.label("2");
    abi::emit_store_reg_to_symbol(emitter, "x9", "_rt_fatal_route", 0);         // publish the route __rt_stdout_write consults
    emitter.instruction("ret");                                                 // return to the report entry

    emitter.label_global("__rt_fatal_raw_write");
    abi::emit_load_symbol_to_reg(emitter, "x10", "_rt_display_errors", 0);
    emitter.instruction("cbz x10, 3f");                                         // display_errors=0 prints nothing
    emitter.instruction("mov x0, #1");                                          // fd = stdout for display_errors=1
    emitter.instruction("cmp x10, #2");                                         // does php send the fatal to stderr?
    emitter.instruction("b.ne 4f");                                             // keep stdout for the other modes
    emitter.instruction("mov x0, #2");                                          // fd = stderr for display_errors=stderr
    emitter.instruction("cmp x2, #2");                                          // can the text start with a report prefix?
    emitter.instruction("b.lo 4f");                                             // a lone newline ends a report: write it unchanged
    emitter.instruction("ldrh w10, [x1]");                                      // read the first two bytes
    emitter.instruction("mov w11, #0x460a");                                    // the bytes of "\nF", the stdout form of a report
    emitter.instruction("cmp w10, w11");                                        // does the report still carry the stdout-form newline?
    emitter.instruction("b.ne 4f");                                             // any other text is written unchanged
    emitter.instruction("add x1, x1, #1");                                      // php starts the stderr form at `Fatal error:`
    emitter.instruction("sub x2, x2, #1");                                      // one byte less to write
    emitter.label("4");
    emitter.syscall(4);
    emitter.label("3");
    emitter.instruction("ret");                                                 // return to the caller, which exits next
}

/// Emits the x86_64 variants of the fatal routing helpers.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fatal_route (display_errors routing for fatals) ---");
    emitter.label_global("__rt_fatal_route_enable");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_display_errors", 0);
    emitter.instruction("xor r11d, r11d");                                      // route 0 = ordinary output layer (display_errors=1)
    emitter.instruction("cmp r10, 2");                                          // does php send the fatal to stderr?
    emitter.instruction("jne 1f");                                              // other modes are decided below
    emitter.instruction("mov r11d, 3");                                         // route 3 = raw stderr write, first byte newline dropped
    emitter.instruction("jmp 2f");                                              // publish the stderr route
    emitter.label("1");
    emitter.instruction("test r10, r10");                                       // display_errors=0 prints nothing
    emitter.instruction("jnz 2f");                                              // display_errors=1 keeps the ordinary route
    emitter.instruction("mov r11d, 1");                                         // route 1 = discard
    emitter.label("2");
    abi::emit_store_reg_to_symbol(emitter, "r11", "_rt_fatal_route", 0);        // publish the route __rt_stdout_write consults
    emitter.instruction("ret");                                                 // return to the report entry

    emitter.label_global("__rt_fatal_raw_write");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_display_errors", 0);
    emitter.instruction("test r10, r10");                                       // display_errors=0 prints nothing
    emitter.instruction("jz 3f");                                               // skip the write
    emitter.instruction("mov edi, 1");                                          // fd = stdout for display_errors=1
    emitter.instruction("cmp r10, 2");                                          // does php send the fatal to stderr?
    emitter.instruction("jne 4f");                                              // keep stdout for the other modes
    emitter.instruction("mov edi, 2");                                          // fd = stderr for display_errors=stderr
    emitter.instruction("cmp rdx, 2");                                          // can the text start with a report prefix?
    emitter.instruction("jb 4f");                                               // a lone newline ends a report: write it unchanged
    emitter.instruction("cmp WORD PTR [rsi], 0x460a");                          // does the report still carry the stdout-form newline, "\nF"?
    emitter.instruction("jne 4f");                                              // any other text is written unchanged
    emitter.instruction("add rsi, 1");                                          // php starts the stderr form at `Fatal error:`
    emitter.instruction("sub rdx, 1");                                          // one byte less to write
    emitter.label("4");
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
    emitter.instruction("syscall");                                             // write rsi/rdx to the selected stream
    emitter.label("3");
    emitter.instruction("ret");                                                 // return to the caller, which exits next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Verifies both helpers are exported on every supported target and the switch reads the live mode.
    #[test]
    fn exports_both_helpers_on_every_target() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(Target::new(platform, arch));
            emit_fatal_route(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_fatal_route_enable:"), "{platform:?}/{arch:?}");
            assert!(asm.contains("__rt_fatal_raw_write:"), "{platform:?}/{arch:?}");
            assert!(asm.contains("_rt_display_errors"), "{platform:?}/{arch:?}");
            assert!(asm.contains("_rt_fatal_route"), "{platform:?}/{arch:?}");
        }
    }
}
