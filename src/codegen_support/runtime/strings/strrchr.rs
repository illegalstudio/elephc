//! Purpose:
//! Emits the `__rt_strrchr_pos` runtime helper: the last offset of one byte in a string.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - The ABI matches `__rt_strpos`, so the `strstr()` lowering reuses its substring
//!   reconstruction: `x1`/`x2` = haystack and `x3`/`x4` = needle on AArch64, the SysV
//!   string pairs on x86_64, and the offset or -1 in the integer result register.
//! - php-src's `strrchr()` searches for the FIRST byte of the needle only, and an empty
//!   needle searches for a NUL byte.
//! - The helper is a leaf: it calls nothing and touches only caller-saved registers.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_strrchr_pos` helper for the active target.
pub fn emit_strrchr_pos(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_strrchr_pos_linux_x86_64(emitter);
        return;
    }
    emit_strrchr_pos_aarch64(emitter);
}

/// Emits the AArch64 `__rt_strrchr_pos` helper.
///
/// Scratch roles: `w9` = searched byte, `x0` = candidate offset, `w10` = haystack byte.
fn emit_strrchr_pos_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: strrchr_pos ---");
    e.label_global("__rt_strrchr_pos");
    e.instruction("mov w9, #0");                                                // an empty needle searches for a NUL byte
    e.instruction("cbz x4, __rt_strrchr_pos_scan_setup");                       // keep NUL when the needle is empty
    e.instruction("ldrb w9, [x3]");                                             // only the first needle byte is searched
    e.label("__rt_strrchr_pos_scan_setup");
    e.instruction("mov x0, x2");                                                // start one past the last haystack byte
    e.label("__rt_strrchr_pos_scan");
    e.instruction("cbz x0, __rt_strrchr_pos_miss");                             // every byte was inspected without a match
    e.instruction("sub x0, x0, #1");                                            // step to the previous haystack byte
    e.instruction("ldrb w10, [x1, x0]");                                        // load the candidate byte
    e.instruction("cmp w10, w9");                                               // is it the searched byte?
    e.instruction("b.ne __rt_strrchr_pos_scan");                                // keep walking towards the start
    e.instruction("ret");                                                       // return the last matching offset
    e.label("__rt_strrchr_pos_miss");
    e.instruction("mov x0, #-1");                                               // report that the byte does not occur
    e.instruction("ret");                                                       // return the not-found sentinel
}

/// Emits the x86_64 SysV `__rt_strrchr_pos` helper.
///
/// Scratch roles: `r8d` = searched byte, `rax` = candidate offset, `r9d` = haystack byte.
fn emit_strrchr_pos_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: strrchr_pos ---");
    e.label_global("__rt_strrchr_pos");
    e.instruction("xor r8d, r8d");                                              // an empty needle searches for a NUL byte
    e.instruction("test rcx, rcx");                                             // is the needle empty?
    e.instruction("jz __rt_strrchr_pos_scan_setup_linux_x86_64");               // keep NUL when the needle is empty
    e.instruction("movzx r8d, BYTE PTR [rdx]");                                 // only the first needle byte is searched
    e.label("__rt_strrchr_pos_scan_setup_linux_x86_64");
    e.instruction("mov rax, rsi");                                              // start one past the last haystack byte
    e.label("__rt_strrchr_pos_scan_linux_x86_64");
    e.instruction("test rax, rax");                                             // was every byte inspected without a match?
    e.instruction("jz __rt_strrchr_pos_miss_linux_x86_64");                     // the byte does not occur
    e.instruction("sub rax, 1");                                                // step to the previous haystack byte
    e.instruction("movzx r9d, BYTE PTR [rdi + rax]");                           // load the candidate byte
    e.instruction("cmp r9d, r8d");                                              // is it the searched byte?
    e.instruction("jne __rt_strrchr_pos_scan_linux_x86_64");                    // keep walking towards the start
    e.instruction("ret");                                                       // return the last matching offset
    e.label("__rt_strrchr_pos_miss_linux_x86_64");
    e.instruction("mov rax, -1");                                               // report that the byte does not occur
    e.instruction("ret");                                                       // return the not-found sentinel
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit a leaf reverse scan that loads only the first needle byte.
    #[test]
    fn strrchr_pos_emits_a_leaf_reverse_scan_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_strrchr_pos(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("__rt_strrchr_pos_scan"), "{name}: {assembly}");
            assert!(!assembly.contains("memcmp"), "{name}: {assembly}");
        }
    }
}
