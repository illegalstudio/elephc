//! Purpose:
//! Emits the scalar `array_multisort` runtime helper over two parallel indexed arrays.
//! Orders rows by the first array and uses the second array to break equal-key ties.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The helper compares signed integer slots directly; boxed cells are `multisort_boxed`'s.
//! - Unequal lengths are rejected before moving any slot.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// array_multisort: sort arr1 ascending in place, reordering arr2 in tandem.
/// Input:  x0 = arr1 pointer (primary sort key), x1 = arr2 pointer (reordered to match)
/// Output: x0 = one on success, zero for unequal lengths
///
/// Lexicographic tandem bubble sort: adjacent rows are compared by arr1 and then arr2, and both
/// rows move together. Returns one for success and zero when the array lengths differ.
pub fn emit_array_multisort(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_multisort_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_multisort ---");
    emitter.label_global("__rt_array_multisort");
    emitter.instruction("ldr x9, [x0]");                                        // x9 = arr1 length (used for both arrays)
    emitter.instruction("ldr x8, [x1]");                                        // x8 = arr2 length for the consistency check
    emitter.instruction("cmp x9, x8");                                          // PHP requires every sorted array to have equal length
    emitter.instruction("b.ne __rt_array_multisort_mismatch");                  // reject before moving either array
    emitter.instruction("add x10, x0, #24");                                    // x10 = arr1 data base (skip header)
    emitter.instruction("add x11, x1, #24");                                    // x11 = arr2 data base (skip header)
    emitter.instruction("cmp x9, #2");                                          // arrays shorter than 2 elements are already sorted
    emitter.instruction("b.lt __rt_array_multisort_done");                      // nothing to sort
    emitter.label("__rt_array_multisort_outer");
    emitter.instruction("mov x12, #0");                                         // swapped flag = 0 for this pass
    emitter.instruction("mov x13, #0");                                         // inner index j = 0
    emitter.instruction("sub x14, x9, #1");                                     // x14 = length - 1 (last comparable index)
    emitter.label("__rt_array_multisort_inner");
    emitter.instruction("cmp x13, x14");                                        // has j reached length - 1?
    emitter.instruction("b.ge __rt_array_multisort_pass_end");                  // end of this bubble pass
    emitter.instruction("add x16, x13, #1");                                    // x16 = j + 1
    emitter.instruction("ldr x15, [x10, x13, lsl #3]");                         // x15 = arr1[j]
    emitter.instruction("ldr x17, [x10, x16, lsl #3]");                         // x17 = arr1[j+1]
    emitter.instruction("cmp x15, x17");                                        // compare the primary keys for these adjacent rows
    emitter.instruction("b.gt __rt_array_multisort_swap");                      // a descending primary pair must move together
    emitter.instruction("b.lt __rt_array_multisort_no_swap");                   // an ascending primary pair is already ordered
    emitter.instruction("ldr x5, [x11, x13, lsl #3]");                          // equal primary keys are ordered by arr2[j]
    emitter.instruction("ldr x6, [x11, x16, lsl #3]");                          // load arr2[j+1] as the secondary key
    emitter.instruction("cmp x5, x6");                                          // compare the secondary keys for an equal-primary pair
    emitter.instruction("b.le __rt_array_multisort_no_swap");                   // keep rows whose full key tuple is ordered or equal
    emitter.label("__rt_array_multisort_swap");
    emitter.instruction("str x17, [x10, x13, lsl #3]");                         // swap: arr1[j] = old arr1[j+1]
    emitter.instruction("str x15, [x10, x16, lsl #3]");                         // swap: arr1[j+1] = old arr1[j]
    emitter.instruction("cmp x10, x11");                                        // identical receivers already moved their shared row once
    emitter.instruction("b.eq __rt_array_multisort_swapped");                   // do not undo the primary swap through the same payload
    emitter.instruction("ldr x15, [x11, x13, lsl #3]");                         // x15 = arr2[j]
    emitter.instruction("ldr x17, [x11, x16, lsl #3]");                         // x17 = arr2[j+1]
    emitter.instruction("str x17, [x11, x13, lsl #3]");                         // tandem swap: arr2[j] = old arr2[j+1]
    emitter.instruction("str x15, [x11, x16, lsl #3]");                         // tandem swap: arr2[j+1] = old arr2[j]
    emitter.label("__rt_array_multisort_swapped");
    emitter.instruction("mov x12, #1");                                         // mark that a swap happened this pass
    emitter.label("__rt_array_multisort_no_swap");
    emitter.instruction("add x13, x13, #1");                                    // advance the inner index
    emitter.instruction("b __rt_array_multisort_inner");                        // continue the bubble pass
    emitter.label("__rt_array_multisort_pass_end");
    emitter.instruction("cbnz x12, __rt_array_multisort_outer");                // repeat passes until no swaps occur
    emitter.label("__rt_array_multisort_done");
    emitter.instruction("mov x0, #1");                                          // report successful sorting, including empty arrays
    emitter.instruction("ret");                                                 // return with both arrays sorted in place
    emitter.label("__rt_array_multisort_mismatch");
    emitter.instruction("mov x0, #0");                                          // report inconsistent array sizes without moving slots
    emitter.instruction("ret");                                                 // let codegen raise the catchable ValueError
}

/// x86_64 Linux implementation of `__rt_array_multisort`.
/// Input:  rdi = arr1 pointer, rsi = arr2 pointer
/// Output: rax = one on success, zero for unequal lengths
fn emit_array_multisort_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_multisort ---");
    emitter.label_global("__rt_array_multisort");
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // r9 = arr1 length (used for both arrays)
    emitter.instruction("cmp r9, QWORD PTR [rsi]");                             // PHP requires every sorted array to have equal length
    emitter.instruction("jne __rt_array_multisort_mismatch");                   // reject before moving either array
    emitter.instruction("lea r10, [rdi + 24]");                                 // r10 = arr1 data base (skip header)
    emitter.instruction("lea r11, [rsi + 24]");                                 // r11 = arr2 data base (skip header)
    emitter.instruction("cmp r9, 2");                                           // arrays shorter than 2 elements are already sorted
    emitter.instruction("jl __rt_array_multisort_done");                        // nothing to sort
    emitter.label("__rt_array_multisort_outer");
    emitter.instruction("xor r8, r8");                                          // swapped flag = 0 for this pass
    emitter.instruction("xor rax, rax");                                        // inner index j = 0
    emitter.label("__rt_array_multisort_inner");
    emitter.instruction("mov rcx, r9");                                         // copy the length
    emitter.instruction("sub rcx, 1");                                          // rcx = length - 1 (last comparable index)
    emitter.instruction("cmp rax, rcx");                                        // has j reached length - 1?
    emitter.instruction("jge __rt_array_multisort_pass_end");                   // end of this bubble pass
    emitter.instruction("mov rcx, QWORD PTR [r10 + rax * 8]");                  // rcx = arr1[j]
    emitter.instruction("mov rdx, QWORD PTR [r10 + rax * 8 + 8]");              // rdx = arr1[j+1]
    emitter.instruction("cmp rcx, rdx");                                        // compare the primary keys for these adjacent rows
    emitter.instruction("jg __rt_array_multisort_swap");                        // a descending primary pair must move together
    emitter.instruction("jl __rt_array_multisort_no_swap");                     // an ascending primary pair is already ordered
    emitter.instruction("mov rdi, QWORD PTR [r11 + rax * 8]");                  // equal primary keys are ordered by arr2[j]
    emitter.instruction("mov rsi, QWORD PTR [r11 + rax * 8 + 8]");              // load arr2[j+1] as the secondary key
    emitter.instruction("cmp rdi, rsi");                                        // compare the secondary keys for an equal-primary pair
    emitter.instruction("jle __rt_array_multisort_no_swap");                    // keep rows whose full key tuple is ordered or equal
    emitter.label("__rt_array_multisort_swap");
    emitter.instruction("mov QWORD PTR [r10 + rax * 8], rdx");                  // swap: arr1[j] = old arr1[j+1]
    emitter.instruction("mov QWORD PTR [r10 + rax * 8 + 8], rcx");              // swap: arr1[j+1] = old arr1[j]
    emitter.instruction("cmp r10, r11");                                        // identical receivers already moved their shared row once
    emitter.instruction("je __rt_array_multisort_swapped");                     // do not undo the primary swap through the same payload
    emitter.instruction("mov rcx, QWORD PTR [r11 + rax * 8]");                  // rcx = arr2[j]
    emitter.instruction("mov rdx, QWORD PTR [r11 + rax * 8 + 8]");              // rdx = arr2[j+1]
    emitter.instruction("mov QWORD PTR [r11 + rax * 8], rdx");                  // tandem swap: arr2[j] = old arr2[j+1]
    emitter.instruction("mov QWORD PTR [r11 + rax * 8 + 8], rcx");              // tandem swap: arr2[j+1] = old arr2[j]
    emitter.label("__rt_array_multisort_swapped");
    emitter.instruction("mov r8, 1");                                           // mark that a swap happened this pass
    emitter.label("__rt_array_multisort_no_swap");
    emitter.instruction("add rax, 1");                                          // advance the inner index
    emitter.instruction("jmp __rt_array_multisort_inner");                      // continue the bubble pass
    emitter.label("__rt_array_multisort_pass_end");
    emitter.instruction("test r8, r8");                                         // did any swap happen this pass?
    emitter.instruction("jnz __rt_array_multisort_outer");                      // repeat passes until no swaps occur
    emitter.label("__rt_array_multisort_done");
    emitter.instruction("mov eax, 1");                                          // report successful sorting, including empty arrays
    emitter.instruction("ret");                                                 // return with both arrays sorted in place
    emitter.label("__rt_array_multisort_mismatch");
    emitter.instruction("xor eax, eax");                                        // report inconsistent array sizes without moving slots
    emitter.instruction("ret");                                                 // let codegen raise the catchable ValueError
}

/// Emits the AArch64 tandem sorter for two indexed arrays of boxed Mixed cells.
///
#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target emits length rejection and ownership-neutral swaps.
    #[test]
    fn scalar_multisort_emits_two_array_semantics_on_every_target() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_array_multisort(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_array_multisort_mismatch"), "{name}");
            if name == "linux-x86_64" {
                assert!(asm.contains("je __rt_array_multisort_swapped"), "{name}");
            } else {
                assert!(asm.contains("b.eq __rt_array_multisort_swapped"), "{name}");
            }
        }
    }
}
