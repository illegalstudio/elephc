//! Purpose:
//! Emits the `__rt_shuffle`, `__rt_shuffle_loop` runtime helper assembly for shuffle.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Shuffle mutates array order using runtime random helpers while preserving element ownership.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// shuffle: shuffle an integer array in place using Fisher-Yates algorithm.
/// Input: x0 = array pointer
/// Modifies array in place, no return value.
pub fn emit_shuffle(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_shuffle_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: shuffle ---");
    emitter.label_global("__rt_shuffle");

    // -- set up stack frame --
    emitter.instruction("sub sp, sp, #32");                                     // allocate 32 bytes on the stack
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // set up new frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save array pointer

    // -- Fisher-Yates: iterate i from length-1 down to 1 --
    // The cursor lives in the frame, NOT in x19: x19 is callee-saved, and this helper
    // never saved it, so a caller keeping live state there had it silently destroyed.
    emitter.instruction("ldr x9, [x0]");                                        // x9 = array length
    emitter.instruction("sub x9, x9, #1");                                      // i = length - 1
    emitter.instruction("str x9, [sp, #8]");                                    // save the Fisher-Yates cursor

    emitter.label("__rt_shuffle_loop");
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the cursor
    emitter.instruction("cmp x9, #1");                                          // check if i < 1
    emitter.instruction("b.lt __rt_shuffle_done");                              // if so, shuffling complete

    // -- generate random j in [0, i] --
    emitter.instruction("add x0, x9, #1");                                      // x0 = i + 1 (upper bound, exclusive)
    emitter.instruction("bl __rt_mt_uniform");                                  // x0 = random value in [0, i]

    // -- swap data[i] and data[j] --
    emitter.instruction("ldr x1, [sp, #0]");                                    // x1 = array pointer
    emitter.instruction("add x2, x1, #24");                                     // x2 = data base
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the cursor after the helper call
    emitter.instruction("ldr x3, [x2, x9, lsl #3]");                            // x3 = data[i]
    emitter.instruction("ldr x4, [x2, x0, lsl #3]");                            // x4 = data[j] (x0 = j from the random helper)
    emitter.instruction("str x4, [x2, x9, lsl #3]");                            // data[i] = data[j]
    emitter.instruction("str x3, [x2, x0, lsl #3]");                            // data[j] = data[i] (complete swap)

    // -- decrement i and continue --
    emitter.instruction("sub x9, x9, #1");                                      // i -= 1
    emitter.instruction("str x9, [sp, #8]");                                    // save the cursor
    emitter.instruction("b __rt_shuffle_loop");                                 // continue loop

    // -- tear down stack frame and return --
    emitter.label("__rt_shuffle_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller
}

/// x86_64 Linux-specific implementation of the Fisher-Yates shuffle.
/// Input: `rdi` = array pointer (System V ABI).
/// Modifies the array payload in place; no return value.
/// Called by `emit_shuffle` when targeting Linux x86_64.
fn emit_shuffle_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shuffle ---");
    emitter.label_global("__rt_shuffle");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving shuffle spill slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the array pointer and Fisher-Yates loop cursor
    emitter.instruction("sub rsp, 16");                                         // reserve aligned spill slots for the shuffled array pointer and the current descending Fisher-Yates cursor
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // preserve the shuffled indexed-array pointer across random-number helper calls
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the indexed-array logical length once before starting the Fisher-Yates loop
    emitter.instruction("cmp r10, 2");                                          // does the indexed array contain fewer than two elements?
    emitter.instruction("jb __rt_shuffle_done");                                // arrays of length zero or one are already trivially shuffled
    emitter.instruction("sub r10, 1");                                          // initialize the descending Fisher-Yates cursor to the final indexed-array slot
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // preserve the descending Fisher-Yates cursor across random-number helper calls

    emitter.label("__rt_shuffle_loop");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the descending Fisher-Yates cursor before testing the loop termination condition
    emitter.instruction("cmp r10, 1");                                          // has the Fisher-Yates cursor reached the final swap boundary?
    emitter.instruction("jb __rt_shuffle_done");                                // stop once every slot above index zero has been swapped with a random predecessor
    emitter.instruction("lea rdi, [r10 + 1]");                                  // pass the exclusive upper bound i + 1 to the uniform random helper
    emitter.instruction("call __rt_mt_uniform");                                // draw a random slot index j in the inclusive range [0, i]
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // restore the Fisher-Yates cursor after the C-ABI bridge call clobbered r10
    emitter.instruction("mov r11, rax");                                        // preserve the sampled Fisher-Yates partner index before reloading the array base pointer
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // reload the indexed-array pointer after the random helper clobbered caller-saved registers
    emitter.instruction("lea r9, [r8 + 24]");                                   // compute the indexed-array payload base pointer so the swap can address element slots directly
    emitter.instruction("mov rax, QWORD PTR [r9 + r10 * 8]");                   // load the current Fisher-Yates tail element that will be swapped toward the sampled position
    emitter.instruction("mov rdx, QWORD PTR [r9 + r11 * 8]");                   // load the sampled Fisher-Yates partner element before overwriting either slot
    emitter.instruction("mov QWORD PTR [r9 + r10 * 8], rdx");                   // store the sampled partner element into the current Fisher-Yates tail slot
    emitter.instruction("mov QWORD PTR [r9 + r11 * 8], rax");                   // store the saved tail element into the sampled Fisher-Yates partner slot
    emitter.instruction("sub r10, 1");                                          // move the descending Fisher-Yates cursor one slot left after completing the current swap
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // preserve the updated Fisher-Yates cursor for the next loop iteration
    emitter.instruction("jmp __rt_shuffle_loop");                               // continue shuffling until the descending cursor reaches the start of the indexed array

    emitter.label("__rt_shuffle_done");
    emitter.instruction("add rsp, 16");                                         // release the shuffle spill slots before returning to generated code
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning after the in-place shuffle
    emitter.instruction("ret");                                                 // return after shuffling the indexed-array payload in place
}

/// shuffle_str: Fisher-Yates over an indexed STRING array's 16-byte `(ptr, len)` slots.
///
/// The 8-byte helper would tear each descriptor in half — pairing one string's pointer with
/// another's length. Swapping moves whole descriptors; the bytes never move, so no ownership
/// changes hands. The loop state lives in the frame across the random-helper call, like the
/// scalar helper.
pub fn emit_shuffle_str(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_shuffle_str_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: shuffle_str ---");
    emitter.label_global("__rt_shuffle_str");

    // Frame: [0]=array [8]=i, linkage at [16].
    emitter.instruction("sub sp, sp, #32");                                     // adjust the value
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save the register pair
    emitter.instruction("add x29, sp, #16");                                    // compute the address or sum
    emitter.instruction("str x0, [sp, #0]");                                    // the shuffled array
    emitter.instruction("ldr x9, [x0]");                                        // its length
    emitter.instruction("sub x9, x9, #1");                                      // i = length - 1
    emitter.instruction("str x9, [sp, #8]");                                    // save the Fisher-Yates cursor

    emitter.label("__rt_shuffle_str_loop");
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the cursor
    emitter.instruction("cmp x9, #1");                                          // compare against the expected value
    emitter.instruction("b.lt __rt_shuffle_str_done");                          // every slot above zero has been swapped
    emitter.instruction("add x0, x9, #1");                                      // exclusive upper bound i + 1
    emitter.instruction("bl __rt_random_uniform");                              // x0 = random j in [0, i]
    emitter.instruction("ldr x1, [sp, #0]");                                    // load the field
    emitter.instruction("add x2, x1, #24");                                     // the data base
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the cursor after the helper call
    emitter.instruction("add x3, x2, x9, lsl #4");                              // &data[i] (16-byte slots)
    emitter.instruction("add x4, x2, x0, lsl #4");                              // &data[j]
    emitter.instruction("ldp x5, x6, [x3]");                                    // data[i]'s (ptr, len)
    emitter.instruction("ldp x7, x8, [x4]");                                    // data[j]'s (ptr, len)
    emitter.instruction("stp x7, x8, [x3]");                                    // data[i] = data[j]
    emitter.instruction("stp x5, x6, [x4]");                                    // data[j] = the saved descriptor
    emitter.instruction("sub x9, x9, #1");                                      // i -= 1
    emitter.instruction("str x9, [sp, #8]");                                    // move the value
    emitter.instruction("b __rt_shuffle_str_loop");                             // branch to __rt_shuffle_str_loop

    emitter.label("__rt_shuffle_str_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the saved pair
    emitter.instruction("add sp, sp, #32");                                     // compute the address or sum
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the x86_64 form of [`emit_shuffle_str`].
fn emit_shuffle_str_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shuffle_str ---");
    emitter.label_global("__rt_shuffle_str");

    // Frame: [rbp-8]=array [rbp-16]=i.
    emitter.instruction("push rbp");                                            // preserve the register on the stack
    emitter.instruction("mov rbp, rsp");                                        // move the value
    emitter.instruction("sub rsp, 16");                                         // adjust the value
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // the shuffled array
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // its length
    emitter.instruction("sub r10, 1");                                          // i = length - 1
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // save the Fisher-Yates cursor

    emitter.label("__rt_shuffle_str_loop_x");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the cursor
    emitter.instruction("cmp r10, 1");                                          // compare against the expected value
    emitter.instruction("jl __rt_shuffle_str_done_x");                          // every slot above zero has been swapped
    emitter.instruction("lea rdi, [r10 + 1]");                                  // exclusive upper bound i + 1
    emitter.instruction("call __rt_random_uniform");                            // rax = random j in [0, i]
    emitter.instruction("mov r11, rax");                                        // the sampled partner index
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // move the value
    emitter.instruction("lea r9, [r8 + 24]");                                   // the data base
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the cursor after the helper call
    emitter.instruction("mov rcx, r10");                                        // move the value
    emitter.instruction("shl rcx, 4");                                          // i * 16 (16-byte slots)
    emitter.instruction("lea rcx, [r9 + rcx]");                                 // &data[i]
    emitter.instruction("shl r11, 4");                                          // j * 16
    emitter.instruction("lea r11, [r9 + r11]");                                 // &data[j]
    emitter.instruction("mov rax, QWORD PTR [rcx]");                            // data[i]'s pointer
    emitter.instruction("mov rdx, QWORD PTR [rcx + 8]");                        // data[i]'s length
    emitter.instruction("mov rsi, QWORD PTR [r11]");                            // data[j]'s pointer
    emitter.instruction("mov r8, QWORD PTR [r11 + 8]");                         // data[j]'s length
    emitter.instruction("mov QWORD PTR [rcx], rsi");                            // data[i] = data[j]
    emitter.instruction("mov QWORD PTR [rcx + 8], r8");                         // move the value
    emitter.instruction("mov QWORD PTR [r11], rax");                            // data[j] = the saved descriptor
    emitter.instruction("mov QWORD PTR [r11 + 8], rdx");                        // move the value
    emitter.instruction("sub r10, 1");                                          // i -= 1
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // move the value
    emitter.instruction("jmp __rt_shuffle_str_loop_x");                         // branch to __rt_shuffle_str_loop_x

    emitter.label("__rt_shuffle_str_done_x");
    emitter.instruction("add rsp, 16");                                         // compute the address or sum
    emitter.instruction("pop rbp");                                             // restore the register from the stack
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits `__rt_hash_shuffle_links`, the insertion-order chain shuffle for hash-backed arrays.
///
/// Input: `x0` / `rax` = hash table. The helper collects the chain's entry slots into a
/// temporary index array, applies Fisher-Vates, and relinks each entry's `prev`/`next`
/// pointers. Every entry payload, including tag-11 reference cells, stays where it is; the
/// caller renumbers the keys afterwards with `__rt_hash_reindex_dense`.
pub fn emit_hash_shuffle_links(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_hash_shuffle_links_linux_x86_64(emitter);
        return;
    }
    emit_hash_shuffle_links_aarch64(emitter);
}

/// Emits the AArch64 chain shuffle.
fn emit_hash_shuffle_links_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_shuffle_links ---");
    emitter.label_global("__rt_hash_shuffle_links");

    emitter.instruction("cbz x0, __rt_hash_shuffle_links_null");                // a null table has no chain to shuffle
    emitter.instruction("sub sp, sp, #96");                                     // reserve the walk, swap, and relink state
    emitter.instruction("stp x29, x30, [sp, #80]");                             // preserve frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the shuffle frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the hash table
    emitter.instruction("ldr x9, [x0]");                                        // load the live entry count
    emitter.instruction("str x9, [sp, #16]");                                   // save the entry count
    emitter.instruction("cmp x9, #2");                                          // fewer than two entries are already shuffled
    emitter.instruction("b.lt __rt_hash_shuffle_links_return");                 // skip allocation for trivial tables
    emitter.instruction("lsl x0, x9, #3");                                      // reserve one word per entry slot
    emitter.bl_c("malloc");                                                     // allocate the independent slot-index array
    emitter.instruction("cbz x0, __rt_hash_shuffle_links_alloc_failed");        // a failed allocation terminates like the sort sidecar
    emitter.instruction("str x0, [sp, #8]");                                    // save the slot-index array
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the hash table
    emitter.instruction("ldr x10, [x9, #40]");                                  // borrow the separate entry storage
    emitter.instruction("str x10, [sp, #40]");                                  // save the entry storage base
    emitter.instruction("ldr x11, [x9, #24]");                                  // start the walk at the insertion-order head
    emitter.instruction("str x11, [sp, #24]");                                  // save the current slot index
    emitter.instruction("mov x12, #0");                                         // start the slot walk at index zero

    emitter.label("__rt_hash_shuffle_links_walk");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the entry count
    emitter.instruction("cmp x12, x9");                                         // have all entries been collected?
    emitter.instruction("b.ge __rt_hash_shuffle_links_walk_done");              // finish the walk once every slot is recorded
    emitter.instruction("ldr x13, [sp, #8]");                                   // reload the slot-index array
    emitter.instruction("ldr x11, [sp, #24]");                                  // reload the current slot index
    emitter.instruction("str x11, [x13, x12, lsl #3]");                         // record this entry's slot index
    emitter.instruction("ldr x10, [sp, #40]");                                  // reload the entry storage base
    emitter.instruction("lsl x14, x11, #6");                                    // scale the slot index to the 64-byte entry size
    emitter.instruction("add x14, x10, x14");                                   // address the current entry
    emitter.instruction("ldr x11, [x14, #56]");                                 // follow the insertion-order next link
    emitter.instruction("str x11, [sp, #24]");                                  // save the next slot index
    emitter.instruction("add x12, x12, #1");                                    // advance the walk index
    emitter.instruction("b __rt_hash_shuffle_links_walk");                      // continue collecting the chain

    emitter.label("__rt_hash_shuffle_links_walk_done");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the entry count
    emitter.instruction("sub x9, x9, #1");                                      // start Fisher-Yates at the final index
    emitter.instruction("str x9, [sp, #32]");                                   // save the descending cursor

    emitter.label("__rt_hash_shuffle_links_swap");
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the descending cursor
    emitter.instruction("cmp x9, #1");                                          // has the cursor reached the final swap boundary?
    emitter.instruction("b.lt __rt_hash_shuffle_links_swap_done");              // stop once every index above zero is swapped
    emitter.instruction("add x0, x9, #1");                                      // pass the exclusive upper bound to the uniform draw
    abi::emit_call_label(emitter, "__rt_mt_uniform");                           // draw j in the inclusive range [0, i]
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the descending cursor after the call
    emitter.instruction("ldr x13, [sp, #8]");                                   // reload the slot-index array
    emitter.instruction("ldr x10, [x13, x9, lsl #3]");                          // load indices[i]
    emitter.instruction("ldr x11, [x13, x0, lsl #3]");                          // load indices[j]
    emitter.instruction("str x11, [x13, x9, lsl #3]");                          // indices[i] = indices[j]
    emitter.instruction("str x10, [x13, x0, lsl #3]");                          // indices[j] = the saved indices[i]
    emitter.instruction("sub x9, x9, #1");                                      // move the cursor one index left
    emitter.instruction("str x9, [sp, #32]");                                   // save the updated cursor
    emitter.instruction("b __rt_hash_shuffle_links_swap");                      // continue the Fisher-Yates draw

    emitter.label("__rt_hash_shuffle_links_swap_done");
    emitter.instruction("mov x12, #0");                                         // start relinking at the new head position

    emitter.label("__rt_hash_shuffle_links_relink");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the entry count
    emitter.instruction("cmp x12, x9");                                         // have all entries been relinked?
    emitter.instruction("b.ge __rt_hash_shuffle_links_relink_done");            // finish once the chain is complete
    emitter.instruction("ldr x13, [sp, #8]");                                   // reload the slot-index array
    emitter.instruction("ldr x10, [x13, x12, lsl #3]");                         // load the shuffled slot index
    emitter.instruction("ldr x11, [sp, #0]");                                   // reload the hash table
    emitter.instruction("ldr x14, [sp, #40]");                                  // reload the entry storage base
    emitter.instruction("lsl x15, x10, #6");                                    // scale the slot index to the entry size
    emitter.instruction("add x15, x14, x15");                                   // address the shuffled entry
    emitter.instruction("cbnz x12, __rt_hash_shuffle_links_prev");              // the head entry has no predecessor
    emitter.instruction("mov x16, #-1");                                        // the head's prev link is the end sentinel
    emitter.instruction("b __rt_hash_shuffle_links_store_prev");                // store the head sentinel
    emitter.label("__rt_hash_shuffle_links_prev");
    emitter.instruction("sub x17, x12, #1");                                    // index of the predecessor in the shuffled array
    emitter.instruction("ldr x16, [x13, x17, lsl #3]");                         // load the predecessor slot index
    emitter.label("__rt_hash_shuffle_links_store_prev");
    emitter.instruction("str x16, [x15, #48]");                                 // publish the shuffled prev link
    emitter.instruction("add x17, x12, #1");                                    // index of the successor in the shuffled array
    emitter.instruction("cmp x17, x9");                                         // is this the final entry?
    emitter.instruction("b.lt __rt_hash_shuffle_links_next");                   // the tail's next link is the end sentinel
    emitter.instruction("mov x16, #-1");                                        // the tail's next link is the end sentinel
    emitter.instruction("b __rt_hash_shuffle_links_store_next");                // store the tail sentinel
    emitter.label("__rt_hash_shuffle_links_next");
    emitter.instruction("ldr x16, [x13, x17, lsl #3]");                         // load the successor slot index
    emitter.label("__rt_hash_shuffle_links_store_next");
    emitter.instruction("str x16, [x15, #56]");                                 // publish the shuffled next link
    emitter.instruction("cbnz x12, __rt_hash_shuffle_links_no_head");           // only the first entry updates the head
    emitter.instruction("str x10, [x11, #24]");                                 // publish the shuffled chain head
    emitter.label("__rt_hash_shuffle_links_no_head");
    emitter.instruction("add x17, x12, #1");                                    // recompute the successor position
    emitter.instruction("cmp x17, x9");                                         // is this the final entry?
    emitter.instruction("b.ne __rt_hash_shuffle_links_no_tail");                // only the last entry updates the tail
    emitter.instruction("str x10, [x11, #32]");                                 // publish the shuffled chain tail
    emitter.label("__rt_hash_shuffle_links_no_tail");
    emitter.instruction("add x12, x12, #1");                                    // advance the relink cursor
    emitter.instruction("b __rt_hash_shuffle_links_relink");                    // continue relinking the shuffled chain

    emitter.label("__rt_hash_shuffle_links_relink_done");
    emitter.instruction("ldr x0, [sp, #8]");                                    // load the temporary slot-index array
    emitter.bl_c("free");                                                       // release the independent sidecar
    emitter.label("__rt_hash_shuffle_links_return");
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the shuffle frame
    emitter.instruction("ret");                                                 // return after relinking the table

    emitter.label("__rt_hash_shuffle_links_alloc_failed");
    abi::emit_jump(emitter, "__rt_heap_allocation_failed");                     // terminate exactly like the sort sidecar allocation

    emitter.label("__rt_hash_shuffle_links_null");
    emitter.instruction("ret");                                                 // return immediately for a null table
}

/// Emits the x86_64 chain shuffle with the same index-array contract.
fn emit_hash_shuffle_links_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_shuffle_links ---");
    emitter.label_global("__rt_hash_shuffle_links");

    emitter.instruction("test rax, rax");                                       // a null table has no chain to shuffle
    emitter.instruction("je __rt_hash_shuffle_links_null");                     // return without touching a null table
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the shuffle frame
    emitter.instruction("sub rsp, 64");                                         // reserve the walk, swap, and relink state
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the hash table
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load the live entry count
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // save the entry count
    emitter.instruction("cmp r10, 2");                                          // fewer than two entries are already shuffled
    emitter.instruction("jb __rt_hash_shuffle_links_return");                   // skip allocation for trivial tables
    emitter.instruction("lea rdi, [r10 * 8]");                                  // reserve one word per entry slot
    emitter.bl_c("malloc");                                                     // allocate the independent slot-index array
    emitter.instruction("test rax, rax");                                       // did the sidecar allocation fail?
    emitter.instruction("jz __rt_hash_shuffle_links_alloc_failed");             // terminate exactly like the sort sidecar allocation
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the slot-index array
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the hash table
    emitter.instruction("mov r11, QWORD PTR [r10 + 40]");                       // borrow the separate entry storage
    emitter.instruction("mov QWORD PTR [rbp - 48], r11");                       // save the entry storage base
    emitter.instruction("mov r10, QWORD PTR [r10 + 24]");                       // start the walk at the insertion-order head
    emitter.instruction("xor r9d, r9d");                                        // start the slot walk at index zero

    emitter.label("__rt_hash_shuffle_links_walk");
    emitter.instruction("cmp r9, QWORD PTR [rbp - 24]");                        // have all entries been collected?
    emitter.instruction("jge __rt_hash_shuffle_links_walk_done");               // finish the walk once every slot is recorded
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload the slot-index array
    emitter.instruction("mov QWORD PTR [r11 + r9 * 8], r10");                   // record this entry's slot index
    emitter.instruction("mov r11, r10");                                        // copy the slot index before scaling
    emitter.instruction("shl r11, 6");                                          // scale to the 64-byte entry size
    emitter.instruction("add r11, QWORD PTR [rbp - 48]");                       // address the current entry
    emitter.instruction("mov r10, QWORD PTR [r11 + 56]");                       // follow the insertion-order next link
    emitter.instruction("add r9, 1");                                           // advance the walk index
    emitter.instruction("jmp __rt_hash_shuffle_links_walk");                    // continue collecting the chain

    emitter.label("__rt_hash_shuffle_links_walk_done");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the entry count
    emitter.instruction("sub r10, 1");                                          // start Fisher-Yates at the final index
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save the descending cursor

    emitter.label("__rt_hash_shuffle_links_swap");
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the descending cursor
    emitter.instruction("cmp r10, 1");                                          // has the cursor reached the final swap boundary?
    emitter.instruction("jb __rt_hash_shuffle_links_swap_done");                // stop once every index above zero is swapped
    emitter.instruction("lea rdi, [r10 + 1]");                                  // pass the exclusive upper bound to the uniform draw
    abi::emit_call_label(emitter, "__rt_mt_uniform");                           // draw j in the inclusive range [0, i]
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the descending cursor after the call
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload the slot-index array
    emitter.instruction("mov rdx, QWORD PTR [r11 + r10 * 8]");                  // load indices[i]
    emitter.instruction("mov rcx, QWORD PTR [r11 + rax * 8]");                  // load indices[j]
    emitter.instruction("mov QWORD PTR [r11 + r10 * 8], rcx");                  // indices[i] = indices[j]
    emitter.instruction("mov QWORD PTR [r11 + rax * 8], rdx");                  // indices[j] = the saved indices[i]
    emitter.instruction("sub r10, 1");                                          // move the cursor one index left
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save the updated cursor
    emitter.instruction("jmp __rt_hash_shuffle_links_swap");                    // continue the Fisher-Yates draw

    emitter.label("__rt_hash_shuffle_links_swap_done");
    emitter.instruction("xor r9d, r9d");                                        // start relinking at the new head position

    emitter.label("__rt_hash_shuffle_links_relink");
    emitter.instruction("cmp r9, QWORD PTR [rbp - 24]");                        // have all entries been relinked?
    emitter.instruction("jge __rt_hash_shuffle_links_relink_done");             // finish once the chain is complete
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload the slot-index array
    emitter.instruction("mov r10, QWORD PTR [r11 + r9 * 8]");                   // load the shuffled slot index
    emitter.instruction("mov r8, r10");                                         // copy the slot index before scaling
    emitter.instruction("shl r8, 6");                                           // scale to the 64-byte entry size
    emitter.instruction("add r8, QWORD PTR [rbp - 48]");                        // address the shuffled entry
    emitter.instruction("test r9, r9");                                         // is this the head entry?
    emitter.instruction("jnz __rt_hash_shuffle_links_prev");                    // the head has no predecessor
    emitter.instruction("mov rdx, -1");                                         // the head's prev link is the end sentinel
    emitter.instruction("jmp __rt_hash_shuffle_links_store_prev");              // store the head sentinel
    emitter.label("__rt_hash_shuffle_links_prev");
    emitter.instruction("lea rcx, [r9 - 1]");                                   // index of the predecessor in the shuffled array
    emitter.instruction("mov rdx, QWORD PTR [r11 + rcx * 8]");                  // load the predecessor slot index
    emitter.label("__rt_hash_shuffle_links_store_prev");
    emitter.instruction("mov QWORD PTR [r8 + 48], rdx");                        // publish the shuffled prev link
    emitter.instruction("lea rcx, [r9 + 1]");                                   // index of the successor in the shuffled array
    emitter.instruction("cmp rcx, QWORD PTR [rbp - 24]");                       // is this the final entry?
    emitter.instruction("jl __rt_hash_shuffle_links_next");                     // the tail's next link is the end sentinel
    emitter.instruction("mov rdx, -1");                                         // the tail's next link is the end sentinel
    emitter.instruction("jmp __rt_hash_shuffle_links_store_next");              // store the tail sentinel
    emitter.label("__rt_hash_shuffle_links_next");
    emitter.instruction("mov rdx, QWORD PTR [r11 + rcx * 8]");                  // load the successor slot index
    emitter.label("__rt_hash_shuffle_links_store_next");
    emitter.instruction("mov QWORD PTR [r8 + 56], rdx");                        // publish the shuffled next link
    emitter.instruction("test r9, r9");                                         // is this the head entry?
    emitter.instruction("jnz __rt_hash_shuffle_links_no_head");                 // only the first entry updates the head
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // reload the hash table
    emitter.instruction("mov QWORD PTR [r8 + 24], r10");                        // publish the shuffled chain head
    emitter.label("__rt_hash_shuffle_links_no_head");
    emitter.instruction("lea rcx, [r9 + 1]");                                   // recompute the successor position
    emitter.instruction("cmp rcx, QWORD PTR [rbp - 24]");                       // is this the final entry?
    emitter.instruction("jne __rt_hash_shuffle_links_no_tail");                 // only the last entry updates the tail
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // reload the hash table
    emitter.instruction("mov QWORD PTR [r8 + 32], r10");                        // publish the shuffled chain tail
    emitter.label("__rt_hash_shuffle_links_no_tail");
    emitter.instruction("add r9, 1");                                           // advance the relink cursor
    emitter.instruction("jmp __rt_hash_shuffle_links_relink");                  // continue relinking the shuffled chain

    emitter.label("__rt_hash_shuffle_links_relink_done");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // load the temporary slot-index array
    emitter.bl_c("free");                                                       // release the independent sidecar
    emitter.label("__rt_hash_shuffle_links_return");
    emitter.instruction("add rsp, 64");                                         // release the shuffle frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return after relinking the table

    emitter.label("__rt_hash_shuffle_links_alloc_failed");
    abi::emit_jump(emitter, "__rt_heap_allocation_failed");                     // terminate exactly like the sort sidecar allocation

    emitter.label("__rt_hash_shuffle_links_null");
    emitter.instruction("ret");                                                 // return immediately for a null table
}
