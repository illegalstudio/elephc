//! Purpose:
//! Emits the `__rt_array_to_hash_unique` runtime helper backing `array_unique()`.
//! Converts an indexed array into an owned hash that keeps the ORIGINAL integer key of each
//! surviving element, which is what PHP returns and an indexed array cannot represent.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - PHP's `array_unique([1,2,2,3,1])` answers keys `[0, 1, 3]` — SPARSE. The previous helper
//!   pushed survivors into a fresh dense array, so `$r[2]` existed where PHP has no such key
//!   and `json_encode()` produced a JSON list where PHP produces an object.
//! - Duplicates are found through a SEEN-SET: a scratch hash keyed by the element's comparison
//!   key, so the pass is linear instead of a backward O(n^2) scan of the source. The result hash
//!   cannot serve as the seen-set because its keys are source indexes.
//! - The comparison key follows PHP's default `SORT_STRING` rule, `(string)$a === (string)$b`:
//!   - strings key by their own bytes;
//!   - boxed `Mixed` cells (tag 7) key by `__rt_mixed_cast_string`, so int 1, float 1.0, "1" and
//!     true collide, `null`, `false` and "" collide, and `-0.0` renders "-0";
//!   - floats key by `__rt_ftoa`, the same rendering the cell cast uses;
//!   - every other homogeneous layout (int, bool, array, object pointer) keys by its 8-byte word,
//!     which is injective within one layout. A list that mixes kinds is always boxed, so it takes
//!     the rendering path above.
//!   Renderings are scratch: a persisted copy is released and the concat cursor restored after
//!   every element, so n elements burn no scratch growth. `__rt_hash_set` persists its own copy
//!   of a string key, so the seen-set owns what it stores and `__rt_decref_hash` releases it.
//! - The FIRST occurrence keeps its original key; later equal elements are skipped.
//! - Payload handling is `__rt_array_to_hash_reverse`'s, slot for slot: strings are persisted
//!   into independent copies and heap-backed values retained, so the result owns its payloads.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// array_to_hash_unique: build an owned hash of the first occurrence of each value, keyed by
/// its ORIGINAL index.
/// Input:  x0 = indexed array pointer
/// Output: x0 = new owned hash table carrying the preserved integer keys
pub fn emit_array_to_hash_unique(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_to_hash_unique_linux_x86_64(emitter);
        return;
    }
    emitter.blank();
    emitter.comment("--- runtime: array_to_hash_unique ---");
    emitter.label_global("__rt_array_to_hash_unique");
    emitter.instruction("sub sp, sp, #128");                                    // allocate the conversion stack frame, incl. the seen-set state
    emitter.instruction("stp x29, x30, [sp, #112]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #112");                                   // set up the new frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the indexed array pointer
    emitter.instruction("ldr x9, [x0]");                                        // load the indexed array length
    emitter.instruction("str x9, [sp, #24]");                                   // save the length
    emitter.instruction("ldr x10, [x0, #-8]");                                  // load the uniform heap-kind header word
    emitter.instruction("lsr x10, x10, #8");                                    // shift the packed value_type into the low bits
    emitter.instruction("and x10, x10, #0x7f");                                 // isolate the indexed-array value_type (also the Mixed tag)
    emitter.instruction("str x10, [sp, #32]");                                  // save the value_type / runtime tag
    emitter.instruction("ldr x11, [x0, #16]");                                  // load the element size (stride) from the header
    emitter.instruction("str x11, [sp, #40]");                                  // save the element stride
    emitter.instruction("mov x1, x10");                                         // value_type for the new hash header
    emitter.instruction("cmp x9, #8");                                          // is the length below the minimum hash capacity?
    emitter.instruction("b.ge __rt_array_to_hash_uniq_cap_ok");                 // use the length as the capacity hint
    emitter.instruction("mov x9, #8");                                          // clamp the capacity hint to a small minimum
    emitter.label("__rt_array_to_hash_uniq_cap_ok");
    emitter.instruction("mov x0, x9");                                          // capacity hint for the new hash
    emitter.instruction("bl __rt_hash_new");                                    // allocate the result hash, x0 = result
    emitter.instruction("str x0, [sp, #8]");                                    // save the result hash pointer
    emitter.instruction("ldr x0, [sp, #24]");                                   // seen-set capacity hint = the source length
    emitter.instruction("mov x1, #0");                                          // the seen-set stores a placeholder int per key
    emitter.instruction("bl __rt_hash_new");                                    // allocate the seen-set, x0 = seen-set
    emitter.instruction("str x0, [sp, #72]");                                   // save the seen-set pointer
    emitter.instruction("str xzr, [sp, #16]");                                  // ascending index i = 0
    emitter.label("__rt_array_to_hash_uniq_loop");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the ascending index
    emitter.instruction("ldr x11, [sp, #24]");                                  // reload the source length
    emitter.instruction("cmp x10, x11");                                        // have all source elements been visited?
    emitter.instruction("b.ge __rt_array_to_hash_uniq_done");                   // every element has been considered
    emitter.instruction("ldr x11, [sp, #0]");                                   // reload the indexed array pointer
    emitter.instruction("add x11, x11, #24");                                   // skip the 24-byte indexed-array header
    emitter.instruction("ldr x12, [sp, #40]");                                  // reload the element stride
    emitter.instruction("mul x13, x10, x12");                                   // byte offset of element[i]
    emitter.instruction("add x14, x11, x13");                                   // x14 = address of element[i]
    emitter.instruction("ldr x6, [x14]");                                       // x6 = candidate element low word
    emitter.instruction("str x6, [sp, #48]");                                   // save the candidate low word
    emitter.instruction("str x14, [sp, #56]");                                  // save the candidate slot address
    emitter.instruction("str xzr, [sp, #96]");                                  // no rendering to release yet
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // load the shared concat scratch cursor
    emitter.instruction("str x10, [sp, #80]");                                  // save it so any rendering is reclaimed after the lookup
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the value_type
    emitter.instruction("cmp x9, #1");                                          // is the element a string?
    emitter.instruction("b.eq __rt_array_to_hash_uniq_key_string");             // strings key by their own bytes
    emitter.instruction("cmp x9, #7");                                          // is the element a boxed Mixed cell?
    emitter.instruction("b.eq __rt_array_to_hash_uniq_key_mixed");              // boxed cells key by their PHP string rendering
    emitter.instruction("cmp x9, #2");                                          // is the element a float?
    emitter.instruction("b.eq __rt_array_to_hash_uniq_key_float");              // floats key by their PHP string rendering
    emitter.instruction("str x6, [sp, #64]");                                   // key_lo = the 8-byte payload word (injective within one layout)
    emitter.instruction("mov x10, #-1");                                        // key_hi = -1 marks an integer key
    emitter.instruction("str x10, [sp, #88]");                                  // save key_hi
    emitter.instruction("b __rt_array_to_hash_uniq_key_ready");                 // the key is built
    emitter.label("__rt_array_to_hash_uniq_key_string");
    emitter.instruction("ldr x14, [sp, #56]");                                  // reload the candidate slot address
    emitter.instruction("ldr x1, [x14]");                                       // candidate string pointer
    emitter.instruction("ldr x2, [x14, #8]");                                   // candidate string length
    emitter.instruction("str x1, [sp, #64]");                                   // key_lo = string pointer
    emitter.instruction("str x2, [sp, #88]");                                   // key_hi = string length
    emitter.instruction("b __rt_array_to_hash_uniq_key_ready");                 // the key is built
    emitter.label("__rt_array_to_hash_uniq_key_float");
    emitter.instruction("ldr x14, [sp, #56]");                                  // reload the candidate slot address
    emitter.instruction("ldr d0, [x14]");                                       // candidate float
    emitter.instruction("bl __rt_ftoa");                                        // render it into concat scratch: x1 = pointer, x2 = length
    emitter.instruction("str x1, [sp, #64]");                                   // key_lo = rendering pointer
    emitter.instruction("str x2, [sp, #88]");                                   // key_hi = rendering length
    emitter.instruction("b __rt_array_to_hash_uniq_key_ready");                 // the key is built
    emitter.label("__rt_array_to_hash_uniq_key_mixed");
    emitter.instruction("ldr x0, [sp, #48]");                                   // candidate boxed Mixed cell
    emitter.instruction("bl __rt_mixed_cast_string");                           // render the cell: x1 = pointer, x2 = length
    emitter.instruction("str x1, [sp, #64]");                                   // key_lo = rendering pointer
    emitter.instruction("str x2, [sp, #88]");                                   // key_hi = rendering length
    emitter.instruction("str x1, [sp, #96]");                                   // remember it: a string payload is a fresh heap copy to release
    emitter.label("__rt_array_to_hash_uniq_key_ready");
    emitter.instruction("ldr x0, [sp, #72]");                                   // seen-set pointer
    emitter.instruction("ldr x1, [sp, #64]");                                   // key_lo
    emitter.instruction("ldr x2, [sp, #88]");                                   // key_hi
    emitter.instruction("bl __rt_hash_get");                                    // was an equal key seen before? x0 = found
    emitter.instruction("str x0, [sp, #104]");                                  // save the answer across the cleanup
    emitter.instruction("cbnz x0, __rt_array_to_hash_uniq_key_clean");          // already seen: nothing to record
    emitter.instruction("ldr x0, [sp, #72]");                                   // seen-set pointer
    emitter.instruction("ldr x1, [sp, #64]");                                   // key_lo
    emitter.instruction("ldr x2, [sp, #88]");                                   // key_hi
    emitter.instruction("mov x3, #0");                                          // placeholder payload low word
    emitter.instruction("mov x4, #0");                                          // placeholder payload high word
    emitter.instruction("mov x5, #0");                                          // placeholder payload tag (int)
    emitter.instruction("bl __rt_hash_set");                                    // record the key; a string key is persisted by the table
    emitter.instruction("str x0, [sp, #72]");                                   // update the seen-set pointer after possible reallocation
    emitter.label("__rt_array_to_hash_uniq_key_clean");
    emitter.instruction("ldr x0, [sp, #96]");                                   // rendering to release (0 when none)
    emitter.instruction("bl __rt_heap_free");                                   // release a persisted copy; null and scratch are ignored by contract
    crate::codegen_support::abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [sp, #80]");                                  // reload the saved concat scratch cursor
    emitter.instruction("str x10, [x9]");                                       // hand back the scratch the rendering consumed
    emitter.instruction("ldr x0, [sp, #104]");                                  // reload the seen-before answer
    emitter.instruction("cbnz x0, __rt_array_to_hash_uniq_skip");               // duplicate: PHP keeps only the FIRST occurrence

    emitter.label("__rt_array_to_hash_uniq_first");
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the value_type
    emitter.instruction("cmp x9, #1");                                          // is the element a string?
    emitter.instruction("b.eq __rt_array_to_hash_uniq_string");                 // strings need persistence
    emitter.instruction("str xzr, [sp, #56]");                                  // non-string elements have no high word
    emitter.instruction("cmp x9, #4");                                          // is the element below the heap-backed tag range?
    emitter.instruction("b.lt __rt_array_to_hash_uniq_set");                    // scalar elements need no retain
    emitter.instruction("cmp x9, #7");                                          // is the element above the heap-backed tag range?
    emitter.instruction("b.gt __rt_array_to_hash_uniq_set");                    // non-heap tags need no retain
    emitter.instruction("ldr x0, [sp, #48]");                                   // load the heap-backed element pointer
    emitter.instruction("bl __rt_incref");                                      // retain the heap-backed element for the result hash
    emitter.instruction("b __rt_array_to_hash_uniq_set");                       // continue to insertion
    emitter.label("__rt_array_to_hash_uniq_string");
    emitter.instruction("ldr x14, [sp, #56]");                                  // reload the candidate slot address
    emitter.instruction("ldr x2, [x14, #8]");                                   // load the string length from the 16-byte slot
    emitter.instruction("ldr x1, [sp, #48]");                                   // load the string pointer
    emitter.instruction("bl __rt_str_persist");                                 // copy the string into an independent heap block, x1 = new pointer
    emitter.instruction("str x1, [sp, #48]");                                   // save the persisted string pointer
    emitter.instruction("str x2, [sp, #56]");                                   // save the string length

    emitter.label("__rt_array_to_hash_uniq_set");
    emitter.instruction("ldr x0, [sp, #8]");                                    // result hash pointer
    emitter.instruction("ldr x1, [sp, #16]");                                   // integer key = the preserved source index i
    emitter.instruction("mov x2, #-1");                                         // key_hi = -1 marks an integer key
    emitter.instruction("ldr x3, [sp, #48]");                                   // value low word
    emitter.instruction("ldr x4, [sp, #56]");                                   // value high word
    emitter.instruction("ldr x5, [sp, #32]");                                   // value runtime tag (= value_type)
    emitter.instruction("bl __rt_hash_set");                                    // insert element[i] at its preserved integer key
    emitter.instruction("str x0, [sp, #8]");                                    // update the result pointer after possible reallocation

    emitter.label("__rt_array_to_hash_uniq_skip");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the ascending index
    emitter.instruction("add x10, x10, #1");                                    // advance to the next source element
    emitter.instruction("str x10, [sp, #16]");                                  // save the advanced index
    emitter.instruction("b __rt_array_to_hash_uniq_loop");                      // continue converting elements
    emitter.label("__rt_array_to_hash_uniq_done");
    emitter.instruction("ldr x0, [sp, #72]");                                   // seen-set pointer
    emitter.instruction("bl __rt_decref_hash");                                 // release the seen-set and the key copies it owns
    emitter.instruction("ldr x0, [sp, #8]");                                    // x0 = result hash pointer
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // deallocate the stack frame
    emitter.instruction("ret");                                                 // return the result hash in x0
}

/// x86_64 Linux implementation of `__rt_array_to_hash_unique`.
/// Input:  rdi = indexed array pointer
/// Output: rax = new owned hash carrying the preserved integer keys
fn emit_array_to_hash_unique_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_to_hash_unique ---");
    emitter.label_global("__rt_array_to_hash_unique");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 128");                                        // reserve local slots for the conversion loop and seen-set state
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the indexed array pointer
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // load the indexed array length
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the length
    emitter.instruction("mov r10, QWORD PTR [rdi - 8]");                        // load the uniform heap-kind header word
    emitter.instruction("shr r10, 8");                                          // shift the packed value_type into the low bits
    emitter.instruction("and r10, 127");                                        // isolate the indexed-array value_type (also the Mixed tag)
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // save the value_type / runtime tag
    emitter.instruction("mov r11, QWORD PTR [rdi + 16]");                       // load the element size (stride) from the header
    emitter.instruction("mov QWORD PTR [rbp - 32], r11");                       // save the element stride
    emitter.instruction("mov rsi, r10");                                        // value_type for the new hash header
    emitter.instruction("mov rdi, rax");                                        // capacity hint = length
    emitter.instruction("cmp rdi, 8");                                          // is the length below the minimum hash capacity?
    emitter.instruction("jge __rt_array_to_hash_uniq_cap_ok");                  // use the length as the capacity hint
    emitter.instruction("mov rdi, 8");                                          // clamp the capacity hint to a small minimum
    emitter.label("__rt_array_to_hash_uniq_cap_ok");
    emitter.instruction("call __rt_hash_new");                                  // allocate the result hash, rax = result
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save the result hash pointer
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // seen-set capacity hint = the source length
    emitter.instruction("xor esi, esi");                                        // the seen-set stores a placeholder int per key
    emitter.instruction("call __rt_hash_new");                                  // allocate the seen-set, rax = seen-set
    emitter.instruction("mov QWORD PTR [rbp - 104], rax");                      // save the seen-set pointer
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // ascending index i = 0
    emitter.label("__rt_array_to_hash_uniq_loop");
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // reload the ascending index
    emitter.instruction("cmp rax, QWORD PTR [rbp - 16]");                       // have all source elements been visited?
    emitter.instruction("jge __rt_array_to_hash_uniq_done");                    // every element has been considered
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the indexed array pointer
    emitter.instruction("add r10, 24");                                         // skip the 24-byte indexed-array header
    emitter.instruction("mov r11, QWORD PTR [rbp - 32]");                       // reload the element stride
    emitter.instruction("imul r11, rax");                                       // byte offset of element[i]
    emitter.instruction("add r11, r10");                                        // r11 = address of element[i]
    emitter.instruction("mov rcx, QWORD PTR [r11]");                            // load the candidate element low word
    emitter.instruction("mov QWORD PTR [rbp - 56], rcx");                       // save the candidate low word
    emitter.instruction("mov QWORD PTR [rbp - 72], r11");                       // save the candidate slot address
    emitter.instruction("mov QWORD PTR [rbp - 120], 0");                        // no rendering to release yet
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_concat_off");
    emitter.instruction("mov r9, QWORD PTR [r8]");                              // load the shared concat scratch cursor
    emitter.instruction("mov QWORD PTR [rbp - 112], r9");                       // save it so any rendering is reclaimed after the lookup
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the value_type
    emitter.instruction("cmp rdx, 1");                                          // is the element a string?
    emitter.instruction("je __rt_array_to_hash_uniq_key_string");               // strings key by their own bytes
    emitter.instruction("cmp rdx, 7");                                          // is the element a boxed Mixed cell?
    emitter.instruction("je __rt_array_to_hash_uniq_key_mixed");                // boxed cells key by their PHP string rendering
    emitter.instruction("cmp rdx, 2");                                          // is the element a float?
    emitter.instruction("je __rt_array_to_hash_uniq_key_float");                // floats key by their PHP string rendering
    emitter.instruction("mov QWORD PTR [rbp - 88], rcx");                       // key_lo = the 8-byte payload word (injective within one layout)
    emitter.instruction("mov QWORD PTR [rbp - 96], -1");                        // key_hi = -1 marks an integer key
    emitter.instruction("jmp __rt_array_to_hash_uniq_key_ready");               // the key is built
    emitter.label("__rt_array_to_hash_uniq_key_string");
    emitter.instruction("mov r11, QWORD PTR [rbp - 72]");                       // reload the candidate slot address
    emitter.instruction("mov rax, QWORD PTR [r11]");                            // candidate string pointer
    emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");                        // candidate string length
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // key_lo = string pointer
    emitter.instruction("mov QWORD PTR [rbp - 96], rdx");                       // key_hi = string length
    emitter.instruction("jmp __rt_array_to_hash_uniq_key_ready");               // the key is built
    emitter.label("__rt_array_to_hash_uniq_key_float");
    emitter.instruction("mov r11, QWORD PTR [rbp - 72]");                       // reload the candidate slot address
    emitter.instruction("movsd xmm0, QWORD PTR [r11]");                         // candidate float
    emitter.instruction("call __rt_ftoa");                                      // render it into concat scratch: rax = pointer, rdx = length
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // key_lo = rendering pointer
    emitter.instruction("mov QWORD PTR [rbp - 96], rdx");                       // key_hi = rendering length
    emitter.instruction("jmp __rt_array_to_hash_uniq_key_ready");               // the key is built
    emitter.label("__rt_array_to_hash_uniq_key_mixed");
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // candidate boxed Mixed cell
    emitter.instruction("call __rt_mixed_cast_string");                         // render the cell: rax = pointer, rdx = length
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // key_lo = rendering pointer
    emitter.instruction("mov QWORD PTR [rbp - 96], rdx");                       // key_hi = rendering length
    emitter.instruction("mov QWORD PTR [rbp - 120], rax");                      // remember it: a string payload is a fresh heap copy to release
    emitter.label("__rt_array_to_hash_uniq_key_ready");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 104]");                      // seen-set pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 88]");                       // key_lo
    emitter.instruction("mov rdx, QWORD PTR [rbp - 96]");                       // key_hi
    emitter.instruction("call __rt_hash_get");                                  // was an equal key seen before? rax = found
    emitter.instruction("mov QWORD PTR [rbp - 128], rax");                      // save the answer across the cleanup
    emitter.instruction("test rax, rax");                                       // was the key already in the seen-set?
    emitter.instruction("jne __rt_array_to_hash_uniq_key_clean");               // already seen: nothing to record
    emitter.instruction("mov rdi, QWORD PTR [rbp - 104]");                      // seen-set pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 88]");                       // key_lo
    emitter.instruction("mov rdx, QWORD PTR [rbp - 96]");                       // key_hi
    emitter.instruction("xor ecx, ecx");                                        // placeholder payload low word
    emitter.instruction("xor r8d, r8d");                                        // placeholder payload high word
    emitter.instruction("xor r9d, r9d");                                        // placeholder payload tag (int)
    emitter.instruction("call __rt_hash_set");                                  // record the key; a string key is persisted by the table
    emitter.instruction("mov QWORD PTR [rbp - 104], rax");                      // update the seen-set pointer after possible reallocation
    emitter.label("__rt_array_to_hash_uniq_key_clean");
    emitter.instruction("mov rax, QWORD PTR [rbp - 120]");                      // rendering to release (0 when none)
    emitter.instruction("call __rt_heap_free");                                 // release a persisted copy; null and scratch are ignored by contract
    crate::codegen_support::abi::emit_symbol_address(emitter, "r8", "_concat_off");
    emitter.instruction("mov r9, QWORD PTR [rbp - 112]");                       // reload the saved concat scratch cursor
    emitter.instruction("mov QWORD PTR [r8], r9");                              // hand back the scratch the rendering consumed
    emitter.instruction("mov rax, QWORD PTR [rbp - 128]");                      // reload the seen-before answer
    emitter.instruction("test rax, rax");                                       // was this element a duplicate?
    emitter.instruction("jne __rt_array_to_hash_uniq_skip");                    // duplicate: PHP keeps only the FIRST occurrence

    emitter.label("__rt_array_to_hash_uniq_first");
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // reload the value_type
    emitter.instruction("cmp r9, 1");                                           // is the element a string?
    emitter.instruction("je __rt_array_to_hash_uniq_string");                   // strings need persistence
    emitter.instruction("mov QWORD PTR [rbp - 64], 0");                         // non-string elements have no high word
    emitter.instruction("cmp r9, 4");                                           // is the element below the heap-backed tag range?
    emitter.instruction("jl __rt_array_to_hash_uniq_set");                      // scalar elements need no retain
    emitter.instruction("cmp r9, 7");                                           // is the element above the heap-backed tag range?
    emitter.instruction("jg __rt_array_to_hash_uniq_set");                      // non-heap tags need no retain
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // load the heap-backed element pointer into the incref input register
    emitter.instruction("call __rt_incref");                                    // retain the heap-backed element for the result hash
    emitter.instruction("jmp __rt_array_to_hash_uniq_set");                     // continue to insertion
    emitter.label("__rt_array_to_hash_uniq_string");
    emitter.instruction("mov r11, QWORD PTR [rbp - 72]");                       // reload the candidate slot address
    emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");                        // load the string length from the 16-byte slot
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // load the string pointer
    emitter.instruction("call __rt_str_persist");                               // copy the string into an independent heap block, rax = new pointer
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the persisted string pointer
    emitter.instruction("mov QWORD PTR [rbp - 64], rdx");                       // save the string length

    emitter.label("__rt_array_to_hash_uniq_set");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // result hash pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // integer key = the preserved source index i
    emitter.instruction("mov rdx, -1");                                         // key_hi = -1 marks an integer key
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // value low word
    emitter.instruction("mov r8, QWORD PTR [rbp - 64]");                        // value high word
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // value runtime tag (= value_type)
    emitter.instruction("call __rt_hash_set");                                  // insert element[i] at its preserved integer key
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // update the result pointer after possible reallocation

    emitter.label("__rt_array_to_hash_uniq_skip");
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // reload the ascending index
    emitter.instruction("add rax, 1");                                          // advance to the next source element
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // save the advanced index
    emitter.instruction("jmp __rt_array_to_hash_uniq_loop");                    // continue converting elements
    emitter.label("__rt_array_to_hash_uniq_done");
    emitter.instruction("mov rax, QWORD PTR [rbp - 104]");                      // seen-set pointer
    emitter.instruction("call __rt_decref_hash");                               // release the seen-set and the key copies it owns
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // rax = result hash pointer
    emitter.instruction("add rsp, 128");                                        // release the local slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the result hash in rax
}
