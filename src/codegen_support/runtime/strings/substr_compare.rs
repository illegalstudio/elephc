//! Purpose:
//! Emits the `__rt_substr_compare` runtime helper for the PHP `substr_compare` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - AArch64 ABI: `x1`/`x2` = haystack, `x3`/`x4` = needle, `x5` = `$offset`, `x6` =
//!   `$length` (`i64::MAX` for an omitted or null length), `x7` = `$case_insensitive`.
//!   Returns the comparison in `x0` and a status in `x1`.
//! - x86_64 ABI: `rdi`/`rsi` = haystack, `rdx`/`rcx` = needle, `r8` = `$offset`, `r9` =
//!   `$length`, `r10` = `$case_insensitive`. Returns the comparison in `rax` and a status
//!   in `rdx`.
//! - Status 0 is success, 1 is a negative `$length`, 2 is an `$offset` past the haystack
//!   end. The backend lowering turns 1 and 2 into PHP's `ValueError`s, so the helper never
//!   unwinds.
//! - The order follows php-src: `$length` is validated first, a zero `$length` returns 0
//!   before the offset is looked at, then a negative offset counts from the end and clamps
//!   to the start.
//! - The comparison itself is `__rt_strncmp` or `__rt_strncasecmp` on the haystack tail. A
//!   default length of `i64::MAX` compares both operands whole, which is what php-src's
//!   `max(strlen($needle), strlen($haystack) - $offset)` amounts to.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_substr_compare` helper for the active target.
pub fn emit_substr_compare(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_substr_compare_linux_x86_64(emitter);
        return;
    }
    emit_substr_compare_aarch64(emitter);
}

/// Emits the AArch64 `__rt_substr_compare` helper.
fn emit_substr_compare_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: substr_compare ---");
    e.label_global("__rt_substr_compare");

    // -- validate the length before anything else --
    e.instruction("cmp x6, #0");                                                // classify the requested comparison length
    e.instruction("b.lt __rt_substr_compare_bad_length");                       // a negative length is a ValueError
    e.instruction("b.eq __rt_substr_compare_zero");                             // a zero length compares equal whatever the offset

    // -- normalize and validate the offset --
    e.instruction("cmp x5, #0");                                                // is the offset counted from the end?
    e.instruction("b.ge __rt_substr_compare_offset_forward");                   // a non-negative offset counts from the start
    e.instruction("add x5, x5, x2");                                            // convert the negative offset into a byte index
    e.instruction("cmp x5, #0");                                                // did it reach before the haystack start?
    e.instruction("csel x5, xzr, x5, lt");                                      // clamp an underflowing offset to the start
    e.label("__rt_substr_compare_offset_forward");
    e.instruction("cmp x5, x2");                                                // is the offset past the haystack end?
    e.instruction("b.gt __rt_substr_compare_bad_offset");                       // an offset outside the haystack is a ValueError

    // -- compare the haystack tail with the needle --
    e.instruction("add x1, x1, x5");                                            // point at the haystack tail
    e.instruction("sub x2, x2, x5");                                            // shrink the haystack length to the tail
    e.instruction("mov x5, x6");                                                // pass the comparison length to the compare helper
    e.instruction("stp x29, x30, [sp, #-16]!");                                 // save the frame pointer and return address
    e.instruction("mov x29, sp");                                               // establish the helper frame
    e.instruction("cbnz x7, __rt_substr_compare_fold");                         // a truthy flag selects the case-insensitive compare
    e.instruction("bl __rt_strncmp");                                           // compare the tail and the needle byte by byte
    e.instruction("b __rt_substr_compare_done");                                // skip the case-insensitive compare
    e.label("__rt_substr_compare_fold");
    e.instruction("bl __rt_strncasecmp");                                       // compare the tail and the needle with ASCII case folding
    e.label("__rt_substr_compare_done");
    e.instruction("ldp x29, x30, [sp], #16");                                   // restore the frame pointer and return address
    e.instruction("mov x1, #0");                                                // report success
    e.instruction("ret");                                                       // return the comparison result

    e.label("__rt_substr_compare_zero");
    e.instruction("mov x0, #0");                                                // nothing is compared, so the operands are equal
    e.instruction("mov x1, #0");                                                // report success
    e.instruction("ret");                                                       // return equality
    e.label("__rt_substr_compare_bad_length");
    e.instruction("mov x0, #0");                                                // no comparison result exists
    e.instruction("mov x1, #1");                                                // report the negative length
    e.instruction("ret");                                                       // let the caller raise the ValueError
    e.label("__rt_substr_compare_bad_offset");
    e.instruction("mov x0, #0");                                                // no comparison result exists
    e.instruction("mov x1, #2");                                                // report the out-of-range offset
    e.instruction("ret");                                                       // let the caller raise the ValueError
}

/// Emits the x86_64 SysV `__rt_substr_compare` helper.
fn emit_substr_compare_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: substr_compare ---");
    e.label_global("__rt_substr_compare");

    // -- validate the length before anything else --
    e.instruction("test r9, r9");                                               // classify the requested comparison length
    e.instruction("js __rt_substr_compare_bad_length_linux_x86_64");            // a negative length is a ValueError
    e.instruction("jz __rt_substr_compare_zero_linux_x86_64");                  // a zero length compares equal whatever the offset

    // -- normalize and validate the offset --
    e.instruction("test r8, r8");                                               // is the offset counted from the end?
    e.instruction("jns __rt_substr_compare_offset_forward_linux_x86_64");       // a non-negative offset counts from the start
    e.instruction("add r8, rsi");                                               // convert the negative offset into a byte index
    e.instruction("jns __rt_substr_compare_offset_forward_linux_x86_64");       // the converted offset is inside the haystack
    e.instruction("xor r8d, r8d");                                              // clamp an underflowing offset to the start
    e.label("__rt_substr_compare_offset_forward_linux_x86_64");
    e.instruction("cmp r8, rsi");                                               // is the offset past the haystack end?
    e.instruction("jg __rt_substr_compare_bad_offset_linux_x86_64");            // an offset outside the haystack is a ValueError

    // -- compare the haystack tail with the needle --
    e.instruction("add rdi, r8");                                               // point at the haystack tail
    e.instruction("sub rsi, r8");                                               // shrink the haystack length to the tail
    e.instruction("mov r8, r9");                                                // pass the comparison length to the compare helper
    e.instruction("sub rsp, 8");                                                // keep the stack 16-byte aligned across the call
    e.instruction("test r10, r10");                                             // was a case-insensitive compare requested?
    e.instruction("jnz __rt_substr_compare_fold_linux_x86_64");                 // a truthy flag selects the case-insensitive compare
    e.instruction("call __rt_strncmp");                                         // compare the tail and the needle byte by byte
    e.instruction("jmp __rt_substr_compare_done_linux_x86_64");                 // skip the case-insensitive compare
    e.label("__rt_substr_compare_fold_linux_x86_64");
    e.instruction("call __rt_strncasecmp");                                     // compare the tail and the needle with ASCII case folding
    e.label("__rt_substr_compare_done_linux_x86_64");
    e.instruction("add rsp, 8");                                                // release the alignment slot
    e.instruction("xor edx, edx");                                              // report success
    e.instruction("ret");                                                       // return the comparison result

    e.label("__rt_substr_compare_zero_linux_x86_64");
    e.instruction("xor eax, eax");                                              // nothing is compared, so the operands are equal
    e.instruction("xor edx, edx");                                              // report success
    e.instruction("ret");                                                       // return equality
    e.label("__rt_substr_compare_bad_length_linux_x86_64");
    e.instruction("xor eax, eax");                                              // no comparison result exists
    e.instruction("mov edx, 1");                                                // report the negative length
    e.instruction("ret");                                                       // let the caller raise the ValueError
    e.label("__rt_substr_compare_bad_offset_linux_x86_64");
    e.instruction("xor eax, eax");                                              // no comparison result exists
    e.instruction("mov edx, 2");                                                // report the out-of-range offset
    e.instruction("ret");                                                       // let the caller raise the ValueError
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets route to the two length-limited compare helpers.
    #[test]
    fn substr_compare_reuses_the_length_limited_compares_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_substr_compare(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("__rt_strncmp"), "{name}: {assembly}");
            assert!(assembly.contains("__rt_strncasecmp"), "{name}: {assembly}");
        }
    }
}
