//! Purpose:
//! Emits the `__rt_soundex` runtime helper for the PHP `soundex` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - Unary string-helper ABI: the source arrives in `x1`/`x2` (AArch64) or `rax`/`rdx`
//!   (x86_64) and the four-byte key leaves in the same pair.
//! - The algorithm is php-src's: only ASCII letters take part, the first one is kept in
//!   upper case, every later letter contributes its digit from `_soundex_codes` unless it
//!   repeats the previous letter's digit, digit `0` (vowels, H, W, Y) resets the previous
//!   digit without output, and the key is padded with `0` to four bytes. A string without
//!   letters therefore yields `0000`.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// The soundex digit of each letter `A`..`Z`, as emitted in the `_soundex_codes` data table.
pub const SOUNDEX_CODES: &str = "01230120022455012623010202";

/// Emits `__rt_soundex` for the active target.
pub fn emit_soundex(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_soundex_linux_x86_64(emitter);
        return;
    }
    emit_soundex_aarch64(emitter);
}

/// Emits the AArch64 `__rt_soundex` helper.
///
/// Registers: `x1` = source cursor, `x11` = source end, `x10` = result start, `x12` = bytes
/// written, `w13` = previous digit, `x14` = digit table, `w15`/`w16`/`w17` = byte scratch.
fn emit_soundex_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: soundex ---");
    e.label_global("__rt_soundex");

    e.instruction("sub sp, sp, #32");                                           // allocate spill space for the borrowed source string
    e.instruction("stp x29, x30, [sp, #16]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #16");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the source across the reservation
    e.instruction("mov x0, #4");                                                // a soundex key is always four bytes
    e.instruction("bl __rt_concat_reserve");                                    // reserve scratch or heap storage for the result
    e.instruction("mov x10, x0");                                               // result start
    e.instruction("ldp x1, x2, [sp]");                                          // reload the source
    e.instruction("add x11, x1, x2");                                           // source end
    e.instruction("mov x12, #0");                                               // no key byte written yet
    e.instruction("mov w13, #0");                                               // no previous digit yet
    abi::emit_symbol_address(e, "x14", "_soundex_codes");                       // per-letter digit table

    e.label("__rt_soundex_loop");
    e.instruction("cmp x1, x11");                                               // was every source byte inspected?
    e.instruction("b.hs __rt_soundex_pad");                                     // pad what was collected
    e.instruction("cmp x12, #4");                                               // is the key complete?
    e.instruction("b.hs __rt_soundex_pad");                                     // stop reading
    e.instruction("ldrb w15, [x1], #1");                                        // load the next byte and consume it
    e.instruction("orr w16, w15, #0x20");                                       // fold ASCII letters to lowercase
    e.instruction("sub w16, w16, #97");                                         // letter index, or out of range
    e.instruction("cmp w16, #25");                                              // is it an ASCII letter?
    e.instruction("b.hi __rt_soundex_loop");                                    // other bytes do not take part
    e.instruction("ldrb w17, [x14, x16]");                                      // the letter's digit
    e.instruction("cbnz x12, __rt_soundex_later");                              // only the first letter is kept as a letter
    e.instruction("add w16, w16, #65");                                         // upper-case form of the first letter
    e.instruction("strb w16, [x10]");                                           // it opens the key
    e.instruction("mov x12, #1");                                               // one key byte written
    e.instruction("mov w13, w17");                                              // remember its digit
    e.instruction("b __rt_soundex_loop");                                       // read the next byte
    e.label("__rt_soundex_later");
    e.instruction("cmp w17, w13");                                              // does it repeat the previous digit?
    e.instruction("b.eq __rt_soundex_loop");                                    // repeated digits are skipped
    e.instruction("mov w13, w17");                                              // remember the new digit
    e.instruction("cmp w17, #48");                                              // is it the separator digit zero?
    e.instruction("b.eq __rt_soundex_loop");                                    // separators reset without output
    e.instruction("strb w17, [x10, x12]");                                      // append the digit to the key
    e.instruction("add x12, x12, #1");                                          // count it
    e.instruction("b __rt_soundex_loop");                                       // read the next byte

    e.label("__rt_soundex_pad");
    e.instruction("mov w15, #48");                                              // the padding digit zero
    e.label("__rt_soundex_pad_loop");
    e.instruction("cmp x12, #4");                                               // is the key complete?
    e.instruction("b.hs __rt_soundex_done");                                    // publish it
    e.instruction("strb w15, [x10, x12]");                                      // append one padding digit
    e.instruction("add x12, x12, #1");                                          // count it
    e.instruction("b __rt_soundex_pad_loop");                                   // keep padding

    e.label("__rt_soundex_done");
    e.instruction("mov x1, x10");                                               // result pointer
    e.instruction("mov x2, #4");                                                // result length
    e.instruction("bl __rt_concat_publish");                                    // advance the scratch offset for a scratch-backed result
    e.instruction("ldp x29, x30, [sp, #16]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #32");                                           // release the helper frame
    e.instruction("ret");                                                       // return the key
}

/// Emits the x86_64 SysV `__rt_soundex` helper.
///
/// Registers: `rsi` = source cursor, `rdi` = source end, `r9` = result start, `rcx` = bytes
/// written, `r8d` = previous digit, `r11` = digit table, `eax`/`edx` = byte scratch.
fn emit_soundex_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: soundex ---");
    e.label_global("__rt_soundex");

    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 16");                                               // reserve aligned spill slots
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // save the source pointer across the reservation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // save the source length across the reservation
    e.instruction("mov eax, 4");                                                // a soundex key is always four bytes
    e.instruction("call __rt_concat_reserve");                                  // reserve scratch or heap storage for the result
    e.instruction("mov r9, rax");                                               // result start
    e.instruction("mov rsi, QWORD PTR [rbp - 8]");                              // source cursor
    e.instruction("mov rdi, QWORD PTR [rbp - 16]");                             // source length
    e.instruction("add rdi, rsi");                                              // source end
    e.instruction("xor ecx, ecx");                                              // no key byte written yet
    e.instruction("xor r8d, r8d");                                              // no previous digit yet
    abi::emit_symbol_address(e, "r11", "_soundex_codes");                       // per-letter digit table

    e.label("__rt_soundex_loop_linux_x86_64");
    e.instruction("cmp rsi, rdi");                                              // was every source byte inspected?
    e.instruction("jae __rt_soundex_pad_linux_x86_64");                         // pad what was collected
    e.instruction("cmp rcx, 4");                                                // is the key complete?
    e.instruction("jae __rt_soundex_pad_linux_x86_64");                         // stop reading
    e.instruction("movzx eax, BYTE PTR [rsi]");                                 // load the next byte
    e.instruction("add rsi, 1");                                                // consume it
    e.instruction("or eax, 0x20");                                              // fold ASCII letters to lowercase
    e.instruction("sub eax, 97");                                               // letter index, or out of range
    e.instruction("cmp eax, 25");                                               // is it an ASCII letter?
    e.instruction("ja __rt_soundex_loop_linux_x86_64");                         // other bytes do not take part
    e.instruction("movzx edx, BYTE PTR [r11 + rax]");                           // the letter's digit
    e.instruction("test rcx, rcx");                                             // was a letter already kept?
    e.instruction("jnz __rt_soundex_later_linux_x86_64");                       // only the first letter is kept as a letter
    e.instruction("add eax, 65");                                               // upper-case form of the first letter
    e.instruction("mov BYTE PTR [r9], al");                                     // it opens the key
    e.instruction("mov ecx, 1");                                                // one key byte written
    e.instruction("mov r8d, edx");                                              // remember its digit
    e.instruction("jmp __rt_soundex_loop_linux_x86_64");                        // read the next byte
    e.label("__rt_soundex_later_linux_x86_64");
    e.instruction("cmp edx, r8d");                                              // does it repeat the previous digit?
    e.instruction("je __rt_soundex_loop_linux_x86_64");                         // repeated digits are skipped
    e.instruction("mov r8d, edx");                                              // remember the new digit
    e.instruction("cmp edx, 48");                                               // is it the separator digit zero?
    e.instruction("je __rt_soundex_loop_linux_x86_64");                         // separators reset without output
    e.instruction("mov BYTE PTR [r9 + rcx], dl");                               // append the digit to the key
    e.instruction("add rcx, 1");                                                // count it
    e.instruction("jmp __rt_soundex_loop_linux_x86_64");                        // read the next byte

    e.label("__rt_soundex_pad_linux_x86_64");
    e.instruction("cmp rcx, 4");                                                // is the key complete?
    e.instruction("jae __rt_soundex_done_linux_x86_64");                        // publish it
    e.instruction("mov BYTE PTR [r9 + rcx], 48");                               // append one padding digit zero
    e.instruction("add rcx, 1");                                                // count it
    e.instruction("jmp __rt_soundex_pad_linux_x86_64");                         // keep padding

    e.label("__rt_soundex_done_linux_x86_64");
    e.instruction("mov rax, r9");                                               // result pointer
    e.instruction("mov edx, 4");                                                // result length
    e.instruction("call __rt_concat_publish");                                  // advance the scratch offset for a scratch-backed result
    e.instruction("add rsp, 16");                                               // release the spill slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return the key
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets read the digit table and pad the key.
    #[test]
    fn soundex_is_emitted_on_all_targets() {
        assert_eq!(SOUNDEX_CODES.len(), 26);
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_soundex(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("_soundex_codes"), "{name}: {assembly}");
            assert!(assembly.contains("__rt_soundex_pad"), "{name}: {assembly}");
        }
    }
}
