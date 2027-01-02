//! Purpose:
//! Emits the reference registry `unserialize()` resolves `r:`/`R:` against, and its growth.
//!
//! Called from:
//! - `__rt_unserialize_begin`/`__rt_unserialize_end` and `__rt_unserialize_mixed`.
//! - Every decoder, validator, and slot helper, through `_unser_values_ptr`,
//!   `_unser_homes_ptr`, and `_unser_cap`.
//!
//! Key details:
//! - A call starts on the static buffers of `STATIC_SLOTS` values. Before a payload is read,
//!   the registry moves to the heap when its terminators allow more values than it holds, so no
//!   slot is ever written during a move and no payload size loses a back-reference.
//! - Nested calls share the buffers, which only grow; the top-level end releases them.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Values the static `_unser_values` and `_unser_homes` buffers hold.
const STATIC_SLOTS: usize = 65536;

/// Emits `__rt_unser_registry_init`, `__rt_unser_registry_release`, and `__rt_unser_reserve`.
///
/// `reserve` takes the payload pointer and length (x0, x1 / rdi, rsi) and makes room for every
/// value the payload can hold after the ones already registered.
pub(super) fn emit(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize reference registry ---");
    if emitter.target.arch == Arch::AArch64 {
        emit_aarch64(emitter);
    } else {
        emit_x86_64(emitter);
    }
}

/// AArch64 registry helpers. `reserve` frame: [16] new capacity, [24] new values, [32] new homes.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.label_global("__rt_unser_registry_init");
    abi::emit_symbol_address(emitter, "x9", "_unser_values");
    abi::emit_symbol_address(emitter, "x10", "_unser_values_ptr");
    emitter.instruction("str x9, [x10]");                                       // start on the static value slots
    abi::emit_symbol_address(emitter, "x9", "_unser_homes");
    abi::emit_symbol_address(emitter, "x10", "_unser_homes_ptr");
    emitter.instruction("str x9, [x10]");                                       // and the static home records
    abi::emit_load_int_immediate(emitter, "x9", STATIC_SLOTS as i64);
    abi::emit_symbol_address(emitter, "x10", "_unser_cap");
    emitter.instruction("str x9, [x10]");                                       // their capacity
    emitter.instruction("ret");                                                 // registry ready

    emitter.label_global("__rt_unser_registry_release");
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the release frame
    abi::emit_symbol_address(emitter, "x9", "_unser_values_ptr");
    emitter.instruction("ldr x0, [x9]");                                        // current value slots
    abi::emit_symbol_address(emitter, "x10", "_unser_values");
    emitter.instruction("cmp x0, x10");                                         // still the static ones?
    emitter.instruction("b.eq __rt_unser_registry_released");                   // nothing to free
    emitter.instruction("bl __rt_heap_free");                                   // release the grown value slots
    abi::emit_symbol_address(emitter, "x9", "_unser_homes_ptr");
    emitter.instruction("ldr x0, [x9]");                                        // grown home records
    emitter.instruction("bl __rt_heap_free");                                   // release them
    emitter.instruction("bl __rt_unser_registry_init");                         // the next call starts static
    emitter.label("__rt_unser_registry_released");
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore frame pointer and return address
    emitter.instruction("ret");                                                 // registry released

    emitter.label_global("__rt_unser_reserve");
    abi::emit_symbol_address(emitter, "x9", "_unser_count");
    emitter.instruction("ldr x9, [x9]");                                        // values registered so far
    emitter.instruction("cmp x9, #0");                                          // a root left out of the numbering starts at -1
    emitter.instruction("csel x9, x9, xzr, gt");                                // count from zero
    // -- a shared legacy registry still owes slots to the enclosing payload's values --
    abi::emit_symbol_address(emitter, "x11", "_unser_legacy_active");
    emitter.instruction("ldr x11, [x11]");                                      // inside a Serializable callback?
    emitter.instruction("cbz x11, __rt_unser_reserve_base");                    // no
    abi::emit_symbol_address(emitter, "x11", "_unser_reserved");
    emitter.instruction("ldr x11, [x11]");                                      // slots the enclosing payload was promised
    emitter.instruction("cmp x11, x9");                                         // more than are registered?
    emitter.instruction("csel x9, x11, x9, gt");                                // count the new values after them
    emitter.label("__rt_unser_reserve_base");
    abi::emit_symbol_address(emitter, "x10", "_unser_cap");
    emitter.instruction("ldr x10, [x10]");                                      // current capacity
    emitter.instruction("add x11, x9, x1, lsr #1");                             // a value takes at least two bytes
    emitter.instruction("add x12, x11, #1");                                    // plus the root slot
    emitter.instruction("cmp x12, x10");                                        // can this payload possibly overflow?
    emitter.instruction("b.ls __rt_unser_reserve_keep");                        // no: that bound is enough
    // -- every value ends with a terminator; string bytes and keys are not values --
    emitter.instruction("add x12, x9, #1");                                     // needed slots
    emitter.instruction("mov x9, x30");                                         // keep the return address across the length parser
    emitter.instruction("mov x11, #0");                                         // byte cursor
    emitter.instruction("mov x16, #0");                                         // nesting depth
    emitter.label("__rt_unser_reserve_scan");
    emitter.instruction("cmp x11, x1");                                         // scanned the payload?
    emitter.instruction("b.hs __rt_unser_reserve_scanned");                     // yes
    emitter.instruction("ldrb w13, [x0, x11]");                                 // payload byte
    emitter.instruction("add x11, x11, #1");                                    // next byte
    emitter.instruction("cmp w13, #59");                                        // a ';'?
    emitter.instruction("b.eq __rt_unser_reserve_count");                       // count it
    emitter.instruction("cmp w13, #125");                                       // a '}'?
    emitter.instruction("b.eq __rt_unser_reserve_close");                       // count it and leave a level
    emitter.instruction("cmp w13, #123");                                       // a '{'?
    emitter.instruction("b.eq __rt_unser_reserve_open");                        // enter a level
    emitter.instruction("cmp x11, x1");                                         // a type letter needs a following byte
    emitter.instruction("b.hs __rt_unser_reserve_scanned");                     // none left
    emitter.instruction("ldrb w15, [x0, x11]");                                 // byte after it
    emitter.instruction("cmp w15, #58");                                        // is this a sized token?
    emitter.instruction("b.ne __rt_unser_reserve_scan");                        // no
    emitter.instruction("add x11, x11, #1");                                    // skip the ':'
    emitter.instruction("cmp w13, #115");                                       // 's': a string
    emitter.instruction("b.eq __rt_unser_reserve_string");                      // skip its bytes
    emitter.instruction("cmp w13, #69");                                        // 'E': an enum case
    emitter.instruction("b.eq __rt_unser_reserve_string");                      // skip its name
    emitter.instruction("cmp w13, #97");                                        // 'a': an array
    emitter.instruction("b.eq __rt_unser_reserve_array");                       // discount its keys
    emitter.instruction("cmp w13, #79");                                        // 'O': an object
    emitter.instruction("b.eq __rt_unser_reserve_object");                      // skip its class name
    emitter.instruction("cmp w13, #67");                                        // 'C': custom data
    emitter.instruction("b.eq __rt_unser_reserve_object");                      // skip its class name
    emitter.instruction("b __rt_unser_reserve_scan");                           // a scalar or a reference
    emitter.label("__rt_unser_reserve_count");
    emitter.instruction("add x12, x12, #1");                                    // one more value at most
    emitter.instruction("cbz x16, __rt_unser_reserve_scanned");                 // the first value ended: the rest is never read
    emitter.instruction("b __rt_unser_reserve_scan");                           // continue
    emitter.label("__rt_unser_reserve_close");
    emitter.instruction("add x12, x12, #1");                                    // the container is a value
    emitter.instruction("sub x16, x16, #1");                                    // leave it
    emitter.instruction("cmp x16, #0");                                         // was it the outermost one?
    emitter.instruction("b.le __rt_unser_reserve_scanned");                     // the first value ended
    emitter.instruction("b __rt_unser_reserve_scan");                           // continue
    emitter.label("__rt_unser_reserve_open");
    emitter.instruction("add x16, x16, #1");                                    // one level deeper
    emitter.instruction("b __rt_unser_reserve_scan");                           // continue
    emitter.label("__rt_unser_reserve_string");
    emitter.instruction("bl __rt_unser_reserve_uint");                          // byte length
    emitter.instruction("add x11, x11, x14");                                   // skip the bytes
    emitter.instruction("add x11, x11, #3");                                    // and ':', the two quotes
    emitter.instruction("b __rt_unser_reserve_scan");                           // the terminator follows
    emitter.label("__rt_unser_reserve_array");
    emitter.instruction("bl __rt_unser_reserve_uint");                          // entry count
    emitter.instruction("sub x12, x12, x14");                                   // each entry has a key terminator
    emitter.instruction("b __rt_unser_reserve_scan");                           // continue
    emitter.label("__rt_unser_reserve_object");
    emitter.instruction("mov w10, w13");                                        // remember which token this is
    emitter.instruction("bl __rt_unser_reserve_uint");                          // class name length
    emitter.instruction("add x11, x11, x14");                                   // skip the name
    emitter.instruction("add x11, x11, #4");                                    // and ':', the two quotes, ':'
    emitter.instruction("bl __rt_unser_reserve_uint");                          // property count or data length
    emitter.instruction("cmp w10, #67");                                        // custom data?
    emitter.instruction("b.eq __rt_unser_reserve_custom");                      // skip it
    emitter.instruction("sub x12, x12, x14");                                   // each property has a key terminator
    emitter.instruction("b __rt_unser_reserve_capacity");                       // continue
    emitter.label("__rt_unser_reserve_custom");
    emitter.instruction("add x11, x11, x14");                                   // skip the class's own bytes
    emitter.instruction("add x11, x11, #2");                                    // and ':{'
    emitter.instruction("add x16, x16, #1");                                    // whose '}' follows
    emitter.label("__rt_unser_reserve_capacity");
    abi::emit_symbol_address(emitter, "x10", "_unser_cap");
    emitter.instruction("ldr x10, [x10]");                                      // reload the capacity
    emitter.instruction("b __rt_unser_reserve_scan");                           // continue
    emitter.label("__rt_unser_reserve_scanned");
    emitter.instruction("mov x30, x9");                                         // restore the return address
    emitter.label("__rt_unser_reserve_keep");
    // -- remember the promise unless this nested call restores the registry on exit --
    abi::emit_symbol_address(emitter, "x13", "_unser_legacy_active");
    emitter.instruction("ldr x13, [x13]");                                      // shared legacy registry?
    emitter.instruction("cbnz x13, __rt_unser_reserve_store");                  // yes
    abi::emit_symbol_address(emitter, "x13", "_unser_context");
    emitter.instruction("ldr x13, [x13]");                                      // reentrant call?
    emitter.instruction("cbnz x13, __rt_unser_reserve_check");                  // its values do not stay
    emitter.label("__rt_unser_reserve_store");
    abi::emit_symbol_address(emitter, "x13", "_unser_reserved");
    emitter.instruction("str x12, [x13]");                                      // slots promised to this payload
    emitter.label("__rt_unser_reserve_check");
    abi::emit_symbol_address(emitter, "x10", "_unser_cap");
    emitter.instruction("ldr x10, [x10]");                                      // current capacity
    emitter.instruction("cmp x12, x10");                                        // does it fit?
    emitter.instruction("b.le __rt_unser_reserve_done");                        // yes
    emitter.instruction("stp x29, x30, [sp, #-48]!");                           // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the growth frame
    emitter.instruction("lsl x10, x10, #1");                                    // at least double
    emitter.instruction("cmp x12, x10");                                        // which is larger?
    emitter.instruction("csel x12, x12, x10, hi");                              // the new capacity
    emitter.instruction("str x12, [sp, #16]");                                  // keep it
    emitter.instruction("lsl x0, x12, #3");                                     // bytes of value slots
    emitter.instruction("bl __rt_heap_alloc");                                  // new value slots
    emitter.instruction("str x0, [sp, #24]");                                   // keep them
    emitter.instruction("ldr x0, [sp, #16]");                                   // new capacity
    emitter.instruction("lsl x0, x0, #5");                                      // bytes of home records
    emitter.instruction("bl __rt_heap_alloc");                                  // new home records
    emitter.instruction("str x0, [sp, #32]");                                   // keep them
    // -- move the values, clearing the slots they gain --
    abi::emit_symbol_address(emitter, "x9", "_unser_values_ptr");
    emitter.instruction("ldr x9, [x9]");                                        // old buffer
    emitter.instruction("ldr x10, [sp, #24]");                                  // new buffer
    abi::emit_symbol_address(emitter, "x11", "_unser_cap");
    emitter.instruction("ldr x11, [x11]");                                      // old capacity
    emitter.instruction("ldr x12, [sp, #16]");                                  // new capacity
    emitter.instruction("mov x13, #0");                                         // word cursor
    emitter.label("__rt_unser_reserve_values");
    emitter.instruction("cmp x13, x12");                                        // filled the new buffer?
    emitter.instruction("b.hs __rt_unser_reserve_values_done");                 // yes
    emitter.instruction("mov x14, #0");                                         // a new slot is empty
    emitter.instruction("cmp x13, x11");                                        // is this an old word?
    emitter.instruction("b.hs __rt_unser_reserve_values_store");                // no
    emitter.instruction("ldr x14, [x9, x13, lsl #3]");                          // old word
    emitter.label("__rt_unser_reserve_values_store");
    emitter.instruction("str x14, [x10, x13, lsl #3]");                         // write the new word
    emitter.instruction("add x13, x13, #1");                                    // next word
    emitter.instruction("b __rt_unser_reserve_values");                         // continue
    emitter.label("__rt_unser_reserve_values_done");
    // -- move the homes, clearing the slots they gain --
    abi::emit_symbol_address(emitter, "x9", "_unser_homes_ptr");
    emitter.instruction("ldr x9, [x9]");                                        // old buffer
    emitter.instruction("ldr x10, [sp, #32]");                                  // new buffer
    abi::emit_symbol_address(emitter, "x11", "_unser_cap");
    emitter.instruction("ldr x11, [x11]");                                      // old capacity
    emitter.instruction("ldr x12, [sp, #16]");                                  // new capacity
    emitter.instruction("lsl x11, x11, #2");                                    // old words
    emitter.instruction("lsl x12, x12, #2");                                    // new words
    emitter.instruction("mov x13, #0");                                         // word cursor
    emitter.label("__rt_unser_reserve_homes");
    emitter.instruction("cmp x13, x12");                                        // filled the new buffer?
    emitter.instruction("b.hs __rt_unser_reserve_homes_done");                  // yes
    emitter.instruction("mov x14, #0");                                         // a new slot is empty
    emitter.instruction("cmp x13, x11");                                        // is this an old word?
    emitter.instruction("b.hs __rt_unser_reserve_homes_store");                 // no
    emitter.instruction("ldr x14, [x9, x13, lsl #3]");                          // old word
    emitter.label("__rt_unser_reserve_homes_store");
    emitter.instruction("str x14, [x10, x13, lsl #3]");                         // write the new word
    emitter.instruction("add x13, x13, #1");                                    // next word
    emitter.instruction("b __rt_unser_reserve_homes");                          // continue
    emitter.label("__rt_unser_reserve_homes_done");
    // -- free grown buffers, then publish the new ones --
    abi::emit_symbol_address(emitter, "x9", "_unser_values_ptr");
    emitter.instruction("ldr x0, [x9]");                                        // old value slots
    abi::emit_symbol_address(emitter, "x10", "_unser_values");
    emitter.instruction("cmp x0, x10");                                         // static?
    emitter.instruction("b.eq __rt_unser_reserve_publish");                     // nothing to free
    emitter.instruction("bl __rt_heap_free");                                   // release the old value slots
    abi::emit_symbol_address(emitter, "x9", "_unser_homes_ptr");
    emitter.instruction("ldr x0, [x9]");                                        // old home records
    emitter.instruction("bl __rt_heap_free");                                   // release them
    emitter.label("__rt_unser_reserve_publish");
    abi::emit_symbol_address(emitter, "x9", "_unser_values_ptr");
    emitter.instruction("ldr x10, [sp, #24]");                                  // new value slots
    emitter.instruction("str x10, [x9]");                                       // publish them
    abi::emit_symbol_address(emitter, "x9", "_unser_homes_ptr");
    emitter.instruction("ldr x10, [sp, #32]");                                  // new home records
    emitter.instruction("str x10, [x9]");                                       // publish them
    abi::emit_symbol_address(emitter, "x9", "_unser_cap");
    emitter.instruction("ldr x10, [sp, #16]");                                  // new capacity
    emitter.instruction("str x10, [x9]");                                       // publish it
    emitter.instruction("ldp x29, x30, [sp], #48");                             // restore frame pointer and return address
    emitter.label("__rt_unser_reserve_done");
    emitter.instruction("ret");                                                 // the registry holds the payload
    // -- decimal length at the cursor, saturated at the payload length, into x14 --
    emitter.label("__rt_unser_reserve_uint");
    emitter.instruction("mov x14, #0");                                         // value
    emitter.instruction("mov x8, #10");                                         // radix
    emitter.label("__rt_unser_reserve_digit");
    emitter.instruction("cmp x11, x1");                                         // payload left?
    emitter.instruction("b.hs __rt_unser_reserve_uint_done");                   // no
    emitter.instruction("ldrb w15, [x0, x11]");                                 // next byte
    emitter.instruction("sub w15, w15, #48");                                   // digit value
    emitter.instruction("cmp w15, #9");                                         // a digit?
    emitter.instruction("b.hi __rt_unser_reserve_uint_done");                   // no
    emitter.instruction("madd x14, x14, x8, x15");                              // append it
    emitter.instruction("cmp x14, x1");                                         // longer than the payload?
    emitter.instruction("csel x14, x1, x14, hi");                               // saturate so the cursor cannot wrap
    emitter.instruction("add x11, x11, #1");                                    // next byte
    emitter.instruction("b __rt_unser_reserve_digit");                          // continue
    emitter.label("__rt_unser_reserve_uint_done");
    emitter.instruction("ret");                                                 // length in x14
}

/// x86_64 registry helpers. `reserve` frame: [rbp-8] new capacity, [rbp-16] new values,
/// [rbp-24] new homes.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.label_global("__rt_unser_registry_init");
    abi::emit_symbol_address(emitter, "r9", "_unser_values");
    abi::emit_symbol_address(emitter, "r10", "_unser_values_ptr");
    emitter.instruction("mov QWORD PTR [r10], r9");                             // start on the static value slots
    abi::emit_symbol_address(emitter, "r9", "_unser_homes");
    abi::emit_symbol_address(emitter, "r10", "_unser_homes_ptr");
    emitter.instruction("mov QWORD PTR [r10], r9");                             // and the static home records
    abi::emit_load_int_immediate(emitter, "r9", STATIC_SLOTS as i64);
    abi::emit_symbol_address(emitter, "r10", "_unser_cap");
    emitter.instruction("mov QWORD PTR [r10], r9");                             // their capacity
    emitter.instruction("ret");                                                 // registry ready

    emitter.label_global("__rt_unser_registry_release");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the release frame
    emitter.instruction("mov rax, QWORD PTR [rip + _unser_values_ptr]");        // current value slots
    abi::emit_symbol_address(emitter, "r10", "_unser_values");
    emitter.instruction("cmp rax, r10");                                        // still the static ones?
    emitter.instruction("je __rt_unser_registry_released");                     // nothing to free
    emitter.instruction("call __rt_heap_free");                                 // release the grown value slots
    emitter.instruction("mov rax, QWORD PTR [rip + _unser_homes_ptr]");         // grown home records
    emitter.instruction("call __rt_heap_free");                                 // release them
    emitter.instruction("call __rt_unser_registry_init");                       // the next call starts static
    emitter.label("__rt_unser_registry_released");
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // registry released

    emitter.label_global("__rt_unser_reserve");
    emitter.instruction("mov r9, QWORD PTR [rip + _unser_count]");              // values registered so far
    emitter.instruction("xor eax, eax");                                        // zero
    emitter.instruction("test r9, r9");                                         // a root left out of the numbering starts at -1
    emitter.instruction("cmovs r9, rax");                                       // count from zero
    // -- a shared legacy registry still owes slots to the enclosing payload's values --
    emitter.instruction("cmp QWORD PTR [rip + _unser_legacy_active], 0");       // inside a Serializable callback?
    emitter.instruction("je __rt_unser_reserve_base");                          // no
    emitter.instruction("cmp r9, QWORD PTR [rip + _unser_reserved]");           // slots the enclosing payload was promised
    emitter.instruction("cmovl r9, QWORD PTR [rip + _unser_reserved]");         // count the new values after them
    emitter.label("__rt_unser_reserve_base");
    emitter.instruction("mov r10, QWORD PTR [rip + _unser_cap]");               // current capacity
    emitter.instruction("mov r11, rsi");                                        // payload length
    emitter.instruction("shr r11, 1");                                          // a value takes at least two bytes
    emitter.instruction("lea r11, [r11 + r9 + 1]");                             // plus the root slot
    emitter.instruction("mov r8, r11");                                         // the cheap bound
    emitter.instruction("cmp r11, r10");                                        // can this payload possibly overflow?
    emitter.instruction("jbe __rt_unser_reserve_keep");                         // no: that bound is enough
    // -- every value ends with a terminator; string bytes and keys are not values --
    emitter.instruction("xor ecx, ecx");                                        // byte cursor
    emitter.instruction("lea r8, [r9 + 1]");                                    // needed slots
    emitter.instruction("xor r9d, r9d");                                        // nesting depth
    emitter.instruction("sub rsp, 8");                                          // align the length parser's calls
    emitter.label("__rt_unser_reserve_scan");
    emitter.instruction("cmp rcx, rsi");                                        // scanned the payload?
    emitter.instruction("jae __rt_unser_reserve_scanned");                      // yes
    emitter.instruction("movzx eax, BYTE PTR [rdi + rcx]");                     // payload byte
    emitter.instruction("add rcx, 1");                                          // next byte
    emitter.instruction("cmp al, 59");                                          // a ';'?
    emitter.instruction("je __rt_unser_reserve_count");                         // count it
    emitter.instruction("cmp al, 125");                                         // a '}'?
    emitter.instruction("je __rt_unser_reserve_close");                         // count it and leave a level
    emitter.instruction("cmp al, 123");                                         // a '{'?
    emitter.instruction("je __rt_unser_reserve_open");                          // enter a level
    emitter.instruction("cmp rcx, rsi");                                        // a type letter needs a following byte
    emitter.instruction("jae __rt_unser_reserve_scanned");                      // none left
    emitter.instruction("cmp BYTE PTR [rdi + rcx], 58");                        // is this a sized token?
    emitter.instruction("jne __rt_unser_reserve_scan");                         // no
    emitter.instruction("add rcx, 1");                                          // skip the ':'
    emitter.instruction("cmp al, 115");                                         // 's': a string
    emitter.instruction("je __rt_unser_reserve_string");                        // skip its bytes
    emitter.instruction("cmp al, 69");                                          // 'E': an enum case
    emitter.instruction("je __rt_unser_reserve_string");                        // skip its name
    emitter.instruction("cmp al, 97");                                          // 'a': an array
    emitter.instruction("je __rt_unser_reserve_array");                         // discount its keys
    emitter.instruction("cmp al, 79");                                          // 'O': an object
    emitter.instruction("je __rt_unser_reserve_object");                        // skip its class name
    emitter.instruction("cmp al, 67");                                          // 'C': custom data
    emitter.instruction("je __rt_unser_reserve_object");                        // skip its class name
    emitter.instruction("jmp __rt_unser_reserve_scan");                         // a scalar or a reference
    emitter.label("__rt_unser_reserve_count");
    emitter.instruction("add r8, 1");                                           // one more value at most
    emitter.instruction("test r9, r9");                                         // did the first value end?
    emitter.instruction("jz __rt_unser_reserve_scanned");                       // the rest is never read
    emitter.instruction("jmp __rt_unser_reserve_scan");                         // continue
    emitter.label("__rt_unser_reserve_close");
    emitter.instruction("add r8, 1");                                           // the container is a value
    emitter.instruction("sub r9, 1");                                           // leave it
    emitter.instruction("jle __rt_unser_reserve_scanned");                      // the first value ended
    emitter.instruction("jmp __rt_unser_reserve_scan");                         // continue
    emitter.label("__rt_unser_reserve_open");
    emitter.instruction("add r9, 1");                                           // one level deeper
    emitter.instruction("jmp __rt_unser_reserve_scan");                         // continue
    emitter.label("__rt_unser_reserve_string");
    emitter.instruction("call __rt_unser_reserve_uint");                        // byte length
    emitter.instruction("lea rcx, [rcx + rdx + 3]");                            // skip the bytes, ':' and the two quotes
    emitter.instruction("jmp __rt_unser_reserve_scan");                         // the terminator follows
    emitter.label("__rt_unser_reserve_array");
    emitter.instruction("call __rt_unser_reserve_uint");                        // entry count
    emitter.instruction("sub r8, rdx");                                         // each entry has a key terminator
    emitter.instruction("jmp __rt_unser_reserve_scan");                         // continue
    emitter.label("__rt_unser_reserve_object");
    emitter.instruction("mov r11d, eax");                                       // remember which token this is
    emitter.instruction("call __rt_unser_reserve_uint");                        // class name length
    emitter.instruction("lea rcx, [rcx + rdx + 4]");                            // skip the name, ':', the two quotes, ':'
    emitter.instruction("call __rt_unser_reserve_uint");                        // property count or data length
    emitter.instruction("cmp r11d, 67");                                        // custom data?
    emitter.instruction("je __rt_unser_reserve_custom");                        // skip it
    emitter.instruction("sub r8, rdx");                                         // each property has a key terminator
    emitter.instruction("jmp __rt_unser_reserve_scan");                         // continue
    emitter.label("__rt_unser_reserve_custom");
    emitter.instruction("lea rcx, [rcx + rdx + 2]");                            // skip ':{' and the class's own bytes
    emitter.instruction("add r9, 1");                                           // whose '}' follows
    emitter.instruction("jmp __rt_unser_reserve_scan");                         // continue
    emitter.label("__rt_unser_reserve_scanned");
    emitter.instruction("add rsp, 8");                                          // drop the scan's alignment pad
    emitter.label("__rt_unser_reserve_keep");
    // -- remember the promise unless this nested call restores the registry on exit --
    emitter.instruction("cmp QWORD PTR [rip + _unser_legacy_active], 0");       // shared legacy registry?
    emitter.instruction("jne __rt_unser_reserve_store");                        // yes
    emitter.instruction("cmp QWORD PTR [rip + _unser_context], 0");             // reentrant call?
    emitter.instruction("jne __rt_unser_reserve_check");                        // its values do not stay
    emitter.label("__rt_unser_reserve_store");
    emitter.instruction("mov QWORD PTR [rip + _unser_reserved], r8");           // slots promised to this payload
    emitter.label("__rt_unser_reserve_check");
    emitter.instruction("cmp r8, r10");                                         // does it fit?
    emitter.instruction("jle __rt_unser_reserve_done");                         // yes
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the growth frame
    emitter.instruction("sub rsp, 32");                                         // new capacity and buffers
    emitter.instruction("add r10, r10");                                        // at least double
    emitter.instruction("cmp r8, r10");                                         // which is larger?
    emitter.instruction("cmovb r8, r10");                                       // the new capacity
    emitter.instruction("mov QWORD PTR [rbp - 8], r8");                         // keep it
    emitter.instruction("mov rax, r8");                                         // new capacity
    emitter.instruction("shl rax, 3");                                          // bytes of value slots
    emitter.instruction("call __rt_heap_alloc");                                // new value slots
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // keep them
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // new capacity
    emitter.instruction("shl rax, 5");                                          // bytes of home records
    emitter.instruction("call __rt_heap_alloc");                                // new home records
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep them
    // -- move the values, clearing the slots they gain --
    emitter.instruction("mov r9, QWORD PTR [rip + _unser_values_ptr]");         // old buffer
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // new buffer
    emitter.instruction("mov r11, QWORD PTR [rip + _unser_cap]");               // old capacity
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // new capacity
    emitter.instruction("xor ecx, ecx");                                        // word cursor
    emitter.label("__rt_unser_reserve_values");
    emitter.instruction("cmp rcx, r8");                                         // filled the new buffer?
    emitter.instruction("jae __rt_unser_reserve_values_done");                  // yes
    emitter.instruction("xor eax, eax");                                        // a new slot is empty
    emitter.instruction("cmp rcx, r11");                                        // is this an old word?
    emitter.instruction("jae __rt_unser_reserve_values_store");                 // no
    emitter.instruction("mov rax, QWORD PTR [r9 + rcx * 8]");                   // old word
    emitter.label("__rt_unser_reserve_values_store");
    emitter.instruction("mov QWORD PTR [r10 + rcx * 8], rax");                  // write the new word
    emitter.instruction("add rcx, 1");                                          // next word
    emitter.instruction("jmp __rt_unser_reserve_values");                       // continue
    emitter.label("__rt_unser_reserve_values_done");
    // -- move the homes, clearing the slots they gain --
    emitter.instruction("mov r9, QWORD PTR [rip + _unser_homes_ptr]");          // old buffer
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // new buffer
    emitter.instruction("mov r11, QWORD PTR [rip + _unser_cap]");               // old capacity
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // new capacity
    emitter.instruction("shl r11, 2");                                          // old words
    emitter.instruction("shl r8, 2");                                           // new words
    emitter.instruction("xor ecx, ecx");                                        // word cursor
    emitter.label("__rt_unser_reserve_homes");
    emitter.instruction("cmp rcx, r8");                                         // filled the new buffer?
    emitter.instruction("jae __rt_unser_reserve_homes_done");                   // yes
    emitter.instruction("xor eax, eax");                                        // a new slot is empty
    emitter.instruction("cmp rcx, r11");                                        // is this an old word?
    emitter.instruction("jae __rt_unser_reserve_homes_store");                  // no
    emitter.instruction("mov rax, QWORD PTR [r9 + rcx * 8]");                   // old word
    emitter.label("__rt_unser_reserve_homes_store");
    emitter.instruction("mov QWORD PTR [r10 + rcx * 8], rax");                  // write the new word
    emitter.instruction("add rcx, 1");                                          // next word
    emitter.instruction("jmp __rt_unser_reserve_homes");                        // continue
    emitter.label("__rt_unser_reserve_homes_done");
    // -- free grown buffers, then publish the new ones --
    emitter.instruction("mov rax, QWORD PTR [rip + _unser_values_ptr]");        // old value slots
    abi::emit_symbol_address(emitter, "r10", "_unser_values");
    emitter.instruction("cmp rax, r10");                                        // static?
    emitter.instruction("je __rt_unser_reserve_publish");                       // nothing to free
    emitter.instruction("call __rt_heap_free");                                 // release the old value slots
    emitter.instruction("mov rax, QWORD PTR [rip + _unser_homes_ptr]");         // old home records
    emitter.instruction("call __rt_heap_free");                                 // release them
    emitter.label("__rt_unser_reserve_publish");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // new value slots
    emitter.instruction("mov QWORD PTR [rip + _unser_values_ptr], rax");        // publish them
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // new home records
    emitter.instruction("mov QWORD PTR [rip + _unser_homes_ptr], rax");         // publish them
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // new capacity
    emitter.instruction("mov QWORD PTR [rip + _unser_cap], rax");               // publish it
    emitter.instruction("leave");                                               // drop the growth frame
    emitter.label("__rt_unser_reserve_done");
    emitter.instruction("ret");                                                 // the registry holds the payload
    // -- decimal length at the cursor, saturated at the payload length, into rdx --
    emitter.label("__rt_unser_reserve_uint");
    emitter.instruction("xor edx, edx");                                        // value
    emitter.label("__rt_unser_reserve_digit");
    emitter.instruction("cmp rcx, rsi");                                        // payload left?
    emitter.instruction("jae __rt_unser_reserve_uint_done");                    // no
    emitter.instruction("movzx eax, BYTE PTR [rdi + rcx]");                     // next byte
    emitter.instruction("sub eax, 48");                                         // digit value
    emitter.instruction("cmp eax, 9");                                          // a digit?
    emitter.instruction("ja __rt_unser_reserve_uint_done");                     // no
    emitter.instruction("imul rdx, rdx, 10");                                   // shift it
    emitter.instruction("add rdx, rax");                                        // append it
    emitter.instruction("cmp rdx, rsi");                                        // longer than the payload?
    emitter.instruction("cmova rdx, rsi");                                      // saturate so the cursor cannot wrap
    emitter.instruction("add rcx, 1");                                          // next byte
    emitter.instruction("jmp __rt_unser_reserve_digit");                        // continue
    emitter.label("__rt_unser_reserve_uint_done");
    emitter.instruction("ret");                                                 // length in rdx
}
