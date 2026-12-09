//! Purpose:
//! Emits the `__rt_strspn` runtime helper shared by PHP `strspn()` and `strcspn()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - AArch64 ABI: `x1`/`x2` = subject, `x3`/`x4` = character list, `x5` = `$offset`,
//!   `x6` = `$length` (`i64::MAX` for an omitted or null length), `x7` = 0 for `strspn`
//!   and 1 for `strcspn`; the segment length is returned in `x0`.
//! - x86_64 ABI: `rdi`/`rsi` = subject, `rdx`/`rcx` = character list, `r8` = `$offset`,
//!   `r9` = `$length`, `r10` = the same mode flag; the result is returned in `rax`.
//! - The character list becomes a 256-bit membership bitmap in the helper's own frame, so
//!   the scan costs one bit test per subject byte whatever the list length.
//! - The window follows php-src: a negative offset counts from the end and clamps to the
//!   start, an offset past the end clamps to the end, a negative length stops that many
//!   bytes before the end (never before the offset), and a long length clamps to the end.
//! - The helper is a leaf: it calls nothing and touches only caller-saved registers.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_strspn` helper for the active target.
pub fn emit_strspn(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_strspn_linux_x86_64(emitter);
        return;
    }
    emit_strspn_aarch64(emitter);
}

/// Emits the AArch64 `__rt_strspn` helper.
///
/// Scratch roles: `x8` = window end, `x9` = scan index, `x10` = current byte,
/// `x11`/`x12` = bitmap word index and bit index, `x13`/`x14` = bit mask and bitmap word.
fn emit_strspn_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: strspn / strcspn ---");
    e.label_global("__rt_strspn");

    // -- build the membership bitmap --
    e.instruction("sub sp, sp, #32");                                           // reserve the 256-bit membership bitmap
    e.instruction("stp xzr, xzr, [sp]");                                        // clear bitmap words 0 and 1
    e.instruction("stp xzr, xzr, [sp, #16]");                                   // clear bitmap words 2 and 3
    e.instruction("mov x9, #0");                                                // start at the first character-list byte
    e.label("__rt_strspn_mask_loop");
    e.instruction("cmp x9, x4");                                                // has every character-list byte been recorded?
    e.instruction("b.hs __rt_strspn_mask_done");                                // the bitmap is complete
    e.instruction("ldrb w10, [x3, x9]");                                        // load the next character-list byte
    e.instruction("lsr w11, w10, #6");                                          // select the bitmap word holding this byte
    e.instruction("and w12, w10, #63");                                         // select the bit inside that word
    e.instruction("mov x13, #1");                                               // seed a single-bit mask
    e.instruction("lsl x13, x13, x12");                                         // move the bit to the byte's position
    e.instruction("ldr x14, [sp, x11, lsl #3]");                                // load the bitmap word
    e.instruction("orr x14, x14, x13");                                         // mark the byte as a list member
    e.instruction("str x14, [sp, x11, lsl #3]");                                // store the updated bitmap word
    e.instruction("add x9, x9, #1");                                            // advance to the next character-list byte
    e.instruction("b __rt_strspn_mask_loop");                                   // keep recording list bytes
    e.label("__rt_strspn_mask_done");

    // -- normalize the offset --
    e.instruction("cmp x5, #0");                                                // is the offset counted from the end?
    e.instruction("b.ge __rt_strspn_offset_forward");                           // a non-negative offset counts from the start
    e.instruction("add x5, x5, x2");                                            // convert the negative offset into a byte index
    e.instruction("cmp x5, #0");                                                // did it reach before the subject start?
    e.instruction("csel x5, xzr, x5, lt");                                      // clamp an underflowing offset to the start
    e.instruction("b __rt_strspn_offset_done");                                 // the offset is inside the subject
    e.label("__rt_strspn_offset_forward");
    e.instruction("cmp x5, x2");                                                // is the offset past the subject end?
    e.instruction("csel x5, x2, x5, gt");                                       // clamp it to the subject length
    e.label("__rt_strspn_offset_done");

    // -- resolve the window end --
    e.instruction("mov x8, x2");                                                // default to scanning through the subject end
    e.instruction("cmp x6, #0");                                                // is the length counted back from the end?
    e.instruction("b.ge __rt_strspn_length_forward");                           // a non-negative length counts from the offset
    e.instruction("add x8, x2, x6");                                            // stop that many bytes before the subject end
    e.instruction("cmp x8, x5");                                                // would the window end before it starts?
    e.instruction("csel x8, x5, x8, lt");                                       // an inverted window is empty
    e.instruction("b __rt_strspn_length_done");                                 // the window end is resolved
    e.label("__rt_strspn_length_forward");
    e.instruction("sub x9, x2, x5");                                            // bytes available after the offset
    e.instruction("cmp x6, x9");                                                // does the length cover the whole tail?
    e.instruction("b.ge __rt_strspn_length_done");                              // keep the subject end as the window end
    e.instruction("add x8, x5, x6");                                            // stop after the requested byte count
    e.label("__rt_strspn_length_done");

    // -- count the leading segment --
    e.instruction("mov x0, #0");                                                // no byte has been accepted yet
    e.instruction("mov x9, x5");                                                // start scanning at the offset
    e.label("__rt_strspn_scan");
    e.instruction("cmp x9, x8");                                                // has the scan reached the window end?
    e.instruction("b.hs __rt_strspn_done");                                     // the whole window was accepted
    e.instruction("ldrb w10, [x1, x9]");                                        // load the next subject byte
    e.instruction("lsr w11, w10, #6");                                          // select the bitmap word for this byte
    e.instruction("and w12, w10, #63");                                         // select the bit inside that word
    e.instruction("ldr x14, [sp, x11, lsl #3]");                                // load the bitmap word
    e.instruction("lsr x14, x14, x12");                                         // move the membership bit to bit zero
    e.instruction("and x14, x14, #1");                                          // isolate the membership bit
    e.instruction("cmp x14, x7");                                               // strspn stops at a non-member, strcspn at a member
    e.instruction("b.eq __rt_strspn_done");                                     // the segment ends at this byte
    e.instruction("add x0, x0, #1");                                            // count the accepted byte
    e.instruction("add x9, x9, #1");                                            // advance to the next subject byte
    e.instruction("b __rt_strspn_scan");                                        // keep scanning the window
    e.label("__rt_strspn_done");
    e.instruction("add sp, sp, #32");                                           // release the membership bitmap
    e.instruction("ret");                                                       // return the segment length
}

/// Emits the x86_64 SysV `__rt_strspn` helper.
///
/// Scratch roles: `r11` = list index, then window end; `rcx` = current subject byte once
/// the list length is consumed; `rdx` = membership bit once the list pointer is consumed.
fn emit_strspn_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: strspn / strcspn ---");
    e.label_global("__rt_strspn");

    // -- build the membership bitmap --
    e.instruction("sub rsp, 32");                                               // reserve the 256-bit membership bitmap
    e.instruction("mov QWORD PTR [rsp], 0");                                    // clear bitmap word 0
    e.instruction("mov QWORD PTR [rsp + 8], 0");                                // clear bitmap word 1
    e.instruction("mov QWORD PTR [rsp + 16], 0");                               // clear bitmap word 2
    e.instruction("mov QWORD PTR [rsp + 24], 0");                               // clear bitmap word 3
    e.instruction("xor r11d, r11d");                                            // start at the first character-list byte
    e.label("__rt_strspn_mask_loop_linux_x86_64");
    e.instruction("cmp r11, rcx");                                              // has every character-list byte been recorded?
    e.instruction("jae __rt_strspn_mask_done_linux_x86_64");                    // the bitmap is complete
    e.instruction("movzx eax, BYTE PTR [rdx + r11]");                           // load the next character-list byte
    e.instruction("bts QWORD PTR [rsp], rax");                                  // mark the byte as a list member
    e.instruction("add r11, 1");                                                // advance to the next character-list byte
    e.instruction("jmp __rt_strspn_mask_loop_linux_x86_64");                    // keep recording list bytes
    e.label("__rt_strspn_mask_done_linux_x86_64");

    // -- normalize the offset --
    e.instruction("test r8, r8");                                               // is the offset counted from the end?
    e.instruction("jns __rt_strspn_offset_forward_linux_x86_64");               // a non-negative offset counts from the start
    e.instruction("add r8, rsi");                                               // convert the negative offset into a byte index
    e.instruction("jns __rt_strspn_offset_done_linux_x86_64");                  // the converted offset is inside the subject
    e.instruction("xor r8d, r8d");                                              // clamp an underflowing offset to the start
    e.instruction("jmp __rt_strspn_offset_done_linux_x86_64");                  // the offset is resolved
    e.label("__rt_strspn_offset_forward_linux_x86_64");
    e.instruction("cmp r8, rsi");                                               // is the offset past the subject end?
    e.instruction("cmovg r8, rsi");                                             // clamp it to the subject length
    e.label("__rt_strspn_offset_done_linux_x86_64");

    // -- resolve the window end --
    e.instruction("mov r11, rsi");                                              // default to scanning through the subject end
    e.instruction("test r9, r9");                                               // is the length counted back from the end?
    e.instruction("jns __rt_strspn_length_forward_linux_x86_64");               // a non-negative length counts from the offset
    e.instruction("lea r11, [rsi + r9]");                                       // stop that many bytes before the subject end
    e.instruction("cmp r11, r8");                                               // would the window end before it starts?
    e.instruction("cmovl r11, r8");                                             // an inverted window is empty
    e.instruction("jmp __rt_strspn_length_done_linux_x86_64");                  // the window end is resolved
    e.label("__rt_strspn_length_forward_linux_x86_64");
    e.instruction("mov rax, rsi");                                              // copy the subject length
    e.instruction("sub rax, r8");                                               // bytes available after the offset
    e.instruction("cmp r9, rax");                                               // does the length cover the whole tail?
    e.instruction("jge __rt_strspn_length_done_linux_x86_64");                  // keep the subject end as the window end
    e.instruction("lea r11, [r8 + r9]");                                        // stop after the requested byte count
    e.label("__rt_strspn_length_done_linux_x86_64");

    // -- count the leading segment --
    e.instruction("xor eax, eax");                                              // no byte has been accepted yet
    e.label("__rt_strspn_scan_linux_x86_64");
    e.instruction("cmp r8, r11");                                               // has the scan reached the window end?
    e.instruction("jae __rt_strspn_done_linux_x86_64");                         // the whole window was accepted
    e.instruction("movzx ecx, BYTE PTR [rdi + r8]");                            // load the next subject byte
    e.instruction("xor edx, edx");                                              // clear the membership flag
    e.instruction("bt QWORD PTR [rsp], rcx");                                   // test the byte's membership bit
    e.instruction("setc dl");                                                   // materialize the membership bit
    e.instruction("cmp rdx, r10");                                              // strspn stops at a non-member, strcspn at a member
    e.instruction("je __rt_strspn_done_linux_x86_64");                          // the segment ends at this byte
    e.instruction("add rax, 1");                                                // count the accepted byte
    e.instruction("add r8, 1");                                                 // advance to the next subject byte
    e.instruction("jmp __rt_strspn_scan_linux_x86_64");                         // keep scanning the window
    e.label("__rt_strspn_done_linux_x86_64");
    e.instruction("add rsp, 32");                                               // release the membership bitmap
    e.instruction("ret");                                                       // return the segment length
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit one leaf helper that builds the bitmap and calls nothing.
    #[test]
    fn strspn_emits_a_leaf_bitmap_scan_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_strspn(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("__rt_strspn"), "{name}: {assembly}");
            assert!(assembly.contains("__rt_strspn_mask_loop"), "{name}: {assembly}");
            assert!(!assembly.contains("memchr"), "{name}: {assembly}");
        }
    }
}
