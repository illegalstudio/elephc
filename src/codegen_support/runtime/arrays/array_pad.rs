//! Purpose:
//! Emits the `__rt_array_pad`, `__rt_array_pad_positive`, and `__rt_hash_int_array_pad`
//! runtime helper assembly for array pad.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Array helpers operate on runtime array headers and element cells; mutations must respect capacity and COW contracts.
//! - `abs(size)` is clamped: `INT64_MIN` has no representable magnitude, so the negation is
//!   forced to zero instead of wrapping back to a negative destination length. Callers still
//!   bound `$length` in lowering, where PHP's `ValueError` is raised.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// array_pad: pad an integer array to a specified size with a value.
/// Input: x0 = array pointer, x1 = size (negative = pad left), x2 = pad value
/// Output: x0 = pointer to new padded array
/// If abs(size) <= current length, returns a copy of the original array.
/// The absolute size is computed once, clamped to a non-negative value, and reused for both
/// the destination capacity and the destination header length so neither can go negative.
pub fn emit_array_pad(emitter: &mut Emitter) {
    emit_hash_int_array_pad(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_array_pad_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_pad ---");
    emitter.label_global("__rt_array_pad");

    // -- set up stack frame, save arguments --
    emitter.instruction("sub sp, sp, #80");                                     // allocate 80 bytes on the stack
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // set up new frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save source array pointer
    emitter.instruction("str x1, [sp, #8]");                                    // save size argument
    emitter.instruction("str x2, [sp, #16]");                                   // save pad value
    emitter.instruction("ldr x9, [x0]");                                        // x9 = source array length
    emitter.instruction("str x9, [sp, #24]");                                   // save source length

    // -- determine absolute size and pad direction --
    emitter.instruction("cmp x1, #0");                                          // check if size is negative
    emitter.instruction("b.ge __rt_array_pad_positive");                        // if non-negative, pad right
    emitter.instruction("neg x3, x1");                                          // x3 = abs(size) for negative case
    emitter.instruction("cmp x3, #0");                                          // INT64_MIN has no representable magnitude and stays negative here
    emitter.instruction("csel x3, x3, xzr, ge");                                // clamp that wrapped magnitude to zero so no length is ever negative
    emitter.instruction("mov x4, #1");                                          // x4 = 1 (flag: pad left)
    emitter.instruction("b __rt_array_pad_check");                              // continue to size check

    emitter.label("__rt_array_pad_positive");
    emitter.instruction("mov x3, x1");                                          // x3 = abs(size) = size (already positive)
    emitter.instruction("mov x4, #0");                                          // x4 = 0 (flag: pad right)

    // -- check if padding is needed --
    emitter.label("__rt_array_pad_check");
    emitter.instruction("str x3, [sp, #48]");                                   // keep the clamped abs(size) so no later path recomputes it
    emitter.instruction("cmp x3, x9");                                          // compare abs(size) with current length
    emitter.instruction("b.le __rt_array_pad_copy");                            // if abs(size) <= length, just copy
    emitter.instruction("str x4, [sp, #40]");                                   // save pad direction flag

    // -- create new array with capacity = abs(size) --
    emitter.instruction("mov x0, x3");                                          // x0 = capacity = abs(size)
    emitter.instruction("mov x1, #8");                                          // x1 = elem_size = 8 (integers)
    emitter.instruction("bl __rt_array_new");                                   // allocate new array
    emitter.instruction("str x0, [sp, #32]");                                   // save new array ptr

    // -- determine pad count and data offset --
    emitter.instruction("ldr x9, [sp, #24]");                                   // x9 = source length
    emitter.instruction("ldr x4, [sp, #40]");                                   // x4 = pad direction (0=right, 1=left)
    emitter.instruction("ldr x3, [sp, #48]");                                   // x3 = clamped abs(size)
    emitter.instruction("cbz x4, __rt_array_pad_calc_right");                   // pad-right flag = 0 selects the append layout

    // -- pad left: fill pad values first, then copy source --
    emitter.instruction("sub x5, x3, x9");                                      // x5 = pad_count = abs(size) - length
    emitter.instruction("add x10, x0, #24");                                    // x10 = dest data base
    emitter.instruction("ldr x11, [sp, #16]");                                  // x11 = pad value
    emitter.instruction("mov x6, #0");                                          // x6 = i = 0

    emitter.label("__rt_array_pad_fill_left");
    emitter.instruction("cmp x6, x5");                                          // compare i with pad_count
    emitter.instruction("b.ge __rt_array_pad_copy_left");                       // if done padding, copy source data
    emitter.instruction("str x11, [x10, x6, lsl #3]");                          // dest[i] = pad value
    emitter.instruction("add x6, x6, #1");                                      // i += 1
    emitter.instruction("b __rt_array_pad_fill_left");                          // continue loop

    // -- copy source elements after pad values --
    emitter.label("__rt_array_pad_copy_left");
    emitter.instruction("ldr x1, [sp, #0]");                                    // x1 = source array pointer
    emitter.instruction("add x2, x1, #24");                                     // x2 = source data base
    emitter.instruction("mov x7, #0");                                          // x7 = j = 0

    emitter.label("__rt_array_pad_copy_left_loop");
    emitter.instruction("cmp x7, x9");                                          // compare j with source length
    emitter.instruction("b.ge __rt_array_pad_finish");                          // if done, finish up
    emitter.instruction("ldr x8, [x2, x7, lsl #3]");                            // x8 = source[j]
    emitter.instruction("add x12, x5, x7");                                     // x12 = pad_count + j (dest index)
    emitter.instruction("str x8, [x10, x12, lsl #3]");                          // dest[pad_count + j] = source[j]
    emitter.instruction("add x7, x7, #1");                                      // j += 1
    emitter.instruction("b __rt_array_pad_copy_left_loop");                     // continue loop

    // -- pad right: copy source first, then fill pad values --
    emitter.label("__rt_array_pad_calc_right");
    emitter.instruction("sub x5, x3, x9");                                      // x5 = pad_count = size - length
    emitter.instruction("add x10, x0, #24");                                    // x10 = dest data base
    emitter.instruction("ldr x1, [sp, #0]");                                    // x1 = source array pointer
    emitter.instruction("add x2, x1, #24");                                     // x2 = source data base
    emitter.instruction("mov x6, #0");                                          // x6 = i = 0

    emitter.label("__rt_array_pad_copy_right");
    emitter.instruction("cmp x6, x9");                                          // compare i with source length
    emitter.instruction("b.ge __rt_array_pad_fill_right_setup");                // if done copying, start padding
    emitter.instruction("ldr x8, [x2, x6, lsl #3]");                            // x8 = source[i]
    emitter.instruction("str x8, [x10, x6, lsl #3]");                           // dest[i] = source[i]
    emitter.instruction("add x6, x6, #1");                                      // i += 1
    emitter.instruction("b __rt_array_pad_copy_right");                         // continue loop

    emitter.label("__rt_array_pad_fill_right_setup");
    emitter.instruction("ldr x11, [sp, #16]");                                  // x11 = pad value
    emitter.instruction("mov x7, #0");                                          // x7 = j = 0

    emitter.label("__rt_array_pad_fill_right");
    emitter.instruction("cmp x7, x5");                                          // compare j with pad_count
    emitter.instruction("b.ge __rt_array_pad_finish");                          // if done padding, finish up
    emitter.instruction("add x12, x9, x7");                                     // x12 = length + j (dest index after source)
    emitter.instruction("str x11, [x10, x12, lsl #3]");                         // dest[length + j] = pad value
    emitter.instruction("add x7, x7, #1");                                      // j += 1
    emitter.instruction("b __rt_array_pad_fill_right");                         // continue loop

    // -- set total length and return --
    emitter.label("__rt_array_pad_finish");
    emitter.instruction("ldr x0, [sp, #32]");                                   // x0 = new array pointer
    emitter.instruction("ldr x3, [sp, #48]");                                   // x3 = clamped abs(size), never negative
    emitter.instruction("str x3, [x0]");                                        // set array length = abs(size)
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return with x0 = padded array

    // -- no padding needed: just create a copy --
    emitter.label("__rt_array_pad_copy");
    emitter.instruction("mov x0, x9");                                          // x0 = capacity = source length
    emitter.instruction("mov x1, #8");                                          // x1 = elem_size = 8
    emitter.instruction("bl __rt_array_new");                                   // allocate new array
    emitter.instruction("ldr x1, [sp, #0]");                                    // x1 = source array pointer
    emitter.instruction("ldr x9, [sp, #24]");                                   // x9 = source length
    emitter.instruction("add x2, x1, #24");                                     // x2 = source data base
    emitter.instruction("add x3, x0, #24");                                     // x3 = dest data base
    emitter.instruction("mov x4, #0");                                          // x4 = i = 0

    emitter.label("__rt_array_pad_copy_loop");
    emitter.instruction("cmp x4, x9");                                          // compare i with source length
    emitter.instruction("b.ge __rt_array_pad_copy_done");                       // if done, finish
    emitter.instruction("ldr x5, [x2, x4, lsl #3]");                            // x5 = source[i]
    emitter.instruction("str x5, [x3, x4, lsl #3]");                            // dest[i] = source[i]
    emitter.instruction("add x4, x4, #1");                                      // i += 1
    emitter.instruction("b __rt_array_pad_copy_loop");                          // continue loop

    emitter.label("__rt_array_pad_copy_done");
    emitter.instruction("str x9, [x0]");                                        // set array length = source length
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return with x0 = copied array
}

/// Emits the x86_64 Linux variant of `__rt_array_pad` for indexed integer arrays.
/// Uses the System V ABI: rdi = source array pointer, rsi = size (negative = pad left),
/// rdx = pad value; returns padded array pointer in rax.
/// Clobbers caller-saved registers rax, rcx, rdx, r8–r11 and uses rbp as frame base.
fn emit_array_pad_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_pad ---");
    emitter.label_global("__rt_array_pad");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving scalar pad spill slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the source indexed-array pointer, size argument, pad value, and result pointer
    emitter.instruction("sub rsp, 48");                                         // reserve aligned spill slots for the scalar pad bookkeeping while keeping constructor calls 16-byte aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // preserve the source indexed-array pointer across target-length normalization and result-array construction
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // preserve the signed pad-size argument across result-array construction
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // preserve the scalar pad value across result-array construction and copy loops
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the source indexed-array logical length before deriving the target padded length
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // preserve the source indexed-array logical length across constructor calls and copy loops
    emitter.instruction("mov r11, rsi");                                        // seed the absolute target-length scratch register from the signed pad-size argument
    emitter.instruction("cmp r11, 0");                                          // detect whether the caller requested left padding by passing a negative target size
    emitter.instruction("jge __rt_array_pad_abs_ready_x86");                    // skip the absolute-value conversion when the requested target size is already non-negative
    emitter.instruction("neg r11");                                             // convert the negative target size into its absolute padded length
    emitter.instruction("xor eax, eax");                                        // stage a zero for the magnitude that INT64_MIN cannot represent
    emitter.instruction("test r11, r11");                                       // detect the wrapped negation that leaves the magnitude negative
    emitter.instruction("cmovs r11, rax");                                      // clamp that wrapped magnitude to zero so no padded length is ever negative

    emitter.label("__rt_array_pad_abs_ready_x86");
    emitter.instruction("cmp r11, r10");                                        // compare the absolute requested target length against the current source indexed-array length
    emitter.instruction("jg __rt_array_pad_need_padding_x86");                  // continue into the padding path only when the requested target length exceeds the source length
    emitter.instruction("mov r11, r10");                                        // clamp the target padded length to the current source length when no padding is needed

    emitter.label("__rt_array_pad_need_padding_x86");
    emitter.instruction("mov QWORD PTR [rbp - 40], r11");                       // preserve the final target padded length across the result-array constructor call
    emitter.instruction("mov rdi, r11");                                        // pass the final target padded length as the destination indexed-array capacity to the shared constructor
    emitter.instruction("mov rsi, 8");                                          // request 8-byte scalar payload slots for the padded indexed array
    emitter.instruction("call __rt_array_new");                                 // allocate the padded indexed array through the shared x86_64 constructor
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // preserve the padded indexed-array pointer across the scalar copy and fill loops
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // reload the source indexed-array pointer after the constructor clobbered caller-saved registers
    emitter.instruction("lea r8, [r8 + 24]");                                   // compute the first scalar payload slot address in the source indexed array
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload the padded indexed-array pointer before seeding the copy and fill loops
    emitter.instruction("lea r9, [r9 + 24]");                                   // compute the first scalar payload slot address in the padded indexed array
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the source indexed-array logical length before deriving the pad count
    emitter.instruction("mov r11, QWORD PTR [rbp - 40]");                       // reload the final target padded length before deriving the pad count
    emitter.instruction("mov rcx, r11");                                        // seed the pad-count scratch register from the final target padded length
    emitter.instruction("sub rcx, r10");                                        // compute how many scalar pad values must be inserted to reach the target padded length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload the signed pad-size argument before branching between left-padding and right-padding layouts
    emitter.instruction("cmp rdx, 0");                                          // detect whether the requested target size was negative, which means pad on the left
    emitter.instruction("jl __rt_array_pad_left_x86");                          // branch to the left-padding layout when the caller requested a negative target size

    emitter.instruction("xor rdx, rdx");                                        // initialize the source-copy cursor for the right-padding layout at the front of the source indexed array
    emitter.label("__rt_array_pad_copy_right_x86");
    emitter.instruction("cmp rdx, r10");                                        // compare the right-padding source-copy cursor against the source indexed-array logical length
    emitter.instruction("jge __rt_array_pad_fill_right_x86");                   // start appending pad values after every source scalar payload has been copied to the front
    emitter.instruction("mov rax, QWORD PTR [r8 + rdx * 8]");                   // load the current scalar payload from the source indexed array
    emitter.instruction("mov QWORD PTR [r9 + rdx * 8], rax");                   // store that scalar payload into the matching front slot of the padded indexed array
    emitter.instruction("add rdx, 1");                                          // advance the right-padding source-copy cursor after copying one scalar payload
    emitter.instruction("jmp __rt_array_pad_copy_right_x86");                   // continue copying the source prefix into the padded indexed array

    emitter.label("__rt_array_pad_fill_right_x86");
    emitter.instruction("xor rdx, rdx");                                        // initialize the right-padding fill cursor at the first trailing pad slot
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload the scalar pad value before appending it into the padded indexed array
    emitter.label("__rt_array_pad_fill_right_loop_x86");
    emitter.instruction("cmp rdx, rcx");                                        // compare the trailing pad-fill cursor against the computed pad count
    emitter.instruction("jge __rt_array_pad_finish_x86");                       // finish once every trailing scalar pad slot has been written
    emitter.instruction("mov rax, r10");                                        // seed the trailing pad destination index from the source indexed-array logical length
    emitter.instruction("add rax, rdx");                                        // offset the trailing pad destination index by the current pad-fill cursor
    emitter.instruction("mov QWORD PTR [r9 + rax * 8], r11");                   // store the scalar pad value into the current trailing padded slot
    emitter.instruction("add rdx, 1");                                          // advance the trailing pad-fill cursor after writing one scalar pad value
    emitter.instruction("jmp __rt_array_pad_fill_right_loop_x86");              // continue appending trailing scalar pad values until the target length is reached

    emitter.label("__rt_array_pad_left_x86");
    emitter.instruction("xor rdx, rdx");                                        // initialize the left-padding fill cursor at the front of the padded indexed array
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload the scalar pad value before filling the leading pad prefix
    emitter.label("__rt_array_pad_fill_left_loop_x86");
    emitter.instruction("cmp rdx, rcx");                                        // compare the leading pad-fill cursor against the computed pad count
    emitter.instruction("jge __rt_array_pad_copy_left_x86");                    // start copying the source suffix after every leading pad slot has been written
    emitter.instruction("mov QWORD PTR [r9 + rdx * 8], r11");                   // store the scalar pad value into the current leading padded slot
    emitter.instruction("add rdx, 1");                                          // advance the leading pad-fill cursor after writing one scalar pad value
    emitter.instruction("jmp __rt_array_pad_fill_left_loop_x86");               // continue filling the leading pad prefix until the target length is reached

    emitter.label("__rt_array_pad_copy_left_x86");
    emitter.instruction("xor rdx, rdx");                                        // initialize the left-padding source-copy cursor at the front of the source indexed array
    emitter.label("__rt_array_pad_copy_left_loop_x86");
    emitter.instruction("cmp rdx, r10");                                        // compare the left-padding source-copy cursor against the source indexed-array logical length
    emitter.instruction("jge __rt_array_pad_finish_x86");                       // finish once every source scalar payload has been copied after the leading pad prefix
    emitter.instruction("mov rax, QWORD PTR [r8 + rdx * 8]");                   // load the current scalar payload from the source indexed array
    emitter.instruction("mov r11, rcx");                                        // seed the left-padding destination index from the leading pad-count prefix
    emitter.instruction("add r11, rdx");                                        // offset the left-padding destination index by the current source-copy cursor
    emitter.instruction("mov QWORD PTR [r9 + r11 * 8], rax");                   // store the source scalar payload after the leading padded prefix in the padded indexed array
    emitter.instruction("add rdx, 1");                                          // advance the left-padding source-copy cursor after copying one scalar payload
    emitter.instruction("jmp __rt_array_pad_copy_left_loop_x86");               // continue copying the source scalar payloads after the leading pad prefix

    emitter.label("__rt_array_pad_finish_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // reload the padded indexed-array pointer before publishing its final logical length
    emitter.instruction("mov r11, QWORD PTR [rbp - 40]");                       // reload the final target padded length before storing it into the array header
    emitter.instruction("mov QWORD PTR [rax], r11");                            // store the final target padded length as the logical length of the padded indexed array
    emitter.instruction("add rsp, 48");                                         // release the scalar pad spill slots before returning to the caller
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the scalar pad helper completes
    emitter.instruction("ret");                                                 // return the padded indexed-array pointer in rax
}

/// Pads an int-keyed hash of integers and returns an int-keyed hash.
///
/// When `abs(length)` does not exceed the entry count, the result is a shallow copy of
/// the hash, so its keys survive. Padding renumbers the values, which is what PHP does once
/// it actually inserts elements: the padded list is copied into a hash under keys `0..n-1`,
/// so both outcomes have the layout the checker gives `array_pad()` of an int-keyed hash.
fn emit_hash_int_array_pad(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_hash_int_array_pad_x86_64(emitter);
    } else {
        emit_hash_int_array_pad_aarch64(emitter);
    }
}

/// Emits the x86_64 int-keyed hash pad helper.
fn emit_hash_int_array_pad_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_int_array_pad ---");
    emitter.label_global("__rt_hash_int_array_pad");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the hash pad frame
    emitter.instruction("sub rsp, 48");                                         // reserve the hash, length, value, and result slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the source hash
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the requested length
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the pad value
    emitter.instruction("mov rax, rsi");                                        // copy the requested length
    emitter.instruction("test rax, rax");                                       // is the requested length negative?
    emitter.instruction("jns __rt_hash_pad_abs_x");                             // a positive length is already a magnitude
    emitter.instruction("neg rax");                                             // absolute value of a representable negative length
    emitter.instruction("test rax, rax");                                       // INT64_MIN stays negative after negation
    emitter.instruction("jns __rt_hash_pad_abs_x");                             // a positive magnitude can be compared
    emitter.instruction("xor eax, eax");                                        // clamp that unrepresentable magnitude to zero
    emitter.label("__rt_hash_pad_abs_x");
    emitter.instruction("mov rcx, QWORD PTR [rdi]");                            // load the live entry count
    emitter.instruction("cmp rax, rcx");                                        // does the request add any elements?
    emitter.instruction("jg __rt_hash_pad_extract_x");                          // padding renumbers the values first
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the source hash to the shallow clone
    emitter.instruction("call __rt_hash_clone_shallow");                        // copy the hash and its keys
    emitter.instruction("jmp __rt_hash_pad_leave_x");                           // the copy keeps every key and is the result
    emitter.label("__rt_hash_pad_extract_x");
    emitter.instruction("mov rdi, rcx");                                        // pass the entry count as the packed capacity
    emitter.instruction("mov rsi, 8");                                          // integer values occupy one word
    emitter.instruction("call __rt_array_new");                                 // allocate the renumbered value list
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the packed value list
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the source hash
    emitter.instruction("mov r8, QWORD PTR [r10 + 40]");                        // borrow the entry storage
    emitter.instruction("mov r11, QWORD PTR [r10 + 24]");                       // start at the insertion-order head
    emitter.instruction("xor r9, r9");                                          // no values have been copied yet
    emitter.label("__rt_hash_pad_walk_x");
    emitter.instruction("cmp r11, -1");                                         // has the chain ended?
    emitter.instruction("je __rt_hash_pad_walk_done_x");                        // the packed list now holds every value
    emitter.instruction("mov rax, r11");                                        // copy the slot index before scaling
    emitter.instruction("shl rax, 6");                                          // convert the slot to a 64-byte entry offset
    emitter.instruction("add rax, r8");                                         // address the entry
    emitter.instruction("mov rdx, QWORD PTR [rax + 24]");                       // load the integer value
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the packed value list
    emitter.instruction("mov QWORD PTR [rcx + 24 + r9 * 8], rdx");              // store the value at the next packed slot
    emitter.instruction("mov r11, QWORD PTR [rax + 56]");                       // follow the original next link
    emitter.instruction("add r9, 1");                                           // count the copied value
    emitter.instruction("jmp __rt_hash_pad_walk_x");                            // continue until the chain ends
    emitter.label("__rt_hash_pad_walk_done_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the packed value list
    emitter.instruction("mov QWORD PTR [rax], r9");                             // publish how many values were copied
    emitter.instruction("mov rdi, rax");                                        // pass the renumbered list
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the original requested length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // pass the pad value
    emitter.instruction("call __rt_array_pad");                                 // pad the renumbered list
    emitter.instruction("mov r11, rax");                                        // keep the padded list across the source release
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // x86 decref reads the extracted list from rax
    emitter.instruction("mov QWORD PTR [rbp - 32], r11");                       // save the padded list
    emitter.instruction("call __rt_decref_array");                              // release the extracted list now that its values were copied
    emitter.instruction("mov edi, 16");                                         // initial capacity of the hash that receives the padded list
    emitter.instruction("mov esi, 7");                                          // runtime tag 7 = mixed, the same seed ArrayToHash uses
    emitter.instruction("call __rt_hash_new");                                  // allocate the empty union operand
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the empty hash for its release
    emitter.instruction("mov rsi, rax");                                        // pass the empty hash as the right union operand
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // pass the padded list as the left union operand
    emitter.instruction("call __rt_array_hash_union");                          // copy the padded values under keys 0..n-1
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // save the result hash across the releases
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // x86 decref reads the empty union operand from rax
    emitter.instruction("call __rt_decref_hash");                               // the union borrowed it, so release it now
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // x86 decref reads the padded list from rax
    emitter.instruction("call __rt_decref_array");                              // the union copied its values, so release it now
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // return the int-keyed result hash
    emitter.label("__rt_hash_pad_leave_x");
    emitter.instruction("add rsp, 48");                                         // release the hash pad frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the int-keyed hash in rax
}

/// Emits the AArch64 int-keyed hash pad helper.
fn emit_hash_int_array_pad_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_int_array_pad ---");
    emitter.label_global("__rt_hash_int_array_pad");
    emitter.instruction("sub sp, sp, #80");                                     // allocate the hash pad frame
    emitter.instruction("stp x29, x30, [sp, #64]");                             // preserve frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the hash pad frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the source hash
    emitter.instruction("str x1, [sp, #8]");                                    // save the requested length
    emitter.instruction("str x2, [sp, #16]");                                   // save the pad value
    emitter.instruction("cmp x1, #0");                                          // is the requested length negative?
    emitter.instruction("b.ge __rt_hash_pad_abs");                              // a positive length is already a magnitude
    emitter.instruction("neg x3, x1");                                          // absolute value of a representable negative length
    emitter.instruction("cmp x3, #0");                                          // INT64_MIN stays negative after negation
    emitter.instruction("csel x3, x3, xzr, ge");                                // clamp that unrepresentable magnitude to zero
    emitter.instruction("b __rt_hash_pad_cmp");                                 // compare the magnitude with the entry count
    emitter.label("__rt_hash_pad_abs");
    emitter.instruction("mov x3, x1");                                          // the positive length is the magnitude
    emitter.label("__rt_hash_pad_cmp");
    emitter.instruction("ldr x9, [x0]");                                        // load the live entry count
    emitter.instruction("cmp x3, x9");                                          // does the request add any elements?
    emitter.instruction("b.gt __rt_hash_pad_extract");                          // padding renumbers the values first
    emitter.instruction("ldr x0, [sp, #0]");                                    // pass the source hash to the shallow clone
    emitter.instruction("bl __rt_hash_clone_shallow");                          // copy the hash and its keys
    emitter.instruction("b __rt_hash_pad_leave");                               // the copy keeps every key and is the result
    emitter.label("__rt_hash_pad_extract");
    emitter.instruction("mov x0, x9");                                          // pass the entry count as the packed capacity
    emitter.instruction("mov x1, #8");                                          // integer values occupy one word
    emitter.instruction("bl __rt_array_new");                                   // allocate the renumbered value list
    emitter.instruction("str x0, [sp, #24]");                                   // save the packed value list
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the source hash
    emitter.instruction("ldr x11, [x10, #40]");                                 // borrow the entry storage
    emitter.instruction("ldr x12, [x10, #24]");                                 // start at the insertion-order head
    emitter.instruction("mov x13, #0");                                         // no values have been copied yet
    emitter.label("__rt_hash_pad_walk");
    emitter.instruction("cmn x12, #1");                                         // has the chain ended?
    emitter.instruction("b.eq __rt_hash_pad_walk_done");                        // the packed list now holds every value
    emitter.instruction("add x14, x11, x12, lsl #6");                           // address the entry
    emitter.instruction("ldr x15, [x14, #24]");                                 // load the integer value
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the packed value list
    emitter.instruction("add x16, x0, #24");                                    // address its payload
    emitter.instruction("str x15, [x16, x13, lsl #3]");                         // store the value at the next packed slot
    emitter.instruction("ldr x12, [x14, #56]");                                 // follow the original next link
    emitter.instruction("add x13, x13, #1");                                    // count the copied value
    emitter.instruction("b __rt_hash_pad_walk");                                // continue until the chain ends
    emitter.label("__rt_hash_pad_walk_done");
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the packed value list
    emitter.instruction("str x13, [x0]");                                       // publish how many values were copied
    emitter.instruction("ldr x1, [sp, #8]");                                    // pass the original requested length
    emitter.instruction("ldr x2, [sp, #16]");                                   // pass the pad value
    emitter.instruction("bl __rt_array_pad");                                   // pad the renumbered list
    emitter.instruction("str x0, [sp, #32]");                                   // save the padded list
    emitter.instruction("ldr x0, [sp, #24]");                                   // the extracted list is still owned by this helper
    emitter.instruction("bl __rt_decref_array");                                // release the extracted list now that its values were copied
    emitter.instruction("mov x0, #16");                                         // initial capacity of the hash that receives the padded list
    emitter.instruction("mov x1, #7");                                          // runtime tag 7 = mixed, the same seed ArrayToHash uses
    emitter.instruction("bl __rt_hash_new");                                    // allocate the empty union operand
    emitter.instruction("str x0, [sp, #40]");                                   // save the empty hash for its release
    emitter.instruction("mov x1, x0");                                          // pass the empty hash as the right union operand
    emitter.instruction("ldr x0, [sp, #32]");                                   // pass the padded list as the left union operand
    emitter.instruction("bl __rt_array_hash_union");                            // copy the padded values under keys 0..n-1
    emitter.instruction("str x0, [sp, #48]");                                   // save the result hash across the releases
    emitter.instruction("ldr x0, [sp, #40]");                                   // reload the empty union operand
    emitter.instruction("bl __rt_decref_hash");                                 // the union borrowed it, so release it now
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the padded list
    emitter.instruction("bl __rt_decref_array");                                // the union copied its values, so release it now
    emitter.instruction("ldr x0, [sp, #48]");                                   // return the int-keyed result hash
    emitter.label("__rt_hash_pad_leave");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the hash pad frame
    emitter.instruction("ret");                                                 // return the int-keyed hash in x0
}
