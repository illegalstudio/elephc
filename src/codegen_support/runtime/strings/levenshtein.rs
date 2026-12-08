//! Purpose:
//! Emits the `__rt_levenshtein` runtime helper for the PHP `levenshtein` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - AArch64 ABI: `x1`/`x2` = first string, `x3`/`x4` = second string, `x5` = insertion
//!   cost, `x6` = replacement cost, `x7` = deletion cost, result in `x0`. x86_64 ABI:
//!   `rdi`/`rsi`, `rdx`/`rcx`, `r8`, `r9`, `r10`, result in `rax`.
//! - Same recurrence as php-src's `reference_levdist()`, with signed 64-bit costs and a
//!   strict `<` when a candidate replaces the best so far. One row of `len2 + 1` integers
//!   is kept (the previous row's diagonal and left neighbour travel in registers), taken
//!   from the heap and released before returning; php-src's two-row layout and its
//!   equal-cost operand swap only change memory use, not the result.
//! - An empty operand returns the other length times the matching cost without allocating.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_levenshtein` for the active target.
pub fn emit_levenshtein(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_levenshtein_linux_x86_64(emitter);
        return;
    }
    emit_levenshtein_aarch64(emitter);
}

/// Emits the AArch64 `__rt_levenshtein` helper.
///
/// Loop registers: `x0` = row, `x9` = column, `x11` = first-string index, `w12` = current
/// first-string byte, `x13` = diagonal then best candidate, `x14` = left neighbour, `x15` =
/// cell address, `x16` = upper neighbour, `x17` = candidate scratch.
fn emit_levenshtein_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: levenshtein ---");
    e.label_global("__rt_levenshtein");

    // -- an empty operand needs no table --
    e.instruction("cbnz x2, __rt_levenshtein_second");                          // is the first string empty?
    e.instruction("mul x0, x4, x5");                                            // every byte of the second string is inserted
    e.instruction("ret");                                                       // return the insertion total
    e.label("__rt_levenshtein_second");
    e.instruction("cbnz x4, __rt_levenshtein_table");                           // is the second string empty?
    e.instruction("mul x0, x2, x7");                                            // every byte of the first string is deleted
    e.instruction("ret");                                                       // return the deletion total

    // -- allocate one row of len2 + 1 integers --
    e.label("__rt_levenshtein_table");
    e.instruction("sub sp, sp, #80");                                           // allocate the helper frame
    e.instruction("stp x29, x30, [sp, #64]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #64");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the first string across the allocation
    e.instruction("stp x3, x4, [sp, #16]");                                     // save the second string across the allocation
    e.instruction("stp x5, x6, [sp, #32]");                                     // save the insertion and replacement costs
    e.instruction("str x7, [sp, #48]");                                         // save the deletion cost
    e.instruction("lsr x9, x4, #59");                                           // would the row size wrap?
    e.instruction("cbnz x9, __rt_levenshtein_overflow");                        // report the allocation overflow
    e.instruction("add x0, x4, #1");                                            // one cell per second-string prefix
    e.instruction("lsl x0, x0, #3");                                            // eight bytes per cell
    e.instruction("bl __rt_heap_alloc");                                        // allocate the row
    e.instruction("ldp x1, x2, [sp]");                                          // reload the first string
    e.instruction("ldp x3, x4, [sp, #16]");                                     // reload the second string
    e.instruction("ldp x5, x6, [sp, #32]");                                     // reload the insertion and replacement costs
    e.instruction("ldr x7, [sp, #48]");                                         // reload the deletion cost

    // -- row for the empty first-string prefix: j insertions --
    e.instruction("mov x9, #0");                                                // column
    e.instruction("mov x10, #0");                                               // running insertion total
    e.label("__rt_levenshtein_init");
    e.instruction("str x10, [x0, x9, lsl #3]");                                 // distance from the empty prefix
    e.instruction("add x10, x10, x5");                                          // one more insertion
    e.instruction("add x9, x9, #1");                                            // next column
    e.instruction("cmp x9, x4");                                                // was the last column written?
    e.instruction("b.ls __rt_levenshtein_init");                                // the row has len2 + 1 cells

    // -- one pass over the row per first-string byte --
    e.instruction("mov x11, #0");                                               // first-string index
    e.label("__rt_levenshtein_outer");
    e.instruction("ldrb w12, [x1, x11]");                                       // current first-string byte
    e.instruction("ldr x13, [x0]");                                             // the diagonal starts as the old first cell
    e.instruction("add x14, x13, x7");                                          // deleting one more byte of the first string
    e.instruction("str x14, [x0]");                                             // new first cell, also the left neighbour
    e.instruction("mov x9, #0");                                                // column
    e.label("__rt_levenshtein_inner");
    e.instruction("add x15, x0, x9, lsl #3");                                   // address of the cell left of the target
    e.instruction("ldr x16, [x15, #8]");                                        // upper neighbour, still from the previous pass
    e.instruction("ldrb w17, [x3, x9]");                                        // current second-string byte
    e.instruction("cmp w12, w17");                                              // do the bytes match?
    e.instruction("csel x17, xzr, x6, eq");                                     // a match replaces for free
    e.instruction("add x13, x13, x17");                                         // candidate: replacement from the diagonal
    e.instruction("add x17, x16, x7");                                          // candidate: deletion from the upper neighbour
    e.instruction("cmp x17, x13");                                              // is the deletion strictly cheaper?
    e.instruction("csel x13, x17, x13, lt");                                    // keep the cheaper candidate
    e.instruction("add x17, x14, x5");                                          // candidate: insertion from the left neighbour
    e.instruction("cmp x17, x13");                                              // is the insertion strictly cheaper?
    e.instruction("csel x13, x17, x13, lt");                                    // keep the cheaper candidate
    e.instruction("str x13, [x15, #8]");                                        // store the cell
    e.instruction("mov x14, x13");                                              // it is the next cell's left neighbour
    e.instruction("mov x13, x16");                                              // the old upper neighbour is the next diagonal
    e.instruction("add x9, x9, #1");                                            // next column
    e.instruction("cmp x9, x4");                                                // was the row completed?
    e.instruction("b.lo __rt_levenshtein_inner");                               // fill the next cell
    e.instruction("add x11, x11, #1");                                          // next first-string byte
    e.instruction("cmp x11, x2");                                               // was every byte processed?
    e.instruction("b.lo __rt_levenshtein_outer");                               // run the next pass

    // -- the last cell is the distance --
    e.instruction("ldr x9, [x0, x4, lsl #3]");                                  // distance between the full strings
    e.instruction("str x9, [sp]");                                              // keep it across the release
    e.instruction("bl __rt_heap_free");                                         // release the row
    e.instruction("ldr x0, [sp]");                                              // return the distance
    e.instruction("ldp x29, x30, [sp, #64]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #80");                                           // release the helper frame
    e.instruction("ret");                                                       // return to the caller
    e.label("__rt_levenshtein_overflow");
    e.instruction("b __rt_alloc_overflow");                                     // unconditional branch keeps the fatal trampoline in range
}

/// Emits the x86_64 SysV `__rt_levenshtein` helper.
///
/// Loop registers: `rax` = row, `rdi`/`rsi` = first-string cursor and end, `rdx` = second
/// string, `rcx` = its length, `r8` = column, `r9` = diagonal, `r10` = left neighbour,
/// `r11` = upper neighbour, `bl` = current first-string byte, `r12` = best candidate. The
/// three costs stay in the frame.
fn emit_levenshtein_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: levenshtein ---");
    e.label_global("__rt_levenshtein");

    // -- an empty operand needs no table --
    e.instruction("test rsi, rsi");                                             // is the first string empty?
    e.instruction("jnz __rt_levenshtein_second_linux_x86_64");                  // no: check the second one
    e.instruction("mov rax, rcx");                                              // every byte of the second string is inserted
    e.instruction("imul rax, r8");                                              // insertion total
    e.instruction("ret");                                                       // return it
    e.label("__rt_levenshtein_second_linux_x86_64");
    e.instruction("test rcx, rcx");                                             // is the second string empty?
    e.instruction("jnz __rt_levenshtein_table_linux_x86_64");                   // no: build the table
    e.instruction("mov rax, rsi");                                              // every byte of the first string is deleted
    e.instruction("imul rax, r10");                                             // deletion total
    e.instruction("ret");                                                       // return it

    // -- allocate one row of len2 + 1 integers --
    e.label("__rt_levenshtein_table_linux_x86_64");
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("push rbx");                                                  // preserve the callee-saved byte register
    e.instruction("push r12");                                                  // preserve the callee-saved candidate register
    e.instruction("sub rsp, 64");                                               // reserve aligned spill slots
    e.instruction("mov QWORD PTR [rbp - 24], r8");                              // insertion cost
    e.instruction("mov QWORD PTR [rbp - 32], r9");                              // replacement cost
    e.instruction("mov QWORD PTR [rbp - 40], r10");                             // deletion cost
    e.instruction("mov QWORD PTR [rbp - 48], rdi");                             // first-string pointer
    e.instruction("mov QWORD PTR [rbp - 56], rsi");                             // first-string length
    e.instruction("mov QWORD PTR [rbp - 64], rdx");                             // second-string pointer
    e.instruction("mov QWORD PTR [rbp - 72], rcx");                             // second-string length
    e.instruction("mov rax, rcx");                                              // copy the second-string length
    e.instruction("shr rax, 59");                                               // would the row size wrap?
    e.instruction("jnz __rt_levenshtein_overflow_linux_x86_64");                // report the allocation overflow
    e.instruction("lea rax, [rcx * 8 + 8]");                                    // one eight-byte cell per second-string prefix
    e.instruction("call __rt_heap_alloc");                                      // allocate the row
    e.instruction("mov rdi, QWORD PTR [rbp - 48]");                             // first-string cursor
    e.instruction("mov rsi, QWORD PTR [rbp - 56]");                             // first-string length
    e.instruction("add rsi, rdi");                                              // first-string end
    e.instruction("mov rdx, QWORD PTR [rbp - 64]");                             // second-string pointer
    e.instruction("mov rcx, QWORD PTR [rbp - 72]");                             // second-string length

    // -- row for the empty first-string prefix: j insertions --
    e.instruction("xor r8d, r8d");                                              // column
    e.instruction("xor r9d, r9d");                                              // running insertion total
    e.label("__rt_levenshtein_init_linux_x86_64");
    e.instruction("mov QWORD PTR [rax + r8 * 8], r9");                          // distance from the empty prefix
    e.instruction("add r9, QWORD PTR [rbp - 24]");                              // one more insertion
    e.instruction("add r8, 1");                                                 // next column
    e.instruction("cmp r8, rcx");                                               // was the last column written?
    e.instruction("jbe __rt_levenshtein_init_linux_x86_64");                    // the row has len2 + 1 cells

    // -- one pass over the row per first-string byte --
    e.label("__rt_levenshtein_outer_linux_x86_64");
    e.instruction("movzx ebx, BYTE PTR [rdi]");                                 // current first-string byte
    e.instruction("mov r9, QWORD PTR [rax]");                                   // the diagonal starts as the old first cell
    e.instruction("mov r10, r9");                                               // copy it
    e.instruction("add r10, QWORD PTR [rbp - 40]");                             // deleting one more byte of the first string
    e.instruction("mov QWORD PTR [rax], r10");                                  // new first cell, also the left neighbour
    e.instruction("xor r8d, r8d");                                              // column
    e.label("__rt_levenshtein_inner_linux_x86_64");
    e.instruction("mov r11, QWORD PTR [rax + r8 * 8 + 8]");                     // upper neighbour, still from the previous pass
    e.instruction("mov r12, r9");                                               // candidate: the diagonal
    e.instruction("cmp bl, BYTE PTR [rdx + r8]");                               // do the bytes match?
    e.instruction("je __rt_levenshtein_same_linux_x86_64");                     // a match replaces for free
    e.instruction("add r12, QWORD PTR [rbp - 32]");                             // otherwise pay the replacement
    e.label("__rt_levenshtein_same_linux_x86_64");
    e.instruction("mov r9, r11");                                               // the old upper neighbour is the next diagonal
    e.instruction("add r11, QWORD PTR [rbp - 40]");                             // candidate: deletion from the upper neighbour
    e.instruction("cmp r11, r12");                                              // is the deletion strictly cheaper?
    e.instruction("cmovl r12, r11");                                            // keep the cheaper candidate
    e.instruction("add r10, QWORD PTR [rbp - 24]");                             // candidate: insertion from the left neighbour
    e.instruction("cmp r10, r12");                                              // is the insertion strictly cheaper?
    e.instruction("cmovl r12, r10");                                            // keep the cheaper candidate
    e.instruction("mov QWORD PTR [rax + r8 * 8 + 8], r12");                     // store the cell
    e.instruction("mov r10, r12");                                              // it is the next cell's left neighbour
    e.instruction("add r8, 1");                                                 // next column
    e.instruction("cmp r8, rcx");                                               // was the row completed?
    e.instruction("jb __rt_levenshtein_inner_linux_x86_64");                    // fill the next cell
    e.instruction("add rdi, 1");                                                // next first-string byte
    e.instruction("cmp rdi, rsi");                                              // was every byte processed?
    e.instruction("jb __rt_levenshtein_outer_linux_x86_64");                    // run the next pass

    // -- the last cell is the distance --
    e.instruction("mov rbx, QWORD PTR [rax + rcx * 8]");                        // distance, kept in a callee-saved register
    // `rax` still holds the row this helper allocated; spell the RAX argument convention
    // out because the loop updated `rdi` (the string cursor) since the last call.
    e.instruction("mov rax, rax");                                              // __rt_heap_free reads its pointer from rax
    e.instruction("call __rt_heap_free");                                       // release the row
    e.instruction("mov rax, rbx");                                              // return the distance
    e.instruction("add rsp, 64");                                               // release the spill slots
    e.instruction("pop r12");                                                   // restore the callee-saved candidate register
    e.instruction("pop rbx");                                                   // restore the callee-saved byte register
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return to the caller
    e.label("__rt_levenshtein_overflow_linux_x86_64");
    e.instruction("jmp __rt_alloc_overflow");                                   // report the shared allocation-overflow fatal
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets pair the row allocation with exactly one release.
    #[test]
    fn levenshtein_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_levenshtein(&mut emitter);
            let assembly = emitter.output();
            assert_eq!(assembly.matches("__rt_heap_alloc").count(), 1, "{name}");
            assert_eq!(assembly.matches("__rt_heap_free").count(), 1, "{name}");
        }
    }
}
