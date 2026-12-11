//! Purpose:
//! Emits the `__rt_strpbrk_pos` runtime helper: the offset of the first byte of a string
//! that belongs to a character set.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - The ABI matches `__rt_strpos`, so the `strstr()` lowering reuses its substring
//!   reconstruction: `x1`/`x2` = subject and `x3`/`x4` = character set on AArch64, the SysV
//!   string pairs on x86_64, and the offset or -1 in the integer result register.
//! - A 256-bit bitmap on the stack marks the set, which keeps the scan binary-safe (NUL and
//!   high bytes are ordinary members) and linear in both input lengths.
//! - The empty character set is PHP's `ValueError`; the caller raises it before the call.
//! - The helper is a leaf: it calls nothing and touches only caller-saved registers.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_strpbrk_pos`, returning the first matching byte offset or -1.
pub fn emit_strpbrk(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: strpbrk position ---");
    emitter.label_global("__rt_strpbrk_pos");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 body of `__rt_strpbrk_pos`.
///
/// Scratch roles: `x5` = loop index, `w9` = current byte, `x10` = bitmap byte address and
/// value, `w11` = bit index, `w12` = single-bit mask.
fn emit_aarch64(e: &mut Emitter) {
    // -- build the 256-bit membership bitmap of the character set --
    e.instruction("sub sp, sp, #32");                                           // one bit per possible byte
    e.instruction("stp xzr, xzr, [sp]");                                        // clear the first half of the set
    e.instruction("stp xzr, xzr, [sp, #16]");                                   // clear the second half of the set
    e.instruction("mov x5, #0");                                                // character-set index
    e.label("__rt_strpbrk_set_aarch64");
    e.instruction("cmp x5, x4");                                                // have all set bytes been marked?
    e.instruction("b.hs __rt_strpbrk_scan_start_aarch64");                      // the bitmap is complete, start scanning
    e.instruction("ldrb w9, [x3, x5]");                                         // read one unsigned character byte
    e.instruction("lsr x10, x9, #3");                                           // select bitmap byte
    e.instruction("add x10, sp, x10");                                          // address selected bitmap byte
    e.instruction("and w11, w9, #7");                                           // select bit within it
    e.instruction("mov w12, #1");                                               // start a single-bit mask
    e.instruction("lsl w12, w12, w11");                                         // shift to the selected bit
    e.instruction("ldrb w11, [x10]");                                           // read the existing bitmap byte
    e.instruction("orr w11, w11, w12");                                         // include this character
    e.instruction("strb w11, [x10]");                                           // save the marked bitmap byte
    e.instruction("add x5, x5, #1");                                            // next character
    e.instruction("b __rt_strpbrk_set_aarch64");                                // mark the next set byte

    // -- scan the subject for the first member of the set --
    e.label("__rt_strpbrk_scan_start_aarch64");
    e.instruction("mov x5, #0");                                                // haystack index
    e.label("__rt_strpbrk_scan_aarch64");
    e.instruction("cmp x5, x2");                                                // end of haystack?
    e.instruction("b.hs __rt_strpbrk_miss_aarch64");                            // every byte was inspected without a match
    e.instruction("ldrb w9, [x1, x5]");                                         // read one unsigned haystack byte
    e.instruction("lsr x10, x9, #3");                                           // select bitmap byte
    e.instruction("add x10, sp, x10");                                          // address selected bitmap byte
    e.instruction("and w11, w9, #7");                                           // select bit within it
    e.instruction("ldrb w10, [x10]");                                           // read the bitmap byte
    e.instruction("lsr w10, w10, w11");                                         // move selected bit to low position
    e.instruction("tbnz w10, #0, __rt_strpbrk_hit_aarch64");                    // a set bit means this byte is in the set
    e.instruction("add x5, x5, #1");                                            // next haystack byte
    e.instruction("b __rt_strpbrk_scan_aarch64");                               // inspect the next haystack byte
    e.label("__rt_strpbrk_hit_aarch64");
    e.instruction("mov x0, x5");                                                // return first matching offset
    e.instruction("add sp, sp, #32");                                           // release bitmap
    e.instruction("ret");                                                       // return the matching offset
    e.label("__rt_strpbrk_miss_aarch64");
    e.instruction("mov x0, #-1");                                               // no matching byte
    e.instruction("add sp, sp, #32");                                           // release bitmap
    e.instruction("ret");                                                       // return the not-found sentinel
}

/// Emits the x86_64 SysV body of `__rt_strpbrk_pos`.
///
/// Scratch roles: `r8` = loop index, `r10` = current byte, used as the bit offset into the
/// bitmap at `[rsp]`.
fn emit_x86_64(e: &mut Emitter) {
    // -- build the 256-bit membership bitmap of the character set --
    e.instruction("sub rsp, 32");                                               // one bit per possible byte
    for offset in [0, 8, 16, 24] {
        e.instruction(&format!("mov qword ptr [rsp + {}], 0", offset));         // clear bitmap
    }
    e.instruction("xor r8d, r8d");                                              // character-set index
    e.label("__rt_strpbrk_set_x86_64");
    e.instruction("cmp r8, rcx");                                               // have all set bytes been marked?
    e.instruction("jae __rt_strpbrk_scan_start_x86_64");                        // the bitmap is complete, start scanning
    e.instruction("movzx r10d, byte ptr [rdx + r8]");                           // unsigned character byte
    e.instruction("bts qword ptr [rsp], r10");                                  // mark its bit in the 256-bit map
    e.instruction("inc r8");                                                    // next character
    e.instruction("jmp __rt_strpbrk_set_x86_64");                               // mark the next set byte

    // -- scan the subject for the first member of the set --
    e.label("__rt_strpbrk_scan_start_x86_64");
    e.instruction("xor r8d, r8d");                                              // haystack index
    e.label("__rt_strpbrk_scan_x86_64");
    e.instruction("cmp r8, rsi");                                               // end of haystack?
    e.instruction("jae __rt_strpbrk_miss_x86_64");                              // every byte was inspected without a match
    e.instruction("movzx r10d, byte ptr [rdi + r8]");                           // unsigned haystack byte
    e.instruction("bt qword ptr [rsp], r10");                                   // is the corresponding bit marked?
    e.instruction("jc __rt_strpbrk_hit_x86_64");                                // a set bit means this byte is in the set
    e.instruction("inc r8");                                                    // next haystack byte
    e.instruction("jmp __rt_strpbrk_scan_x86_64");                              // inspect the next haystack byte
    e.label("__rt_strpbrk_hit_x86_64");
    e.instruction("mov rax, r8");                                               // return first matching offset
    e.instruction("add rsp, 32");                                               // release bitmap
    e.instruction("ret");                                                       // return the matching offset
    e.label("__rt_strpbrk_miss_x86_64");
    e.instruction("mov rax, -1");                                               // no matching byte
    e.instruction("add rsp, 32");                                               // release bitmap
    e.instruction("ret");                                                       // return the not-found sentinel
}
