//! Purpose:
//! Emits `__rt_diag_url_fragment`, the warning fragment that names a stream URL as php-src's
//! `php_strip_url_passwd()` shows it: the bytes between the first `://` and the first `@`
//! after it become up to three dots, so `http://user:secret@host/x` reads
//! `http://...@host/x`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::io::include_open` (the include-style open's
//!   `fn(PATH): Failed to open stream` warning).
//! - `crate::codegen_support::runtime::io::include_read` and the `DiagPart::Url` parts of the
//!   stream layer's diagnostics (`stream_url_contents`, `stream_php_filter`).
//! - The highlight family's `Failed opening '...' for highlighting` warning.
//!
//! Key details:
//! - The calling convention is `__rt_diag_warning_fragment`'s: the bytes in the warning
//!   registers (AArch64 `x1`/`x2`, x86_64 `rdi`/`rsi`), and every register preserved, since
//!   producers keep values in volatile registers across their fragments. The routine saves
//!   the scratch registers it uses and only calls that fragment entry, which preserves the rest.
//! - php strips the URL wherever `php_stream_display_wrapper_errors()` names the path and in
//!   the "Failed opening" messages of `include` and of the highlight functions. It scans the
//!   whole string after `://`, so an `@` in the path counts too, and keeps the URL unchanged
//!   when no `://` or no later `@` is found. A user part shorter than three bytes becomes as
//!   many dots as it has bytes.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::{abi, emit::Emitter};

/// The routine's symbol.
pub(crate) const URL_FRAGMENT: &str = "__rt_diag_url_fragment";

/// The dots that replace the user part.
const DOTS: &str = "_rt_url_dots";

/// Returns the assembly of the dots text.
pub(crate) fn emit_url_password_data(out: &mut String) {
    out.push_str(&format!(".globl {DOTS}\n{DOTS}:\n    .ascii \"...\"\n"));
}

/// Emits `__rt_diag_url_fragment` for the target's architecture.
pub(crate) fn emit_url_password(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: diag_url_fragment ---");
    emitter.label_global(URL_FRAGMENT);
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// The AArch64 body: `x1`/`x2` hold the URL; `x9`-`x12` are saved scratch.
fn emit_aarch64(e: &mut Emitter) {
    e.instruction("sub sp, sp, #80");                                           // reserve the saved registers, the input and the bounds
    e.instruction("stp x29, x30, [sp, #64]");                                   // keep the caller's frame pointer and return address
    e.instruction("add x29, sp, #64");                                          // establish the frame pointer
    e.instruction("stp x9, x10, [sp, #0]");                                     // preserve the scratch registers this routine uses
    e.instruction("stp x11, x12, [sp, #16]");                                   // preserve the other two scratch registers
    e.instruction("stp x1, x2, [sp, #32]");                                     // keep the URL pointer and length for every part
    // -- find the first "://" --
    e.instruction("mov x9, #0");                                                // start the scheme search at the first byte
    e.label("__rt_url_frag_scheme");
    e.instruction("add x10, x9, #3");                                           // the end of a "://" at this position
    e.instruction("cmp x10, x2");                                               // does it fit in the URL?
    e.instruction("b.hi __rt_url_frag_whole");                                  // no "://": the URL is shown as it is
    e.instruction("ldrb w11, [x1, x9]");                                        // the byte at this position
    e.instruction("cmp w11, #58");                                              // is it ':'?
    e.instruction("b.ne __rt_url_frag_next");                                   // no: try the next position
    e.instruction("add x10, x9, #1");                                           // the position after the ':'
    e.instruction("ldrb w11, [x1, x10]");                                       // the byte after the ':'
    e.instruction("cmp w11, #47");                                              // is it '/'?
    e.instruction("b.ne __rt_url_frag_next");                                   // no: try the next position
    e.instruction("add x10, x9, #2");                                           // the position two bytes past the ':'
    e.instruction("ldrb w11, [x1, x10]");                                       // the second byte after the ':'
    e.instruction("cmp w11, #47");                                              // is it '/' too?
    e.instruction("b.eq __rt_url_frag_found");                                  // "://" found
    e.label("__rt_url_frag_next");
    e.instruction("add x9, x9, #1");                                            // advance the scheme search
    e.instruction("b __rt_url_frag_scheme");                                    // and test the next position
    // -- find the first '@' after it --
    e.label("__rt_url_frag_found");
    e.instruction("add x9, x9, #3");                                            // the user part starts after "://"
    e.instruction("mov x10, x9");                                               // search for '@' from there
    e.label("__rt_url_frag_at");
    e.instruction("cmp x10, x2");                                               // past the end?
    e.instruction("b.hs __rt_url_frag_whole");                                  // no '@': the URL is shown as it is
    e.instruction("ldrb w11, [x1, x10]");                                       // the byte at the search position
    e.instruction("cmp w11, #64");                                              // is it '@'?
    e.instruction("b.eq __rt_url_frag_strip");                                  // the user part ends here
    e.instruction("add x10, x10, #1");                                          // advance the '@' search
    e.instruction("b __rt_url_frag_at");                                        // and test the next byte
    // -- the scheme and "://", up to three dots, then the '@' and the rest --
    e.label("__rt_url_frag_strip");
    e.instruction("stp x9, x10, [sp, #48]");                                    // keep the user part's start and the '@' position
    e.instruction("mov x2, x9");                                                // the scheme and "://" are shown as they are
    e.instruction("bl __rt_diag_warning_fragment");                             // send them
    e.instruction("ldp x9, x10, [sp, #48]");                                    // reload the user part's bounds
    e.instruction("sub x2, x10, x9");                                           // the user part's length
    e.instruction("mov x11, #3");                                               // php writes at most three dots
    e.instruction("cmp x2, x11");                                               // is the user part shorter than that?
    e.instruction("csel x2, x2, x11, lo");                                      // one dot per byte, three at most
    e.instruction("cbz x2, __rt_url_frag_rest");                                // an empty user part has no dots
    abi::emit_symbol_address(e, "x1", DOTS);
    e.instruction("bl __rt_diag_warning_fragment");                             // send the dots
    e.label("__rt_url_frag_rest");
    e.instruction("ldp x1, x2, [sp, #32]");                                     // reload the URL
    e.instruction("ldr x10, [sp, #56]");                                        // reload the '@' position
    e.instruction("add x1, x1, x10");                                           // the rest starts at the '@'
    e.instruction("sub x2, x2, x10");                                           // and runs to the end of the URL
    e.instruction("bl __rt_diag_warning_fragment");                             // send the rest
    e.instruction("b __rt_url_frag_done");                                      // restore and return
    e.label("__rt_url_frag_whole");
    e.instruction("ldp x1, x2, [sp, #32]");                                     // reload the URL
    e.instruction("bl __rt_diag_warning_fragment");                             // send it unchanged
    e.label("__rt_url_frag_done");
    e.instruction("ldp x1, x2, [sp, #32]");                                     // give the caller its input registers back
    e.instruction("ldp x11, x12, [sp, #16]");                                   // restore the scratch registers
    e.instruction("ldp x9, x10, [sp, #0]");                                     // restore the other scratch registers
    e.instruction("ldp x29, x30, [sp, #64]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #80");                                           // release the frame
    e.instruction("ret");                                                       // return to the producer
}

/// The x86_64 body: `rdi`/`rsi` hold the URL; `r8`-`r11` are saved scratch.
fn emit_x86_64(e: &mut Emitter) {
    e.instruction("push rbp");                                                  // keep the caller's frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the frame pointer
    e.instruction("sub rsp, 64");                                               // the saved registers, the input and the bounds, 16-aligned
    e.instruction("mov QWORD PTR [rbp - 8], r8");                               // preserve the scratch registers this routine uses
    e.instruction("mov QWORD PTR [rbp - 16], r9");                              // preserve the second scratch register
    e.instruction("mov QWORD PTR [rbp - 24], r10");                             // preserve the third scratch register
    e.instruction("mov QWORD PTR [rbp - 32], r11");                             // preserve the fourth scratch register
    e.instruction("mov QWORD PTR [rbp - 40], rdi");                             // keep the URL pointer for every part
    e.instruction("mov QWORD PTR [rbp - 48], rsi");                             // keep the URL length for every part
    // -- find the first "://" --
    e.instruction("xor r8d, r8d");                                              // start the scheme search at the first byte
    e.label("__rt_url_frag_scheme");
    e.instruction("lea r9, [r8 + 3]");                                          // the end of a "://" at this position
    e.instruction("cmp r9, rsi");                                               // does it fit in the URL?
    e.instruction("ja __rt_url_frag_whole");                                    // no "://": the URL is shown as it is
    e.instruction("cmp BYTE PTR [rdi + r8], 58");                               // is the byte at this position ':'?
    e.instruction("jne __rt_url_frag_next");                                    // no: try the next position
    e.instruction("cmp BYTE PTR [rdi + r8 + 1], 47");                           // is the byte after it '/'?
    e.instruction("jne __rt_url_frag_next");                                    // no: try the next position
    e.instruction("cmp BYTE PTR [rdi + r8 + 2], 47");                           // and the one after that '/' too?
    e.instruction("je __rt_url_frag_found");                                    // "://" found
    e.label("__rt_url_frag_next");
    e.instruction("inc r8");                                                    // advance the scheme search
    e.instruction("jmp __rt_url_frag_scheme");                                  // and test the next position
    // -- find the first '@' after it --
    e.label("__rt_url_frag_found");
    e.instruction("add r8, 3");                                                 // the user part starts after "://"
    e.instruction("mov r9, r8");                                                // search for '@' from there
    e.label("__rt_url_frag_at");
    e.instruction("cmp r9, rsi");                                               // past the end?
    e.instruction("jae __rt_url_frag_whole");                                   // no '@': the URL is shown as it is
    e.instruction("cmp BYTE PTR [rdi + r9], 64");                               // is the byte at the search position '@'?
    e.instruction("je __rt_url_frag_strip");                                    // the user part ends here
    e.instruction("inc r9");                                                    // advance the '@' search
    e.instruction("jmp __rt_url_frag_at");                                      // and test the next byte
    // -- the scheme and "://", up to three dots, then the '@' and the rest --
    e.label("__rt_url_frag_strip");
    e.instruction("mov QWORD PTR [rbp - 56], r8");                              // keep the user part's start
    e.instruction("mov QWORD PTR [rbp - 64], r9");                              // keep the '@' position
    e.instruction("mov rsi, r8");                                               // the scheme and "://" are shown as they are
    e.instruction("call __rt_diag_warning_fragment");                           // send them
    e.instruction("mov rsi, QWORD PTR [rbp - 64]");                             // reload the '@' position
    e.instruction("sub rsi, QWORD PTR [rbp - 56]");                             // the user part's length
    e.instruction("mov r10, 3");                                                // php writes at most three dots
    e.instruction("cmp rsi, r10");                                              // is the user part shorter than that?
    e.instruction("cmovae rsi, r10");                                           // one dot per byte, three at most
    e.instruction("test rsi, rsi");                                             // is the user part empty?
    e.instruction("jz __rt_url_frag_rest");                                     // an empty user part has no dots
    abi::emit_symbol_address(e, "rdi", DOTS);
    e.instruction("call __rt_diag_warning_fragment");                           // send the dots
    e.label("__rt_url_frag_rest");
    e.instruction("mov r9, QWORD PTR [rbp - 64]");                              // reload the '@' position
    e.instruction("mov rdi, QWORD PTR [rbp - 40]");                             // reload the URL pointer
    e.instruction("add rdi, r9");                                               // the rest starts at the '@'
    e.instruction("mov rsi, QWORD PTR [rbp - 48]");                             // reload the URL length
    e.instruction("sub rsi, r9");                                               // the rest runs to the end of the URL
    e.instruction("call __rt_diag_warning_fragment");                           // send the rest
    e.instruction("jmp __rt_url_frag_done");                                    // restore and return
    e.label("__rt_url_frag_whole");
    e.instruction("mov rdi, QWORD PTR [rbp - 40]");                             // reload the URL pointer
    e.instruction("mov rsi, QWORD PTR [rbp - 48]");                             // reload the URL length
    e.instruction("call __rt_diag_warning_fragment");                           // send it unchanged
    e.label("__rt_url_frag_done");
    e.instruction("mov rdi, QWORD PTR [rbp - 40]");                             // give the caller its input pointer back
    e.instruction("mov rsi, QWORD PTR [rbp - 48]");                             // and its input length
    e.instruction("mov r11, QWORD PTR [rbp - 32]");                             // restore the fourth scratch register
    e.instruction("mov r10, QWORD PTR [rbp - 24]");                             // restore the third scratch register
    e.instruction("mov r9, QWORD PTR [rbp - 16]");                              // restore the second scratch register
    e.instruction("mov r8, QWORD PTR [rbp - 8]");                               // restore the first scratch register
    e.instruction("leave");                                                     // release the frame
    e.instruction("ret");                                                       // return to the producer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target emits the routine with its symbol, a call of the fragment entry,
    /// and the dots text.
    #[test]
    fn url_fragment_is_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_url_password(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains(&format!("{URL_FRAGMENT}:")), "{name}");
            assert!(assembly.contains("__rt_diag_warning_fragment"), "{name}");
        }
        let mut data = String::new();
        emit_url_password_data(&mut data);
        assert!(data.contains("_rt_url_dots:") && data.contains("\"...\""));
    }
}
