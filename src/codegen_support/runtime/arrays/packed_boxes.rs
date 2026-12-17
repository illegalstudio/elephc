//! Purpose:
//! Emits `__rt_packed_box_layout` and `__rt_array_merge_packed`: the shared guard that decides
//! whether a boxed `array` operand is a plain packed list, and the first native merge built on it.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//! - `crate::codegen::lower_inst::builtins::arrays::lower_array_merge_packed()` for the internal
//!   `__elephc_array_merge_packed()` builtin the gradual `array_merge()` prelude opens with.
//!
//! Key details:
//! - A gradual `array` operand reaches the preludes as a boxed Mixed cell. Their PHP loops box every
//!   element into a Mixed cell and retire it again, which costs about ten times the native copy
//!   (3205M against 324M instructions retired for 2000 `$acc = array_merge($acc, [$i])` steps).
//! - `__rt_packed_box_layout` is the guard: it answers the payload, the element layout (the array
//!   header's value_type) and the length of a box that holds an indexed array, and answers 0 for
//!   anything else (null, scalar, hash, object). Other builtins wire in through it.
//! - `__rt_array_merge_packed` takes two boxes and returns the merged boxed list, or 0 when the
//!   native copy would not match the prelude: an operand that is not a packed list, two non-empty
//!   lists of different layouts, or a list of boxed Mixed slots that holds a reference cell (the
//!   prelude's loop dereferences those, the native copy would keep them). An empty list adopts the
//!   other operand's layout. The helper is picked by the layout exactly as `lower_array_merge`
//!   picks it by element type: strings use 16-byte slots, refcounted payloads are retained, every
//!   other layout copies eight raw bytes.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// packed_box_layout: classify a boxed value as a packed list.
/// Input:  x0 / rax = boxed Mixed pointer (may be null)
/// Output: x0 / rax = indexed-array payload, or 0 when the box does not hold one
///         x1 / rdx = the array header's value_type tag
///         x2 / rcx = the list length
pub fn emit_packed_box_layout(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_packed_box_layout_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: packed_box_layout ---");
    emitter.label_global("__rt_packed_box_layout");
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // preserve the frame pointer and return address across the unbox call
    emitter.instruction("bl __rt_mixed_unbox");                                 // peel the box: x0 = runtime tag, x1 = payload
    emitter.instruction("cmp x0, #4");                                          // only the indexed-array tag can hold a packed list
    emitter.instruction("b.ne __rt_packed_box_layout_none");                    // scalars, strings, hashes and objects are not lists
    emitter.instruction("cbz x1, __rt_packed_box_layout_none");                 // a null payload holds nothing
    emitter.instruction("ldr x9, [x1, #-8]");                                   // load the uniform heap-kind header word
    emitter.instruction("and x10, x9, #0xff");                                  // isolate the low-byte heap kind
    emitter.instruction("cmp x10, #2");                                         // is the payload really an indexed array?
    emitter.instruction("b.ne __rt_packed_box_layout_none");                    // any other kind is not a packed list
    emitter.instruction("lsr x9, x9, #8");                                      // move the value_type tag into the low bits
    emitter.instruction("and x9, x9, #0x7f");                                   // isolate the value_type tag without the persistent COW flag (bit 15)
    emitter.instruction("ldr x2, [x1]");                                        // x2 = list length
    emitter.instruction("mov x0, x1");                                          // x0 = the array payload
    emitter.instruction("mov x1, x9");                                          // x1 = the element layout
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the frame pointer and return address
    emitter.instruction("ret");                                                 // return the payload, layout and length
    emitter.label("__rt_packed_box_layout_none");
    emitter.instruction("mov x0, #0");                                          // not a packed list
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the frame pointer and return address
    emitter.instruction("ret");                                                 // return the refusal
}

/// x86_64 Linux-specific implementation of `__rt_packed_box_layout`.
fn emit_packed_box_layout_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: packed_box_layout ---");
    emitter.label_global("__rt_packed_box_layout");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // keep the stack 16-byte aligned for the unbox call
    emitter.instruction("call __rt_mixed_unbox");                               // peel the box: rax = runtime tag, rdi = payload
    emitter.instruction("cmp rax, 4");                                          // only the indexed-array tag can hold a packed list
    emitter.instruction("jne __rt_packed_box_layout_none");                     // scalars, strings, hashes and objects are not lists
    emitter.instruction("test rdi, rdi");                                       // a null payload holds nothing
    emitter.instruction("jz __rt_packed_box_layout_none");                      // refuse it
    emitter.instruction("mov r10, QWORD PTR [rdi - 8]");                        // load the uniform heap-kind header word
    emitter.instruction("movzx r11d, r10b");                                    // isolate the low-byte heap kind
    emitter.instruction("cmp r11d, 2");                                         // is the payload really an indexed array?
    emitter.instruction("jne __rt_packed_box_layout_none");                     // any other kind is not a packed list
    emitter.instruction("shr r10, 8");                                          // move the value_type tag into the low bits
    emitter.instruction("and r10d, 0x7f");                                      // drop the persistent COW flag (bit 15 of the kind word)
    emitter.instruction("movzx edx, r10b");                                     // rdx = the value_type tag
    emitter.instruction("mov rcx, QWORD PTR [rdi]");                            // rcx = list length
    emitter.instruction("mov rax, rdi");                                        // rax = the array payload
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the payload, layout and length
    emitter.label("__rt_packed_box_layout_none");
    emitter.instruction("xor eax, eax");                                        // not a packed list
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the refusal
}

/// array_merge_packed: merge two boxed packed lists natively.
/// Input:  x0 / rdi = first boxed operand, x1 / rsi = second boxed operand
/// Output: x0 / rax = owned boxed merged list, or 0 when the operands need the PHP prelude
pub fn emit_array_merge_packed(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_merge_packed_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_merge_packed ---");
    emitter.label_global("__rt_array_merge_packed");
    // -- frame: [0] box2, [8] payload1, [16] layout, [24] length1, [32] payload2 --
    emitter.instruction("sub sp, sp, #80");                                     // allocate the helper's spill frame
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // set up the new frame pointer
    emitter.instruction("str x1, [sp]");                                        // keep the second box across the first classification
    emitter.instruction("bl __rt_packed_box_layout");                           // classify the first operand
    emitter.instruction("cbz x0, __rt_array_merge_packed_fail");                // not a packed list: the prelude decides
    emitter.instruction("str x0, [sp, #8]");                                    // keep the first payload
    emitter.instruction("str x1, [sp, #16]");                                   // keep the first layout
    emitter.instruction("str x2, [sp, #24]");                                   // keep the first length
    emitter.instruction("ldr x0, [sp]");                                        // reload the second box
    emitter.instruction("bl __rt_packed_box_layout");                           // classify the second operand
    emitter.instruction("cbz x0, __rt_array_merge_packed_fail");                // not a packed list: the prelude decides
    emitter.instruction("str x0, [sp, #32]");                                   // keep the second payload
    emitter.instruction("ldr x9, [sp, #16]");                                   // x9 = first layout
    emitter.instruction("ldr x10, [sp, #24]");                                  // x10 = first length
    emitter.instruction("cmp x9, x1");                                          // do both lists share one layout?
    emitter.instruction("b.eq __rt_array_merge_packed_layout");                 // yes: that layout selects the helper
    emitter.instruction("cbz x10, __rt_array_merge_packed_take_second");        // an empty first list adopts the second layout
    emitter.instruction("cbnz x2, __rt_array_merge_packed_fail");               // two non-empty lists of different layouts need the prelude
    emitter.instruction("b __rt_array_merge_packed_layout");                    // an empty second list keeps the first layout
    emitter.label("__rt_array_merge_packed_take_second");
    emitter.instruction("mov x9, x1");                                          // adopt the second operand's layout
    emitter.label("__rt_array_merge_packed_layout");
    emitter.instruction("str x9, [sp, #16]");                                   // keep the layout the result is stamped with
    emitter.instruction("cmp x9, #7");                                          // boxed Mixed slots may hold reference cells
    emitter.instruction("b.ne __rt_array_merge_packed_select");                 // every other layout holds plain values
    emitter.instruction("ldr x0, [sp, #8]");                                    // first payload
    emitter.instruction("bl __rt_array_has_refs");                              // does it hold a reference cell?
    emitter.instruction("cbnz x0, __rt_array_merge_packed_fail");               // the prelude dereferences them: leave it to the prelude
    emitter.instruction("ldr x0, [sp, #32]");                                   // second payload
    emitter.instruction("bl __rt_array_has_refs");                              // does it hold a reference cell?
    emitter.instruction("cbnz x0, __rt_array_merge_packed_fail");               // the prelude dereferences them: leave it to the prelude
    emitter.label("__rt_array_merge_packed_select");
    emitter.instruction("ldr x9, [sp, #16]");                                   // x9 = layout
    emitter.instruction("ldr x0, [sp, #8]");                                    // first payload as the helper's first operand
    emitter.instruction("ldr x1, [sp, #32]");                                   // second payload as the helper's second operand
    emitter.instruction("cmp x9, #1");                                          // string slots are sixteen bytes wide
    emitter.instruction("b.eq __rt_array_merge_packed_str");                    // use the string helper
    emitter.instruction("cmp x9, #4");                                          // nested indexed arrays are refcounted
    emitter.instruction("b.eq __rt_array_merge_packed_refcounted");             // retain each payload
    emitter.instruction("cmp x9, #5");                                          // nested hashes are refcounted
    emitter.instruction("b.eq __rt_array_merge_packed_refcounted");             // retain each payload
    emitter.instruction("cmp x9, #6");                                          // objects are refcounted
    emitter.instruction("b.eq __rt_array_merge_packed_refcounted");             // retain each payload
    emitter.instruction("cmp x9, #7");                                          // boxed Mixed cells are refcounted
    emitter.instruction("b.eq __rt_array_merge_packed_refcounted");             // retain each payload
    emitter.instruction("cmp x9, #10");                                         // callable descriptors are refcounted
    emitter.instruction("b.eq __rt_array_merge_packed_refcounted");             // retain each payload
    emitter.instruction("bl __rt_array_merge");                                 // eight raw bytes per slot
    emitter.instruction("b __rt_array_merge_packed_stamp");                     // stamp and box the result
    emitter.label("__rt_array_merge_packed_str");
    emitter.instruction("bl __rt_array_merge_str");                             // copy sixteen-byte string slots
    emitter.instruction("b __rt_array_merge_packed_stamp");                     // stamp and box the result
    emitter.label("__rt_array_merge_packed_refcounted");
    emitter.instruction("bl __rt_array_merge_refcounted");                      // copy and retain the payloads
    emitter.label("__rt_array_merge_packed_stamp");
    emitter.instruction("ldr x9, [sp, #16]");                                   // x9 = layout
    emitter.instruction("ldr x10, [x0, #-8]");                                  // load the packed array kind word of the result
    emitter.instruction("mov x11, #0x80ff");                                    // keep the indexed-array kind and persistent COW flag
    emitter.instruction("and x10, x10, x11");                                   // drop the stale value_type tag
    emitter.instruction("lsl x9, x9, #8");                                      // move the layout into the value_type byte lane
    emitter.instruction("orr x10, x10, x9");                                    // combine the heap kind with the layout
    emitter.instruction("str x10, [x0, #-8]");                                  // stamp the result so readers see the elements' layout
    emitter.instruction("str x0, [sp, #8]");                                    // keep the owned list while boxing it
    emitter.instruction("bl __rt_mixed_from_array_kind");                       // box it (the box retains the list)
    emitter.instruction("str x0, [sp, #16]");                                   // keep the box
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the owned list
    emitter.instruction("bl __rt_decref_array");                                // release the original owner: the box holds the list now
    emitter.instruction("ldr x0, [sp, #16]");                                   // return the owned box
    emitter.instruction("b __rt_array_merge_packed_done");                      // leave through the common epilogue
    emitter.label("__rt_array_merge_packed_fail");
    emitter.instruction("mov x0, #0");                                          // ask the caller for the PHP prelude
    emitter.label("__rt_array_merge_packed_done");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the spill frame
    emitter.instruction("ret");                                                 // return the box or 0
}

/// x86_64 Linux-specific implementation of `__rt_array_merge_packed`.
/// Takes the boxes in rdi (first) and rsi (second), returns the box (or 0) in rax.
fn emit_array_merge_packed_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_merge_packed ---");
    emitter.label_global("__rt_array_merge_packed");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the spill slots
    emitter.instruction("sub rsp, 48");                                         // [rbp-8] box2, [rbp-16] payload1, [rbp-24] layout, [rbp-32] length1, [rbp-40] payload2
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // keep the second box across the first classification
    emitter.instruction("mov rax, rdi");                                        // the classifier takes the box in rax
    emitter.instruction("call __rt_packed_box_layout");                         // classify the first operand
    emitter.instruction("test rax, rax");                                       // a packed list answers its payload
    emitter.instruction("jz __rt_array_merge_packed_fail");                     // not a packed list: the prelude decides
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // keep the first payload
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // keep the first layout
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // keep the first length
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the second box
    emitter.instruction("call __rt_packed_box_layout");                         // classify the second operand
    emitter.instruction("test rax, rax");                                       // a packed list answers its payload
    emitter.instruction("jz __rt_array_merge_packed_fail");                     // not a packed list: the prelude decides
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // keep the second payload
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // r8 = first layout
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // r9 = first length
    emitter.instruction("cmp r8, rdx");                                         // do both lists share one layout?
    emitter.instruction("je __rt_array_merge_packed_layout");                   // yes: that layout selects the helper
    emitter.instruction("test r9, r9");                                         // is the first list empty?
    emitter.instruction("jz __rt_array_merge_packed_take_second");              // an empty first list adopts the second layout
    emitter.instruction("test rcx, rcx");                                       // is the second list empty?
    emitter.instruction("jnz __rt_array_merge_packed_fail");                    // two non-empty lists of different layouts need the prelude
    emitter.instruction("jmp __rt_array_merge_packed_layout");                  // an empty second list keeps the first layout
    emitter.label("__rt_array_merge_packed_take_second");
    emitter.instruction("mov r8, rdx");                                         // adopt the second operand's layout
    emitter.label("__rt_array_merge_packed_layout");
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // keep the layout the result is stamped with
    emitter.instruction("cmp r8, 7");                                           // boxed Mixed slots may hold reference cells
    emitter.instruction("jne __rt_array_merge_packed_select");                  // every other layout holds plain values
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // first payload
    emitter.instruction("call __rt_array_has_refs");                            // does it hold a reference cell?
    emitter.instruction("test rax, rax");                                       // nonzero means yes
    emitter.instruction("jnz __rt_array_merge_packed_fail");                    // the prelude dereferences them: leave it to the prelude
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // second payload
    emitter.instruction("call __rt_array_has_refs");                            // does it hold a reference cell?
    emitter.instruction("test rax, rax");                                       // nonzero means yes
    emitter.instruction("jnz __rt_array_merge_packed_fail");                    // the prelude dereferences them: leave it to the prelude
    emitter.label("__rt_array_merge_packed_select");
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // r8 = layout
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // first payload as the helper's first operand
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // second payload as the helper's second operand
    emitter.instruction("cmp r8, 1");                                           // string slots are sixteen bytes wide
    emitter.instruction("je __rt_array_merge_packed_str");                      // use the string helper
    emitter.instruction("cmp r8, 4");                                           // nested indexed arrays are refcounted
    emitter.instruction("je __rt_array_merge_packed_refcounted");               // retain each payload
    emitter.instruction("cmp r8, 5");                                           // nested hashes are refcounted
    emitter.instruction("je __rt_array_merge_packed_refcounted");               // retain each payload
    emitter.instruction("cmp r8, 6");                                           // objects are refcounted
    emitter.instruction("je __rt_array_merge_packed_refcounted");               // retain each payload
    emitter.instruction("cmp r8, 7");                                           // boxed Mixed cells are refcounted
    emitter.instruction("je __rt_array_merge_packed_refcounted");               // retain each payload
    emitter.instruction("cmp r8, 10");                                          // callable descriptors are refcounted
    emitter.instruction("je __rt_array_merge_packed_refcounted");               // retain each payload
    emitter.instruction("call __rt_array_merge");                               // eight raw bytes per slot
    emitter.instruction("jmp __rt_array_merge_packed_stamp");                   // stamp and box the result
    emitter.label("__rt_array_merge_packed_str");
    emitter.instruction("call __rt_array_merge_str");                           // copy sixteen-byte string slots
    emitter.instruction("jmp __rt_array_merge_packed_stamp");                   // stamp and box the result
    emitter.label("__rt_array_merge_packed_refcounted");
    emitter.instruction("call __rt_array_merge_refcounted");                    // copy and retain the payloads
    emitter.label("__rt_array_merge_packed_stamp");
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // r8 = layout
    emitter.instruction("shl r8, 8");                                           // move the layout into the value_type byte lane
    emitter.instruction("and DWORD PTR [rax - 8], 0x80ff");                     // keep the indexed-array kind and persistent COW flag
    emitter.instruction("or DWORD PTR [rax - 8], r8d");                         // stamp the result so readers see the elements' layout
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // keep the owned list while boxing it
    emitter.instruction("call __rt_mixed_from_array_kind");                     // box it (the box retains the list)
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the box
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the owned list
    emitter.instruction("call __rt_decref_array");                              // release the original owner: the box holds the list now
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the owned box
    emitter.instruction("jmp __rt_array_merge_packed_done");                    // leave through the common epilogue
    emitter.label("__rt_array_merge_packed_fail");
    emitter.instruction("xor eax, eax");                                        // ask the caller for the PHP prelude
    emitter.label("__rt_array_merge_packed_done");
    emitter.instruction("add rsp, 48");                                         // release the spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the box or 0
}

/// array_pad_packed: pad a boxed packed list natively.
/// Input:  x0 / rdi = boxed list operand, x1 / rsi = `$length`, x2 / rdx = boxed pad value
/// Output: x0 / rax = owned boxed padded list, or 0 when the operands need the PHP prelude
///
/// The pad value must have the list's own layout (an int onto an int list, a float onto a float
/// list, a bool, a nested array/hash/object onto the matching refcounted list); a Mixed-slot list
/// takes the value's box as the slot and refuses a list holding a reference cell. Strings and
/// every mismatch go to the prelude. The padding itself is the typed `array_pad` copy, so the
/// per-layout fill is that one routine.
pub fn emit_array_pad_packed(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_pad_packed_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_pad_packed ---");
    emitter.label_global("__rt_array_pad_packed");
    // -- frame: [0] value box, [8] payload, [16] layout, [24] length, [32] pad payload --
    emitter.instruction("sub sp, sp, #64");                                     // allocate the helper's spill frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // set up the new frame pointer
    emitter.instruction("str x2, [sp]");                                        // keep the pad value box
    emitter.instruction("str x1, [sp, #24]");                                   // keep the requested length
    emitter.instruction("bl __rt_packed_box_layout");                           // classify the list operand
    emitter.instruction("cbz x0, __rt_array_pad_packed_fail");                  // not a packed list: the prelude decides
    emitter.instruction("str x0, [sp, #8]");                                    // keep the list payload
    emitter.instruction("str x1, [sp, #16]");                                   // keep the list layout
    emitter.instruction("cmp x1, #7");                                          // boxed Mixed slots take the value's box as the slot
    emitter.instruction("b.eq __rt_array_pad_packed_boxed");                    // check for reference cells instead of a tag
    emitter.instruction("cmp x1, #1");                                          // string slots have no native pad helper
    emitter.instruction("b.eq __rt_array_pad_packed_fail");                     // the prelude pads them
    emitter.instruction("ldr x0, [sp]");                                        // the pad value box
    emitter.instruction("bl __rt_mixed_unbox");                                 // peel it: x0 = runtime tag, x1 = payload
    emitter.instruction("ldr x9, [sp, #16]");                                   // x9 = list layout
    emitter.instruction("cmp x0, x9");                                          // does the value have the list's layout?
    emitter.instruction("b.ne __rt_array_pad_packed_fail");                     // a value of another kind needs the prelude
    emitter.instruction("str x1, [sp, #32]");                                   // keep the pad payload
    emitter.instruction("b __rt_array_pad_packed_select");                      // choose the helper
    emitter.label("__rt_array_pad_packed_boxed");
    emitter.instruction("ldr x0, [sp, #8]");                                    // the list payload
    emitter.instruction("bl __rt_array_has_refs");                              // does it hold a reference cell?
    emitter.instruction("cbnz x0, __rt_array_pad_packed_fail");                 // the prelude dereferences them: leave it to the prelude
    emitter.instruction("ldr x9, [sp]");                                        // the pad value box is the slot payload
    emitter.instruction("str x9, [sp, #32]");                                   // keep it
    emitter.label("__rt_array_pad_packed_select");
    emitter.instruction("ldr x9, [sp, #16]");                                   // x9 = layout
    emitter.instruction("ldr x0, [sp, #8]");                                    // list payload
    emitter.instruction("ldr x1, [sp, #24]");                                   // requested length
    emitter.instruction("ldr x2, [sp, #32]");                                   // pad payload
    emitter.instruction("cmp x9, #4");                                          // nested indexed arrays are refcounted
    emitter.instruction("b.eq __rt_array_pad_packed_refcounted");               // retain the pad payload
    emitter.instruction("cmp x9, #5");                                          // nested hashes are refcounted
    emitter.instruction("b.eq __rt_array_pad_packed_refcounted");               // retain the pad payload
    emitter.instruction("cmp x9, #6");                                          // objects are refcounted
    emitter.instruction("b.eq __rt_array_pad_packed_refcounted");               // retain the pad payload
    emitter.instruction("cmp x9, #7");                                          // boxed Mixed cells are refcounted
    emitter.instruction("b.eq __rt_array_pad_packed_refcounted");               // retain the pad payload
    emitter.instruction("cmp x9, #3");                                          // booleans are eight raw bytes
    emitter.instruction("b.eq __rt_array_pad_packed_raw");                      // plain copy
    emitter.instruction("cmp x9, #2");                                          // floats are eight raw bytes
    emitter.instruction("b.eq __rt_array_pad_packed_raw");                      // plain copy
    emitter.instruction("cbnz x9, __rt_array_pad_packed_fail");                 // any other non-int layout needs the prelude
    emitter.label("__rt_array_pad_packed_raw");
    emitter.instruction("bl __rt_array_pad");                                   // eight raw bytes per slot
    emitter.instruction("b __rt_array_pad_packed_stamp");                       // stamp and box the result
    emitter.label("__rt_array_pad_packed_refcounted");
    emitter.instruction("bl __rt_array_pad_refcounted");                        // copy and retain the payloads
    emitter.label("__rt_array_pad_packed_stamp");
    emitter.instruction("ldr x9, [sp, #16]");                                   // x9 = layout
    emitter.instruction("ldr x10, [x0, #-8]");                                  // load the packed array kind word of the result
    emitter.instruction("mov x11, #0x80ff");                                    // keep the indexed-array kind and persistent COW flag
    emitter.instruction("and x10, x10, x11");                                   // drop the stale value_type tag
    emitter.instruction("lsl x9, x9, #8");                                      // move the layout into the value_type byte lane
    emitter.instruction("orr x10, x10, x9");                                    // combine the heap kind with the layout
    emitter.instruction("str x10, [x0, #-8]");                                  // stamp the result so readers see the elements' layout
    emitter.instruction("str x0, [sp, #8]");                                    // keep the owned list while boxing it
    emitter.instruction("bl __rt_mixed_from_array_kind");                       // box it (the box retains the list)
    emitter.instruction("str x0, [sp, #16]");                                   // keep the box
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the owned list
    emitter.instruction("bl __rt_decref_array");                                // release the original owner: the box holds the list now
    emitter.instruction("ldr x0, [sp, #16]");                                   // return the owned box
    emitter.instruction("b __rt_array_pad_packed_done");                        // leave through the common epilogue
    emitter.label("__rt_array_pad_packed_fail");
    emitter.instruction("mov x0, #0");                                          // ask the caller for the PHP prelude
    emitter.label("__rt_array_pad_packed_done");
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the spill frame
    emitter.instruction("ret");                                                 // return the box or 0
}

/// x86_64 Linux-specific implementation of `__rt_array_pad_packed`.
/// Takes the list box in rdi, `$length` in rsi and the pad value box in rdx; returns the box (or 0) in rax.
fn emit_array_pad_packed_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_pad_packed ---");
    emitter.label_global("__rt_array_pad_packed");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the spill slots
    emitter.instruction("sub rsp, 48");                                         // [rbp-8] value box, [rbp-16] payload, [rbp-24] layout, [rbp-32] length, [rbp-40] pad payload
    emitter.instruction("mov QWORD PTR [rbp - 8], rdx");                        // keep the pad value box
    emitter.instruction("mov QWORD PTR [rbp - 32], rsi");                       // keep the requested length
    emitter.instruction("mov rax, rdi");                                        // the classifier takes the box in rax
    emitter.instruction("call __rt_packed_box_layout");                         // classify the list operand
    emitter.instruction("test rax, rax");                                       // a packed list answers its payload
    emitter.instruction("jz __rt_array_pad_packed_fail");                       // not a packed list: the prelude decides
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // keep the list payload
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // keep the list layout
    emitter.instruction("cmp rdx, 7");                                          // boxed Mixed slots take the value's box as the slot
    emitter.instruction("je __rt_array_pad_packed_boxed");                      // check for reference cells instead of a tag
    emitter.instruction("cmp rdx, 1");                                          // string slots have no native pad helper
    emitter.instruction("je __rt_array_pad_packed_fail");                       // the prelude pads them
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the pad value box
    emitter.instruction("call __rt_mixed_unbox");                               // peel it: rax = runtime tag, rdi = payload
    emitter.instruction("cmp rax, QWORD PTR [rbp - 24]");                       // does the value have the list's layout?
    emitter.instruction("jne __rt_array_pad_packed_fail");                      // a value of another kind needs the prelude
    emitter.instruction("mov QWORD PTR [rbp - 40], rdi");                       // keep the pad payload
    emitter.instruction("jmp __rt_array_pad_packed_select");                    // choose the helper
    emitter.label("__rt_array_pad_packed_boxed");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // the list payload
    emitter.instruction("call __rt_array_has_refs");                            // does it hold a reference cell?
    emitter.instruction("test rax, rax");                                       // nonzero means yes
    emitter.instruction("jnz __rt_array_pad_packed_fail");                      // the prelude dereferences them: leave it to the prelude
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the pad value box is the slot payload
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // keep it
    emitter.label("__rt_array_pad_packed_select");
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // r8 = layout
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // list payload
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // requested length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // pad payload
    emitter.instruction("cmp r8, 4");                                           // nested indexed arrays are refcounted
    emitter.instruction("je __rt_array_pad_packed_refcounted");                 // retain the pad payload
    emitter.instruction("cmp r8, 5");                                           // nested hashes are refcounted
    emitter.instruction("je __rt_array_pad_packed_refcounted");                 // retain the pad payload
    emitter.instruction("cmp r8, 6");                                           // objects are refcounted
    emitter.instruction("je __rt_array_pad_packed_refcounted");                 // retain the pad payload
    emitter.instruction("cmp r8, 7");                                           // boxed Mixed cells are refcounted
    emitter.instruction("je __rt_array_pad_packed_refcounted");                 // retain the pad payload
    emitter.instruction("cmp r8, 3");                                           // booleans are eight raw bytes
    emitter.instruction("je __rt_array_pad_packed_raw");                        // plain copy
    emitter.instruction("cmp r8, 2");                                           // floats are eight raw bytes
    emitter.instruction("je __rt_array_pad_packed_raw");                        // plain copy
    emitter.instruction("test r8, r8");                                         // integers are eight raw bytes
    emitter.instruction("jnz __rt_array_pad_packed_fail");                      // any other layout needs the prelude
    emitter.label("__rt_array_pad_packed_raw");
    emitter.instruction("call __rt_array_pad");                                 // eight raw bytes per slot
    emitter.instruction("jmp __rt_array_pad_packed_stamp");                     // stamp and box the result
    emitter.label("__rt_array_pad_packed_refcounted");
    emitter.instruction("call __rt_array_pad_refcounted");                      // copy and retain the payloads
    emitter.label("__rt_array_pad_packed_stamp");
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // r8 = layout
    emitter.instruction("shl r8, 8");                                           // move the layout into the value_type byte lane
    emitter.instruction("and DWORD PTR [rax - 8], 0x80ff");                     // keep the indexed-array kind and persistent COW flag
    emitter.instruction("or DWORD PTR [rax - 8], r8d");                         // stamp the result so readers see the elements' layout
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // keep the owned list while boxing it
    emitter.instruction("call __rt_mixed_from_array_kind");                     // box it (the box retains the list)
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the box
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the owned list
    emitter.instruction("call __rt_decref_array");                              // release the original owner: the box holds the list now
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the owned box
    emitter.instruction("jmp __rt_array_pad_packed_done");                      // leave through the common epilogue
    emitter.label("__rt_array_pad_packed_fail");
    emitter.instruction("xor eax, eax");                                        // ask the caller for the PHP prelude
    emitter.label("__rt_array_pad_packed_done");
    emitter.instruction("add rsp, 48");                                         // release the spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the box or 0
}
