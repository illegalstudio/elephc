//! Purpose:
//! Emits the `__rt_array_intersect_hash` runtime helper for `array_intersect()` over
//! associative arrays, preserving the first operand's keys.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - PHP compares values by their string cast, not by storage tag. Each first-operand value is
//!   boxed once and cast to a string, then compared against every second-operand value cast the
//!   same way.
//! - The result is an independently owned hash: kept string values are persisted, heap-backed
//!   values are retained, and scalar tags are copied as-is. Temporary Mixed boxes are released on
//!   every path so a missing match cannot leak.
//! - AArch64 and x86_64 share the contract through the target-specific emitters below.
//! - Each cast string is released: a string renders as a persisted copy that `__rt_heap_free`
//!   releases, a number is formatted into `_concat_buf`, whose offset is rewound after each scan.
//! - On x86_64 `__rt_decref_mixed` reads its pointer from `rax`; loading `rdi` released nothing.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits `__rt_array_intersect_hash(hash1, hash2) -> owned hash`.
///
/// Input: AArch64 x0 / x86_64 rdi = first hash; AArch64 x1 / x86_64 rsi = second hash.
/// Output: AArch64 x0 / x86_64 rax = a fresh hash holding the first hash's entries whose value
/// string-casts equal some value in the second hash. Both inputs stay borrowed.
pub fn emit_array_intersect_hash(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_intersect_hash_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_intersect_hash ---");
    emitter.label_global("__rt_array_intersect_hash");
    emitter.instruction("sub sp, sp, #192");                                    // allocate the associative set-operation spill frame (slots 136/144/168 hold the rendering state)
    emitter.instruction("stp x29, x30, [sp, #176]");                            // preserve the caller frame and return address
    emitter.instruction("add x29, sp, #176");                                   // establish the set-operation helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the borrowed first hash
    emitter.instruction("str x1, [sp, #8]");                                    // save the borrowed second hash
    emitter.instruction("str x2, [sp, #160]");                                  // 0 = intersect, 1 = diff
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the first hash capacity for the result
    emitter.instruction("ldr x1, [x0, #16]");                                   // load the first hash value-type summary
    emitter.instruction("mov x0, x9");                                          // pass the capacity hint to the hash constructor
    emitter.instruction("bl __rt_hash_new");                                    // allocate the empty result hash
    emitter.instruction("str x0, [sp, #16]");                                   // save the result hash pointer
    emitter.instruction("str xzr, [sp, #24]");                                  // start the first-hash cursor at zero

    emitter.label("__rt_array_intersect_hash_first_loop");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the first hash
    emitter.instruction("ldr x1, [sp, #24]");                                   // reload the current first-hash cursor
    emitter.instruction("bl __rt_hash_iter_next_value");                        // x0=cursor,x1=kptr,x2=klen,x3=vlo,x4=vhi,x5=vtag
    emitter.instruction("cmn x0, #1");                                          // has the first hash been fully visited?
    emitter.instruction("b.eq __rt_array_intersect_hash_done");                 // finish once every first entry was handled
    emitter.instruction("str x0, [sp, #24]");                                   // save the advanced first-hash cursor
    emitter.instruction("str x1, [sp, #32]");                                   // save the kept candidate key pointer
    emitter.instruction("str x2, [sp, #40]");                                   // save the kept candidate key length
    emitter.instruction("str x3, [sp, #48]");                                   // save the candidate value low word
    emitter.instruction("str x4, [sp, #56]");                                   // save the candidate value high word
    emitter.instruction("str x5, [sp, #64]");                                   // save the candidate value runtime tag
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // read the scratch offset the candidate rendering will advance
    emitter.instruction("str x10, [sp, #168]");                                 // save it so the candidate's whole scan can be rewound
    emitter.instruction("ldr x5, [sp, #64]");                                   // reload the candidate tag after the scratch-offset lookup
    emitter.instruction("mov x0, x5");                                          // candidate tag becomes the box descriptor
    emitter.instruction("ldr x1, [sp, #48]");                                   // candidate low word becomes the box payload
    emitter.instruction("ldr x2, [sp, #56]");                                   // candidate high word becomes the box aux word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the first value for its string cast
    emitter.instruction("str x0, [sp, #72]");                                   // keep box1 for every inner comparison
    emitter.instruction("bl __rt_mixed_cast_string");                           // cast box1: x1 = pointer, x2 = length
    emitter.instruction("str x1, [sp, #80]");                                   // save the first value string pointer
    emitter.instruction("str x2, [sp, #88]");                                   // save the first value string length
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // read the scratch offset after the first rendering
    emitter.instruction("str x10, [sp, #144]");                                 // save it so each second-value rendering can be rewound
    emitter.instruction("str xzr, [sp, #96]");                                  // restart the second-hash cursor at zero

    emitter.label("__rt_array_intersect_hash_second_loop");
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the second hash
    emitter.instruction("ldr x1, [sp, #96]");                                   // reload the current second-hash cursor
    emitter.instruction("bl __rt_hash_iter_next_value");                        // x0=cursor,x1=kptr,x2=klen,x3=vlo,x4=vhi,x5=vtag
    emitter.instruction("cmn x0, #1");                                          // has the second hash been fully visited?
    emitter.instruction("b.eq __rt_array_intersect_hash_no_match");             // no matching value: drop the candidate
    emitter.instruction("str x0, [sp, #96]");                                   // save the advanced second-hash cursor
    emitter.instruction("str x3, [sp, #104]");                                  // save the second value low word
    emitter.instruction("str x4, [sp, #112]");                                  // save the second value high word
    emitter.instruction("str x5, [sp, #120]");                                  // save the second value runtime tag
    emitter.instruction("mov x0, x5");                                          // second value tag becomes the box descriptor
    emitter.instruction("ldr x1, [sp, #104]");                                  // second value low word becomes the box payload
    emitter.instruction("ldr x2, [sp, #112]");                                  // second value high word becomes the box aux word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the second value for its string cast
    emitter.instruction("str x0, [sp, #128]");                                  // keep box2 until the comparison completes
    emitter.instruction("bl __rt_mixed_cast_string");                           // cast box2: x1 = pointer, x2 = length
    emitter.instruction("str x1, [sp, #136]");                                  // save the second rendering so it can be released
    emitter.instruction("mov x3, x1");                                          // second string pointer becomes the right operand
    emitter.instruction("mov x4, x2");                                          // second string length becomes the right operand
    emitter.instruction("ldr x1, [sp, #80]");                                   // reload the first string pointer as the left operand
    emitter.instruction("ldr x2, [sp, #88]");                                   // reload the first string length as the left operand
    emitter.instruction("bl __rt_str_eq");                                      // compare the two string casts
    emitter.instruction("str x0, [sp, #152]");                                  // preserve the equality flag across box cleanup
    emitter.instruction("ldr x0, [sp, #128]");                                  // reload box2 for release
    emitter.instruction("bl __rt_decref_mixed");                                // release the temporary second value box
    emitter.instruction("ldr x0, [sp, #136]");                                  // reload the second rendering
    emitter.instruction("bl __rt_heap_free");                                   // release a persisted rendering; scratch is ignored
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [sp, #144]");                                 // reload the scratch offset saved after the first rendering
    emitter.instruction("str x10, [x9]");                                       // rewind the scratch past the second rendering
    emitter.instruction("ldr x0, [sp, #152]");                                  // reload the equality flag
    emitter.instruction("cbnz x0, __rt_array_intersect_hash_match");            // a string-equal value decides by mode
    emitter.instruction("b __rt_array_intersect_hash_second_loop");             // otherwise probe the next second value
    emitter.label("__rt_array_intersect_hash_match");
    emitter.instruction("ldr x9, [sp, #160]");                                  // load the intersect/diff mode
    emitter.instruction("cbnz x9, __rt_array_intersect_hash_drop");             // diff drops a matching candidate
    emitter.instruction("b __rt_array_intersect_hash_keep");                    // intersect keeps it

    emitter.label("__rt_array_intersect_hash_keep");
    emitter.instruction("ldr x0, [sp, #72]");                                   // reload box1 before releasing it
    emitter.instruction("bl __rt_decref_mixed");                                // release the temporary first value box
    emitter.instruction("ldr x0, [sp, #80]");                                   // reload the first rendering
    emitter.instruction("bl __rt_heap_free");                                   // release a persisted rendering; scratch is ignored
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [sp, #168]");                                 // reload the scratch offset saved before the candidate rendering
    emitter.instruction("str x10, [x9]");                                       // rewind the scratch past the first rendering
    emitter.instruction("ldr x9, [sp, #64]");                                   // reload the kept value runtime tag
    emitter.instruction("cmp x9, #1");                                          // is the kept value a string?
    emitter.instruction("b.eq __rt_array_intersect_hash_persist");              // strings need an independent copy
    emitter.instruction("cmp x9, #4");                                          // is the value below the heap-backed range?
    emitter.instruction("b.lt __rt_array_intersect_hash_insert");               // scalar values are copied directly
    emitter.instruction("cmp x9, #7");                                          // is the value above the heap-backed range?
    emitter.instruction("b.gt __rt_array_intersect_hash_insert");               // non-heap tags are copied directly
    emitter.instruction("ldr x0, [sp, #48]");                                   // load the kept heap-backed value
    emitter.instruction("bl __rt_incref");                                      // retain the kept value for the result owner
    emitter.instruction("b __rt_array_intersect_hash_insert");                  // continue to the insertion
    emitter.label("__rt_array_intersect_hash_persist");
    emitter.instruction("ldr x1, [sp, #48]");                                   // string pointer to persist
    emitter.instruction("ldr x2, [sp, #56]");                                   // string length to persist
    emitter.instruction("bl __rt_str_persist");                                 // copy the string into an owned block
    emitter.instruction("str x1, [sp, #48]");                                   // store the persisted string pointer
    emitter.instruction("str x2, [sp, #56]");                                   // store the persisted string length
    emitter.label("__rt_array_intersect_hash_insert");
    emitter.instruction("ldr x0, [sp, #16]");                                   // load the result hash
    emitter.instruction("ldr x1, [sp, #32]");                                   // reload the kept key pointer
    emitter.instruction("ldr x2, [sp, #40]");                                   // reload the kept key length
    emitter.instruction("ldr x3, [sp, #48]");                                   // reload the kept value low word
    emitter.instruction("ldr x4, [sp, #56]");                                   // reload the kept value high word
    emitter.instruction("ldr x5, [sp, #64]");                                   // reload the kept value runtime tag
    emitter.instruction("bl __rt_hash_set");                                    // insert the kept entry into the result
    emitter.instruction("str x0, [sp, #16]");                                   // update the result after possible growth
    emitter.instruction("b __rt_array_intersect_hash_first_loop");              // continue with the next first entry

    emitter.label("__rt_array_intersect_hash_no_match");
    emitter.instruction("ldr x9, [sp, #160]");                                  // load the intersect/diff mode
    emitter.instruction("cbnz x9, __rt_array_intersect_hash_keep");             // diff keeps a non-matching candidate
    emitter.label("__rt_array_intersect_hash_drop");
    emitter.instruction("ldr x0, [sp, #72]");                                   // reload box1 for release
    emitter.instruction("bl __rt_decref_mixed");                                // release the dropped first value box
    emitter.instruction("ldr x0, [sp, #80]");                                   // reload the first rendering
    emitter.instruction("bl __rt_heap_free");                                   // release a persisted rendering; scratch is ignored
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [sp, #168]");                                 // reload the scratch offset saved before the candidate rendering
    emitter.instruction("str x10, [x9]");                                       // rewind the scratch past the first rendering
    emitter.instruction("b __rt_array_intersect_hash_first_loop");              // continue with the next first entry

    emitter.label("__rt_array_intersect_hash_done");
    emitter.instruction("ldr x0, [sp, #16]");                                   // return the owned result hash
    emitter.instruction("ldp x29, x30, [sp, #176]");                            // restore the caller frame and return address
    emitter.instruction("add sp, sp, #192");                                    // release the set-operation helper frame
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the x86_64 Linux variant of `__rt_array_intersect_hash`.
fn emit_array_intersect_hash_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_intersect_hash ---");
    emitter.label_global("__rt_array_intersect_hash");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 192");                                        // reserve local spill slots for the set-operation loop
    emitter.instruction("mov QWORD PTR [rbp - 152], rdx");                      // 0 = intersect, 1 = diff
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the borrowed first hash
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the borrowed second hash
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the first hash
    emitter.instruction("mov rdi, QWORD PTR [r10 + 8]");                        // pass the first hash capacity as the result hint
    emitter.instruction("mov rsi, QWORD PTR [r10 + 16]");                       // pass the first hash value-type summary
    emitter.instruction("call __rt_hash_new");                                  // allocate the empty result hash
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the result hash pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // start the first-hash cursor at zero

    emitter.label("__rt_array_intersect_hash_loop_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the first hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // reload the current first-hash cursor
    emitter.instruction("call __rt_hash_iter_next_value");                      // rax=cursor,rdi=kptr,rdx=klen,rcx=vlo,r8=vhi,r9=vtag
    emitter.instruction("cmp rax, -1");                                         // has the first hash been fully visited?
    emitter.instruction("je __rt_array_intersect_hash_done_x86");               // finish once every first entry was handled
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the advanced first-hash cursor
    emitter.instruction("mov QWORD PTR [rbp - 40], rdi");                       // save the kept candidate key pointer
    emitter.instruction("mov QWORD PTR [rbp - 48], rdx");                       // save the kept candidate key length
    emitter.instruction("mov QWORD PTR [rbp - 56], rcx");                       // save the candidate value low word
    emitter.instruction("mov QWORD PTR [rbp - 64], r8");                        // save the candidate value high word
    emitter.instruction("mov QWORD PTR [rbp - 72], r9");                        // save the candidate value runtime tag
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_concat_off");
    emitter.instruction("mov r10, QWORD PTR [r11]");                            // read the scratch offset the candidate rendering will advance
    emitter.instruction("mov QWORD PTR [rbp - 176], r10");                      // save it so the candidate's whole scan can be rewound
    emitter.instruction("mov rax, r9");                                         // candidate tag becomes the box descriptor
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // candidate low word becomes the box payload
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");                       // candidate high word becomes the box aux word
    emitter.instruction("call __rt_mixed_from_value");                          // box the first value for its string cast
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // keep box1 for every inner comparison
    emitter.instruction("mov rdi, rax");                                        // pass box1 to the string cast helper
    emitter.instruction("call __rt_mixed_cast_string");                         // cast box1: rax = pointer, rdx = length
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // save the first value string pointer
    emitter.instruction("mov QWORD PTR [rbp - 96], rdx");                       // save the first value string length
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_concat_off");
    emitter.instruction("mov r10, QWORD PTR [r11]");                            // read the scratch offset after the first rendering
    emitter.instruction("mov QWORD PTR [rbp - 168], r10");                      // save it so each second-value rendering can be rewound
    emitter.instruction("mov QWORD PTR [rbp - 104], 0");                        // restart the second-hash cursor at zero

    emitter.label("__rt_array_intersect_hash_second_loop_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // reload the second hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 104]");                      // reload the current second-hash cursor
    emitter.instruction("call __rt_hash_iter_next_value");                      // rax=cursor,rdi=kptr,rdx=klen,rcx=vlo,r8=vhi,r9=vtag
    emitter.instruction("cmp rax, -1");                                         // has the second hash been fully visited?
    emitter.instruction("je __rt_array_intersect_hash_no_match_x86");           // no matching value: drop the candidate
    emitter.instruction("mov QWORD PTR [rbp - 104], rax");                      // save the advanced second-hash cursor
    emitter.instruction("mov QWORD PTR [rbp - 112], rcx");                      // save the second value low word
    emitter.instruction("mov QWORD PTR [rbp - 120], r8");                       // save the second value high word
    emitter.instruction("mov QWORD PTR [rbp - 128], r9");                       // save the second value runtime tag
    emitter.instruction("mov rax, r9");                                         // second value tag becomes the box descriptor
    emitter.instruction("mov rdi, QWORD PTR [rbp - 112]");                      // second value low word becomes the box payload
    emitter.instruction("mov rsi, QWORD PTR [rbp - 120]");                      // second value high word becomes the box aux word
    emitter.instruction("call __rt_mixed_from_value");                          // box the second value for its string cast
    emitter.instruction("mov QWORD PTR [rbp - 136], rax");                      // keep box2 until the comparison completes
    emitter.instruction("mov rdi, rax");                                        // pass box2 to the string cast helper
    emitter.instruction("call __rt_mixed_cast_string");                         // cast box2: rax = pointer, rdx = length
    emitter.instruction("mov QWORD PTR [rbp - 160], rax");                      // save the second rendering so it can be released
    emitter.instruction("mov rcx, rdx");                                        // second string length becomes the right operand
    emitter.instruction("mov rdx, rax");                                        // second string pointer becomes the right operand
    emitter.instruction("mov rdi, QWORD PTR [rbp - 88]");                       // reload the first string pointer as the left operand
    emitter.instruction("mov rsi, QWORD PTR [rbp - 96]");                       // reload the first string length as the left operand
    emitter.instruction("call __rt_str_eq");                                    // compare the two string casts
    emitter.instruction("mov QWORD PTR [rbp - 144], rax");                      // preserve the equality flag across box cleanup
    emitter.instruction("mov rax, QWORD PTR [rbp - 136]");                      // reload box2 into the register __rt_decref_mixed reads
    emitter.instruction("call __rt_decref_mixed");                              // release the temporary second value box
    emitter.instruction("mov rax, QWORD PTR [rbp - 160]");                      // reload the second rendering
    emitter.instruction("call __rt_heap_free");                                 // release a persisted rendering; scratch is ignored
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_concat_off");
    emitter.instruction("mov r10, QWORD PTR [rbp - 168]");                      // reload the scratch offset saved after the first rendering
    emitter.instruction("mov QWORD PTR [r11], r10");                            // rewind the scratch past the second rendering
    emitter.instruction("mov rax, QWORD PTR [rbp - 144]");                      // reload the equality flag
    emitter.instruction("test rax, rax");                                       // did the values string-cast equal?
    emitter.instruction("jz __rt_array_intersect_hash_second_loop_x86");        // no: probe the next second value
    emitter.instruction("cmp QWORD PTR [rbp - 152], 0");                        // is this an intersect or a diff?
    emitter.instruction("jne __rt_array_intersect_hash_drop_x86");              // diff drops a matching candidate
    emitter.instruction("jmp __rt_array_intersect_hash_keep_x86");              // intersect keeps it

    emitter.label("__rt_array_intersect_hash_keep_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // reload box1 into the register __rt_decref_mixed reads
    emitter.instruction("call __rt_decref_mixed");                              // release the temporary first value box
    emitter.instruction("mov rax, QWORD PTR [rbp - 88]");                       // reload the first rendering
    emitter.instruction("call __rt_heap_free");                                 // release a persisted rendering; scratch is ignored
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_concat_off");
    emitter.instruction("mov r10, QWORD PTR [rbp - 176]");                      // reload the scratch offset saved before the candidate rendering
    emitter.instruction("mov QWORD PTR [r11], r10");                            // rewind the scratch past the first rendering
    emitter.instruction("mov r10, QWORD PTR [rbp - 72]");                       // reload the kept value runtime tag
    emitter.instruction("cmp r10, 1");                                          // is the kept value a string?
    emitter.instruction("je __rt_array_intersect_hash_persist_x86");            // strings need an independent copy
    emitter.instruction("cmp r10, 4");                                          // is the value below the heap-backed range?
    emitter.instruction("jl __rt_array_intersect_hash_insert_x86");             // scalar values are copied directly
    emitter.instruction("cmp r10, 7");                                          // is the value above the heap-backed range?
    emitter.instruction("jg __rt_array_intersect_hash_insert_x86");             // non-heap tags are copied directly
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // load the kept heap-backed value
    emitter.instruction("call __rt_incref");                                    // retain the kept value for the result owner
    emitter.instruction("jmp __rt_array_intersect_hash_insert_x86");            // continue to the insertion
    emitter.label("__rt_array_intersect_hash_persist_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // string pointer to persist
    emitter.instruction("mov rdx, QWORD PTR [rbp - 64]");                       // string length to persist
    emitter.instruction("call __rt_str_persist");                               // copy the string into an owned block
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // store the persisted string pointer
    emitter.instruction("mov QWORD PTR [rbp - 64], rdx");                       // store the persisted string length
    emitter.label("__rt_array_intersect_hash_insert_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // load the result hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // reload the kept key pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // reload the kept key length
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // reload the kept value low word
    emitter.instruction("mov r8, QWORD PTR [rbp - 64]");                        // reload the kept value high word
    emitter.instruction("mov r9, QWORD PTR [rbp - 72]");                        // reload the kept value runtime tag
    emitter.instruction("call __rt_hash_set");                                  // insert the kept entry into the result
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // update the result after possible growth
    emitter.instruction("jmp __rt_array_intersect_hash_loop_x86");              // continue with the next first entry

    emitter.label("__rt_array_intersect_hash_no_match_x86");
    emitter.instruction("cmp QWORD PTR [rbp - 152], 0");                        // is this an intersect or a diff?
    emitter.instruction("jne __rt_array_intersect_hash_keep_x86");              // diff keeps a non-matching candidate
    emitter.label("__rt_array_intersect_hash_drop_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // reload box1 into the register __rt_decref_mixed reads
    emitter.instruction("call __rt_decref_mixed");                              // release the dropped first value box
    emitter.instruction("mov rax, QWORD PTR [rbp - 88]");                       // reload the first rendering
    emitter.instruction("call __rt_heap_free");                                 // release a persisted rendering; scratch is ignored
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_concat_off");
    emitter.instruction("mov r10, QWORD PTR [rbp - 176]");                      // reload the scratch offset saved before the candidate rendering
    emitter.instruction("mov QWORD PTR [r11], r10");                            // rewind the scratch past the first rendering
    emitter.instruction("jmp __rt_array_intersect_hash_loop_x86");              // continue with the next first entry

    emitter.label("__rt_array_intersect_hash_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the owned result hash
    emitter.instruction("add rsp, 192");                                        // release the local spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// On x86_64 every box release loads `rax` right before `__rt_decref_mixed`, and the three
    /// renderings (candidate, second value, and none leaked) are freed with the scratch rewound.
    #[test]
    fn x86_64_box_releases_pass_their_pointer_in_rax() {
        let mut emitter = Emitter::new(Target::parse("linux-x86_64").unwrap());
        emit_array_intersect_hash(&mut emitter);
        let asm = emitter.output();
        let lines: Vec<&str> = asm.lines().map(str::trim).collect();
        let mut releases = 0;
        for (index, line) in lines.iter().enumerate() {
            if line.starts_with("call __rt_decref_mixed") {
                releases += 1;
                assert!(lines[index - 1].starts_with("mov rax,"), "{}", lines[index - 1]);
            }
        }
        assert_eq!(releases, 3);
        assert_eq!(asm.matches("call __rt_heap_free").count(), 3);
        assert!(asm.contains("_concat_off"));
    }
}
