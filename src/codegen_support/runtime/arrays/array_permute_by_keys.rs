//! Purpose:
//! Emits `__rt_array_permute_by_keys`, which reorders an indexed array's slots to match the
//! iteration order of a hash whose integer keys are the original slot positions.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Flagged `sort()`/`rsort()` sort a temporary hash built from the list, then apply its order
//!   here, so slots of any width move without their ownership changing.
//! - The hash must hold exactly the keys `0..len-1`.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_array_permute_by_keys(array, order_hash)` for the active target.
///
/// Input: AArch64 `x0`/`x1`, x86_64 `rdi`/`rsi`. Output: none.
pub fn emit_array_permute_by_keys(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_permute_by_keys ---");
    emitter.label_global("__rt_array_permute_by_keys");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 body: gather the slots into a scratch buffer, then copy them back.
fn emit_aarch64(emitter: &mut Emitter) {
    // -- set up the frame and size a scratch copy of the slots --
    emitter.instruction("sub sp, sp, #64");                                     // allocate the permutation frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // preserve frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the array
    emitter.instruction("str x1, [sp, #8]");                                    // save the order hash
    emitter.instruction("str xzr, [sp, #16]");                                  // hash cursor = start
    emitter.instruction("str xzr, [sp, #24]");                                  // bytes gathered so far
    emitter.instruction("ldr x9, [x0]");                                        // load the element count
    emitter.instruction("ldr x10, [x0, #16]");                                  // load the slot width
    emitter.instruction("mul x0, x9, x10");                                     // bytes of the whole payload
    emitter.instruction("add x0, x0, #1");                                      // never ask for an empty buffer
    emitter.bl_c("malloc");
    emitter.instruction("cbnz x0, __rt_permute_allocated");                     // continue with a scratch buffer
    emitter.instruction("b __rt_heap_allocation_failed");                       // out of memory is fatal
    emitter.label("__rt_permute_allocated");
    emitter.instruction("str x0, [sp, #32]");                                   // save the scratch buffer

    // -- gather each slot in the order of the hash --
    emitter.label("__rt_permute_gather");
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the order hash
    emitter.instruction("ldr x1, [sp, #16]");                                   // reload the cursor
    emitter.instruction("bl __rt_hash_iter_next");                              // x1 = original position of the next slot
    emitter.instruction("cmn x0, #1");                                          // end of the hash?
    emitter.instruction("b.eq __rt_permute_publish");                           // every slot has been gathered
    emitter.instruction("str x0, [sp, #16]");                                   // save the next cursor
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the array
    emitter.instruction("ldr x2, [x9, #16]");                                   // copy one slot width
    emitter.instruction("mul x10, x1, x2");                                     // byte offset of the source slot
    emitter.instruction("add x1, x9, x10");                                     // address past the header offset
    emitter.instruction("add x1, x1, #24");                                     // source = slot payload
    emitter.instruction("ldr x0, [sp, #32]");                                   // scratch buffer base
    emitter.instruction("ldr x10, [sp, #24]");                                  // bytes gathered so far
    emitter.instruction("add x0, x0, x10");                                     // destination = next scratch slot
    emitter.instruction("add x10, x10, x2");                                    // account for this slot
    emitter.instruction("str x10, [sp, #24]");                                  // save the gathered byte count
    emitter.bl_c("memcpy");
    emitter.instruction("b __rt_permute_gather");                               // gather the following slot

    // -- copy the reordered slots back and release the scratch buffer --
    emitter.label("__rt_permute_publish");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the array
    emitter.instruction("add x0, x0, #24");                                     // destination = first payload slot
    emitter.instruction("ldr x1, [sp, #32]");                                   // source = the gathered slots
    emitter.instruction("ldr x2, [sp, #24]");                                   // every gathered byte
    emitter.bl_c("memcpy");
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the scratch buffer
    emitter.bl_c("free");
    // -- restore the frame and return --
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the frame
    emitter.instruction("ret");                                                 // the array is reordered
}

/// Emits the x86_64 body, with the same frame contract as AArch64.
fn emit_x86_64(emitter: &mut Emitter) {
    // -- set up the frame and size a scratch copy of the slots --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 48");                                         // allocate the permutation frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the array
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the order hash
    emitter.instruction("mov QWORD PTR [rbp - 24], 0");                         // hash cursor = start
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // bytes gathered so far
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // load the element count
    emitter.instruction("imul rax, QWORD PTR [rdi + 16]");                      // bytes of the whole payload
    emitter.instruction("lea rdi, [rax + 1]");                                  // never ask for an empty buffer
    emitter.bl_c("malloc");
    emitter.instruction("test rax, rax");                                       // did the allocation succeed?
    emitter.instruction("jz __rt_heap_allocation_failed");                      // out of memory is fatal
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the scratch buffer

    // -- gather each slot in the order of the hash --
    emitter.label("__rt_permute_gather");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // reload the order hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // reload the cursor
    emitter.instruction("call __rt_hash_iter_next");                            // rdi = original position of the next slot
    emitter.instruction("cmp rax, -1");                                         // end of the hash?
    emitter.instruction("je __rt_permute_publish");                             // every slot has been gathered
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the next cursor
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the array
    emitter.instruction("mov rdx, QWORD PTR [r10 + 16]");                       // copy one slot width
    emitter.instruction("imul rdi, rdx");                                       // byte offset of the source slot
    emitter.instruction("lea rsi, [r10 + rdi + 24]");                           // source = slot payload
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // scratch buffer base
    emitter.instruction("add rdi, QWORD PTR [rbp - 32]");                       // destination = next scratch slot
    emitter.instruction("add QWORD PTR [rbp - 32], rdx");                       // account for this slot
    emitter.bl_c("memcpy");
    emitter.instruction("jmp __rt_permute_gather");                             // gather the following slot

    // -- copy the reordered slots back and release the scratch buffer --
    emitter.label("__rt_permute_publish");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the array
    emitter.instruction("add rdi, 24");                                         // destination = first payload slot
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // source = the gathered slots
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // every gathered byte
    emitter.bl_c("memcpy");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // reload the scratch buffer
    emitter.bl_c("free");
    // -- restore the frame and return --
    emitter.instruction("mov rsp, rbp");                                        // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // the array is reordered
}
