//! Purpose:
//! Emits the two runtime helpers behind php's shutdown destructor order.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` (definitions).
//! - `crate::codegen::frame::emit_main_epilogue`, which runs them before any global or local is
//!   released.
//!
//! Key details:
//! - php-src `shutdown_destructors` first walks the symbol table backwards and destroys every
//!   plain object variable whose refcount is one, then `zend_objects_store_call_destructors`
//!   runs the destructor of every object still alive in creation (handle) order, with every
//!   global still intact. Only afterwards are the globals freed.
//! - `__rt_shutdown_release_sole_object` is the first step for ONE variable: the slot holds an
//!   object, or a boxed Mixed that holds one, and nothing else owns it, so it is emptied and
//!   released (its destructor runs inside that release).
//! - `__rt_shutdown_call_destructors` is the second step. It walks the physical heap for live
//!   object blocks that have a destructor not yet called and records each in a heap-allocated
//!   table indexed by handle (handles are dense), then calls them in handle order like
//!   `zend_objects_store_call_destructors`. Every entry is revalidated before its call, because an
//!   earlier destructor may have freed the block. It repeats until no object is pending. When the
//!   heap has no room for the table it falls back to finding the oldest pending object by a full
//!   walk for each call: slower, same order.
//! - The destructor entry leaves the "destruction in progress" bit on the refcount, which only
//!   the free path expects; the object stays alive here, so the bit is cleared again.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;


/// Emits both shutdown helpers for the active target.
pub(crate) fn emit_shutdown_destructors(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_release_sole_object_aarch64(emitter);
            emit_call_destructors_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_release_sole_object_x86_64(emitter);
            emit_call_destructors_x86_64(emitter);
        }
    }
}

/// `x0` = address of the variable slot, `x1` = 1 when the slot holds a boxed Mixed.
fn emit_release_sole_object_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_release_sole_object ---");
    emitter.label_global("__rt_shutdown_release_sole_object");
    emitter.instruction("ldr x9, [x0]");                                        // load the variable's value
    emitter.instruction("cbz x9, __rt_shutdown_sole_ret");                      // an empty slot owns nothing
    emitter.instruction("mov x10, #-4");                                        // build the null sentinel 0x7ffffffffffffffe
    emitter.instruction("lsr x10, x10, #1");                                    // an unset or null variable holds it
    emitter.instruction("cmp x9, x10");                                         // compare the slot value
    emitter.instruction("b.eq __rt_shutdown_sole_ret");                         // a null variable owns nothing
    emitter.instruction("mov x12, x9");                                         // an unboxed slot holds the object itself
    emitter.instruction("cbz x1, __rt_shutdown_sole_object");                   // plain object slot
    emitter.instruction("ldr w10, [x9, #-12]");                                 // the box's owner count
    emitter.instruction("cmp w10, #1");                                         // a shared box is a php reference: left to the free
    emitter.instruction("b.ne __rt_shutdown_sole_ret");                         // not the only owner
    emitter.instruction("ldr x10, [x9]");                                       // the box's runtime tag
    emitter.instruction("cmp x10, #6");                                         // only an object payload qualifies
    emitter.instruction("b.ne __rt_shutdown_sole_ret");                         // scalars, strings and arrays are not destroyed here
    emitter.instruction("ldr x12, [x9, #8]");                                   // the boxed object
    emitter.label("__rt_shutdown_sole_object");
    emitter.instruction("cbz x12, __rt_shutdown_sole_ret");                     // a null payload has nothing to destroy
    emitter.instruction("mov x10, #-4");                                        // build the null sentinel 0x7ffffffffffffffe
    emitter.instruction("lsr x10, x10, #1");                                    // a null object payload holds it
    emitter.instruction("cmp x12, x10");                                        // compare the payload
    emitter.instruction("b.eq __rt_shutdown_sole_ret");                         // nothing to destroy
    emitter.instruction("ldr w10, [x12, #-12]");                                // the object's owner count
    emitter.instruction("cmp w10, #1");                                         // another owner keeps it alive past this variable
    emitter.instruction("b.ne __rt_shutdown_sole_ret");                         // shared or already being destroyed
    emitter.instruction("ldr x10, [x12, #-8]");                                 // the object's heap kind word
    emitter.instruction("and x10, x10, #0xff");                                 // keep the public kind byte
    emitter.instruction("cmp x10, #4");                                         // a heap object instance
    emitter.instruction("b.ne __rt_shutdown_sole_ret");                         // not an object block
    abi::emit_symbol_address(emitter, "x13", "_shutdown_released");
    emitter.instruction("ldr x14, [x13]");                                      // count this release so the epilogue repeats the walk
    emitter.instruction("add x14, x14, #1");                                    // one more variable released
    emitter.instruction("str x14, [x13]");                                      // keep the count
    emitter.instruction("str xzr, [x0]");                                       // empty the variable before its destructor can read it
    emitter.instruction("mov x0, x9");                                          // release the value the slot held
    emitter.instruction("cbz x1, __rt_shutdown_sole_decref_object");            // an object slot releases the object
    emitter.instruction("b __rt_decref_mixed");                                 // a box slot releases the box and, with it, the object
    emitter.label("__rt_shutdown_sole_decref_object");
    emitter.instruction("b __rt_decref_object");                                // run the destructor and free the object
    emitter.label("__rt_shutdown_sole_ret");
    emitter.instruction("ret");                                                 // nothing to release
}

/// `rdi` = address of the variable slot, `rsi` = 1 when the slot holds a boxed Mixed.
fn emit_release_sole_object_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_release_sole_object ---");
    emitter.label_global("__rt_shutdown_release_sole_object");
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // load the variable's value
    emitter.instruction("test r9, r9");                                         // an empty slot owns nothing
    emitter.instruction("jz __rt_shutdown_sole_ret");                           // nothing to release
    emitter.instruction("mov r10, 0x7ffffffffffffffe");                         // the null sentinel of an unset variable
    emitter.instruction("cmp r9, r10");                                         // compare the slot value
    emitter.instruction("je __rt_shutdown_sole_ret");                           // a null variable owns nothing
    emitter.instruction("mov r8, r9");                                          // an unboxed slot holds the object itself
    emitter.instruction("test rsi, rsi");                                       // object slot?
    emitter.instruction("jz __rt_shutdown_sole_object");                        // plain object slot
    emitter.instruction("cmp DWORD PTR [r9 - 12], 1");                          // a shared box is a php reference: left to the free
    emitter.instruction("jne __rt_shutdown_sole_ret");                          // not the only owner
    emitter.instruction("cmp QWORD PTR [r9], 6");                               // only an object payload qualifies
    emitter.instruction("jne __rt_shutdown_sole_ret");                          // scalars, strings and arrays are not destroyed here
    emitter.instruction("mov r8, QWORD PTR [r9 + 8]");                          // the boxed object
    emitter.label("__rt_shutdown_sole_object");
    emitter.instruction("test r8, r8");                                         // a null payload has nothing to destroy
    emitter.instruction("jz __rt_shutdown_sole_ret");                           // nothing to release
    emitter.instruction("mov r10, 0x7ffffffffffffffe");                         // the null sentinel of a null object payload
    emitter.instruction("cmp r8, r10");                                         // compare the payload
    emitter.instruction("je __rt_shutdown_sole_ret");                           // nothing to destroy
    emitter.instruction("cmp DWORD PTR [r8 - 12], 1");                          // another owner keeps it alive past this variable
    emitter.instruction("jne __rt_shutdown_sole_ret");                          // shared or already being destroyed
    emitter.instruction("movzx r10d, BYTE PTR [r8 - 8]");                       // the public heap kind byte
    emitter.instruction("cmp r10d, 4");                                         // a heap object instance
    emitter.instruction("jne __rt_shutdown_sole_ret");                          // not an object block
    abi::emit_symbol_address(emitter, "r11", "_shutdown_released");
    emitter.instruction("add QWORD PTR [r11], 1");                              // count this release so the epilogue repeats the walk
    emitter.instruction("mov QWORD PTR [rdi], 0");                              // empty the variable before its destructor can read it
    emitter.instruction("mov rax, r9");                                         // release the value the slot held
    emitter.instruction("test rsi, rsi");                                       // box or object?
    emitter.instruction("jz __rt_shutdown_sole_decref_object");                 // an object slot releases the object
    emitter.instruction("jmp __rt_decref_mixed");                               // a box slot releases the box and, with it, the object
    emitter.label("__rt_shutdown_sole_decref_object");
    emitter.instruction("jmp __rt_decref_object");                              // run the destructor and free the object
    emitter.label("__rt_shutdown_sole_ret");
    emitter.instruction("ret");                                                 // nothing to release
}

/// Frame: `[sp]` best, `+8` best/max handle, `+16` cursor, `+24` end, `+32` pending count, `+40`
/// next block, `+48` candidate, `+56` mode (0 select, 1 measure, 2 fill), `+64` handle table,
/// `+72` table bytes, `+80` table index, `+96` saved frame pointer and return address.
fn emit_call_destructors_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_call_destructors ---");
    emitter.label_global("__rt_shutdown_call_destructors");
    emitter.instruction("sub sp, sp, #112");                                    // reserve the walker frame
    emitter.instruction("stp x29, x30, [sp, #96]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #96");                                    // establish the walker frame pointer
    // -- measure: count the pending objects and find the largest handle --
    emitter.label("__rt_shutdown_destructors_measure");
    emitter.instruction("mov x9, #1");                                          // mode 1 = measure
    emitter.instruction("str x9, [sp, #56]");                                   // keep the mode
    emitter.instruction("str xzr, [sp, #0]");                                   // no candidate
    emitter.instruction("str xzr, [sp, #8]");                                   // largest handle so far
    emitter.instruction("str xzr, [sp, #32]");                                  // pending count
    emitter.instruction("b __rt_shutdown_destructors_start");                   // walk the heap
    // -- select: no table room, so the oldest pending object is found by a full walk --
    emitter.label("__rt_shutdown_destructors_select");
    emitter.instruction("str xzr, [sp, #56]");                                  // mode 0 = select
    emitter.instruction("str xzr, [sp, #0]");                                   // no candidate
    emitter.instruction("movn x9, #0");                                         // the largest handle
    emitter.instruction("str x9, [sp, #8]");                                    // best handle starts above every real one
    emitter.instruction("str xzr, [sp, #32]");                                  // pending count
    emitter.instruction("b __rt_shutdown_destructors_start");                   // walk the heap
    emitter.label("__rt_shutdown_destructors_start");
    abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("str x9, [sp, #16]");                                   // walk from the first physical block
    abi::emit_load_symbol_to_reg(emitter, "x10", "_heap_off", 0);
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the heap base after the symbol load
    emitter.instruction("add x10, x9, x10");                                    // the exclusive heap end
    emitter.instruction("str x10, [sp, #24]");                                  // keep the heap end
    emitter.label("__rt_shutdown_destructors_walk");
    emitter.instruction("ldr x0, [sp, #16]");                                   // the current block header
    emitter.instruction("ldr x9, [sp, #24]");                                   // the heap end
    emitter.instruction("cmp x0, x9");                                          // stop at the bump extent
    emitter.instruction("b.hs __rt_shutdown_destructors_walked");               // no block remains
    emitter.instruction("sub x10, x9, x0");                                     // bytes left for a header
    emitter.instruction("cmp x10, #16");                                        // a whole header must remain
    emitter.instruction("b.lo __rt_shutdown_destructors_walked");               // truncated header
    emitter.instruction("ldr w10, [x0]");                                       // the block's payload size
    emitter.instruction("cmp x10, #8");                                         // every block holds at least eight bytes
    emitter.instruction("b.lo __rt_shutdown_destructors_walked");               // malformed block
    emitter.instruction("add x10, x10, #16");                                   // include the header
    emitter.instruction("add x11, x0, x10");                                    // the next block boundary
    emitter.instruction("cmp x11, x9");                                         // the block must fit
    emitter.instruction("b.hi __rt_shutdown_destructors_walked");               // corrupted size
    emitter.instruction("str x11, [sp, #40]");                                  // remember where the walk continues
    emitter.instruction("ldr w12, [x0, #4]");                                   // the owner count
    emitter.instruction("cbz w12, __rt_shutdown_destructors_next");             // free-list block
    emitter.instruction("tbnz w12, #31, __rt_shutdown_destructors_next");       // destruction already in progress
    emitter.instruction("ldr x13, [x0, #8]");                                   // the kind word
    emitter.instruction("and x14, x13, #0xff");                                 // the public kind byte
    emitter.instruction("cmp x14, #4");                                         // only object instances
    emitter.instruction("b.ne __rt_shutdown_destructors_next");                 // other heap kinds
    emitter.instruction("tbnz x13, #14, __rt_shutdown_destructors_next");       // its destructor already ran
    emitter.instruction("add x0, x0, #16");                                     // the object payload
    emitter.instruction("bl __rt_shutdown_has_destructor");                     // does its class declare __destruct?
    emitter.instruction("cbz x0, __rt_shutdown_destructors_next");              // no __destruct to run
    emitter.instruction("ldr x0, [sp, #40]");                                   // the next block boundary
    emitter.instruction("ldr x12, [sp, #16]");                                  // this block's header
    emitter.instruction("add x12, x12, #16");                                   // the object payload
    emitter.instruction("str x12, [sp, #48]");                                  // keep the candidate across the handle lookup
    emitter.instruction("ldr x13, [sp, #32]");                                  // pending count
    emitter.instruction("add x13, x13, #1");                                    // count this object
    emitter.instruction("str x13, [sp, #32]");                                  // keep the count
    emitter.instruction("mov x0, x12");                                         // the handle lookup takes the payload
    emitter.instruction("bl __rt_object_handle_of");                            // x0 = creation-order handle
    emitter.instruction("ldr x9, [sp, #56]");                                   // the walk mode
    emitter.instruction("cbz x9, __rt_shutdown_destructors_best");              // select the oldest
    emitter.instruction("cmp x9, #1");                                          // measure?
    emitter.instruction("b.eq __rt_shutdown_destructors_max");                  // track the largest handle
    emitter.instruction("ldr x10, [sp, #64]");                                  // fill: the handle table
    emitter.instruction("ldr x11, [sp, #48]");                                  // the object
    emitter.instruction("str x11, [x10, x0, lsl #3]");                          // table[handle] = object
    emitter.instruction("b __rt_shutdown_destructors_next");                    // next block
    emitter.label("__rt_shutdown_destructors_max");
    emitter.instruction("ldr x9, [sp, #8]");                                    // the largest handle so far
    emitter.instruction("cmp x0, x9");                                          // a larger one?
    emitter.instruction("b.ls __rt_shutdown_destructors_next");                 // no
    emitter.instruction("str x0, [sp, #8]");                                    // new largest handle
    emitter.instruction("b __rt_shutdown_destructors_next");                    // next block
    emitter.label("__rt_shutdown_destructors_best");
    emitter.instruction("ldr x9, [sp, #8]");                                    // the best handle so far
    emitter.instruction("cmp x0, x9");                                          // an older object wins
    emitter.instruction("b.hs __rt_shutdown_destructors_next");                 // not older
    emitter.instruction("str x0, [sp, #8]");                                    // new best handle
    emitter.instruction("ldr x10, [sp, #48]");                                  // the candidate
    emitter.instruction("str x10, [sp, #0]");                                   // new best object
    emitter.label("__rt_shutdown_destructors_next");
    emitter.instruction("ldr x9, [sp, #40]");                                   // the next block
    emitter.instruction("str x9, [sp, #16]");                                   // advance the walk
    emitter.instruction("b __rt_shutdown_destructors_walk");                    // visit it
    emitter.label("__rt_shutdown_destructors_walked");
    emitter.instruction("ldr x9, [sp, #56]");                                   // the walk mode
    emitter.instruction("cbz x9, __rt_shutdown_destructors_run_best");          // select finished
    emitter.instruction("cmp x9, #1");                                          // measure finished?
    emitter.instruction("b.eq __rt_shutdown_destructors_sized");                // size the table
    emitter.instruction("b __rt_shutdown_destructors_ordered");                 // fill finished: call in handle order
    // -- select mode: run the oldest pending destructor, then walk again --
    emitter.label("__rt_shutdown_destructors_run_best");
    emitter.instruction("ldr x0, [sp, #0]");                                    // the oldest pending object
    emitter.instruction("cbz x0, __rt_shutdown_destructors_done");              // none left
    emitter.instruction("str x0, [sp, #48]");                                   // keep it across the call
    emitter.instruction("bl __rt_call_object_destructor");                      // run __destruct and mark it called
    emitter.instruction("ldr x0, [sp, #48]");                                   // the object, still alive
    emitter.instruction("ldr w9, [x0, #-12]");                                  // its owner count word
    emitter.instruction("and w9, w9, #0x7fffffff");                             // clear the free-path guard the entry set
    emitter.instruction("str w9, [x0, #-12]");                                  // the object keeps its real owner count
    abi::emit_load_symbol_to_reg(emitter, "x9", "_exc_value", 0);
    emitter.instruction("cbnz x9, __rt_shutdown_destructors_done");             // a destructor threw: the caller propagates it
    emitter.instruction("b __rt_shutdown_destructors_select");                  // walk again: the heap changed
    // -- measure finished: build the handle table when the heap has room for it --
    emitter.label("__rt_shutdown_destructors_sized");
    emitter.instruction("ldr x9, [sp, #32]");                                   // pending count
    emitter.instruction("cbz x9, __rt_shutdown_destructors_done");              // nothing pending
    emitter.instruction("ldr x9, [sp, #8]");                                    // the largest handle
    emitter.instruction("add x9, x9, #1");                                      // slots 0..=largest
    emitter.instruction("lsl x9, x9, #3");                                      // table bytes
    emitter.instruction("str x9, [sp, #72]");                                   // keep the table size
    abi::emit_load_symbol_to_reg(emitter, "x10", "_heap_max", 0);
    abi::emit_load_symbol_to_reg(emitter, "x11", "_heap_off", 0);
    emitter.instruction("sub x10, x10, x11");                                   // bump room left
    emitter.instruction("add x11, x9, #256");                                   // the table plus header and slack
    emitter.instruction("cmp x10, x11");                                        // enough room?
    emitter.instruction("b.lo __rt_shutdown_destructors_select");               // no: find each oldest object by walking
    emitter.instruction("mov x0, x9");                                          // table bytes
    emitter.instruction("bl __rt_heap_alloc");                                  // x0 = table
    emitter.instruction("str x0, [sp, #64]");                                   // keep the table
    emitter.instruction("ldr x9, [sp, #72]");                                   // table bytes
    emitter.label("__rt_shutdown_destructors_zero");
    emitter.instruction("sub x9, x9, #8");                                      // next word, from the end
    emitter.instruction("str xzr, [x0, x9]");                                   // clear it
    emitter.instruction("cbnz x9, __rt_shutdown_destructors_zero");             // until the start
    emitter.instruction("mov x9, #2");                                          // mode 2 = fill
    emitter.instruction("str x9, [sp, #56]");                                   // keep the mode
    emitter.instruction("b __rt_shutdown_destructors_start");                   // walk again, recording every object by handle
    // -- fill finished: call the destructors in handle order --
    emitter.label("__rt_shutdown_destructors_ordered");
    emitter.instruction("mov x9, #1");                                          // first handle
    emitter.instruction("str x9, [sp, #80]");                                   // table index
    emitter.label("__rt_shutdown_destructors_step");
    emitter.instruction("ldr x9, [sp, #80]");                                   // table index
    emitter.instruction("ldr x10, [sp, #8]");                                   // the largest handle
    emitter.instruction("cmp x9, x10");                                         // past the end?
    emitter.instruction("b.hi __rt_shutdown_destructors_table_done");           // every handle visited
    emitter.instruction("ldr x10, [sp, #64]");                                  // the table
    emitter.instruction("ldr x0, [x10, x9, lsl #3]");                           // the object recorded for this handle
    emitter.instruction("cbz x0, __rt_shutdown_destructors_step_next");         // no object had it
    emitter.instruction("str x0, [sp, #48]");                                   // keep it
    emitter.instruction("bl __rt_object_handle_of");                            // is the block still this handle's object?
    emitter.instruction("ldr x9, [sp, #80]");                                   // table index
    emitter.instruction("cmp x0, x9");                                          // freed or reused by another object
    emitter.instruction("b.ne __rt_shutdown_destructors_step_next");            // skip it
    emitter.instruction("ldr x0, [sp, #48]");                                   // the object
    emitter.instruction("ldr w9, [x0, #-12]");                                  // its owner count word
    emitter.instruction("cbz w9, __rt_shutdown_destructors_step_next");         // freed
    emitter.instruction("tbnz w9, #31, __rt_shutdown_destructors_step_next");   // being destroyed
    emitter.instruction("ldr x10, [x0, #-8]");                                  // the kind word
    emitter.instruction("and x11, x10, #0xff");                                 // the public kind byte
    emitter.instruction("cmp x11, #4");                                         // still an object instance
    emitter.instruction("b.ne __rt_shutdown_destructors_step_next");            // reused as something else
    emitter.instruction("tbnz x10, #14, __rt_shutdown_destructors_step_next");  // its destructor already ran
    emitter.instruction("bl __rt_shutdown_has_destructor");                     // a reused block may hold another class
    emitter.instruction("cbz x0, __rt_shutdown_destructors_step_next");         // nothing to run
    emitter.instruction("ldr x0, [sp, #48]");                                   // the object
    emitter.instruction("bl __rt_call_object_destructor");                      // run __destruct and mark it called
    emitter.instruction("ldr x0, [sp, #48]");                                   // the object, still alive
    emitter.instruction("ldr w9, [x0, #-12]");                                  // its owner count word
    emitter.instruction("and w9, w9, #0x7fffffff");                             // clear the free-path guard the entry set
    emitter.instruction("str w9, [x0, #-12]");                                  // the object keeps its real owner count
    abi::emit_load_symbol_to_reg(emitter, "x9", "_exc_value", 0);
    emitter.instruction("cbnz x9, __rt_shutdown_destructors_threw");            // a destructor threw: the caller propagates it
    emitter.label("__rt_shutdown_destructors_step_next");
    emitter.instruction("ldr x9, [sp, #80]");                                   // table index
    emitter.instruction("add x9, x9, #1");                                      // next handle
    emitter.instruction("str x9, [sp, #80]");                                   // keep it
    emitter.instruction("b __rt_shutdown_destructors_step");                    // visit it
    emitter.label("__rt_shutdown_destructors_table_done");
    emitter.instruction("ldr x0, [sp, #64]");                                   // the handle table
    emitter.instruction("bl __rt_heap_free");                                   // release it
    emitter.instruction("b __rt_shutdown_destructors_measure");                 // objects created meanwhile may be pending
    emitter.label("__rt_shutdown_destructors_threw");
    emitter.instruction("ldr x0, [sp, #64]");                                   // the handle table
    emitter.instruction("bl __rt_heap_free");                                   // release it before the throw propagates
    emitter.label("__rt_shutdown_destructors_done");
    emitter.instruction("ldp x29, x30, [sp, #96]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #112");                                    // release the walker frame
    emitter.instruction("ret");                                                 // return to the epilogue

    emitter.blank();
    emitter.comment("--- runtime: shutdown_has_destructor ---");
    emitter.label_global("__rt_shutdown_has_destructor");
    emitter.instruction("ldr x11, [x0]");                                       // the runtime class id of the object payload
    abi::emit_load_symbol_to_reg(emitter, "x10", "_class_destruct_count", 0);
    emitter.instruction("cmp x11, x10");                                        // inside the destructor table?
    emitter.instruction("b.hs __rt_shutdown_no_destructor");                    // dynamic or unknown class
    abi::emit_symbol_address(emitter, "x10", "_class_destruct_ptrs");
    emitter.instruction("ldr x0, [x10, x11, lsl #3]");                          // the class destructor, or 0
    emitter.instruction("ret");                                                 // non-zero when a destructor exists
    emitter.label("__rt_shutdown_no_destructor");
    emitter.instruction("mov x0, #0");                                          // no destructor
    emitter.instruction("ret");                                                 // return
}

/// Frame: `[rbp-8]` best, `-16` best/max handle, `-24` cursor, `-32` end, `-40` next block,
/// `-48` pending count, `-56` candidate, `-64` mode (0 select, 1 measure, 2 fill), `-72` handle
/// table, `-80` table bytes, `-88` table index.
fn emit_call_destructors_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: shutdown_call_destructors ---");
    emitter.label_global("__rt_shutdown_call_destructors");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the walker frame
    emitter.instruction("sub rsp, 96");                                         // reserve the walker slots, keeping 16-byte alignment
    emitter.label("__rt_shutdown_destructors_measure");
    emitter.instruction("mov QWORD PTR [rbp - 64], 1");                         // mode 1 = measure
    emitter.instruction("mov QWORD PTR [rbp - 8], 0");                          // no candidate
    emitter.instruction("mov QWORD PTR [rbp - 16], 0");                         // largest handle so far
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // pending count
    emitter.instruction("jmp __rt_shutdown_destructors_start");                 // walk the heap
    emitter.label("__rt_shutdown_destructors_select");
    emitter.instruction("mov QWORD PTR [rbp - 64], 0");                         // mode 0 = select
    emitter.instruction("mov QWORD PTR [rbp - 8], 0");                          // no candidate
    emitter.instruction("mov QWORD PTR [rbp - 16], -1");                        // best handle starts above every real one
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // pending count
    emitter.label("__rt_shutdown_destructors_start");
    abi::emit_symbol_address(emitter, "rax", "_heap_buf");
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // walk from the first physical block
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_heap_off", 0);
    emitter.instruction("add rcx, QWORD PTR [rbp - 24]");                       // the exclusive heap end
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // keep the heap end
    emitter.label("__rt_shutdown_destructors_walk");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // the current block header
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // the heap end
    emitter.instruction("cmp rdi, rcx");                                        // stop at the bump extent
    emitter.instruction("jae __rt_shutdown_destructors_walked");                // no block remains
    emitter.instruction("mov rdx, rcx");                                        // bytes left for a header
    emitter.instruction("sub rdx, rdi");                                        // heap end minus cursor
    emitter.instruction("cmp rdx, 16");                                         // a whole header must remain
    emitter.instruction("jb __rt_shutdown_destructors_walked");                 // truncated header
    emitter.instruction("mov edx, DWORD PTR [rdi]");                            // the block's payload size
    emitter.instruction("cmp rdx, 8");                                          // every block holds at least eight bytes
    emitter.instruction("jb __rt_shutdown_destructors_walked");                 // malformed block
    emitter.instruction("add rdx, 16");                                         // include the header
    emitter.instruction("lea rsi, [rdi + rdx]");                                // the next block boundary
    emitter.instruction("cmp rsi, rcx");                                        // the block must fit
    emitter.instruction("ja __rt_shutdown_destructors_walked");                 // corrupted size
    emitter.instruction("mov QWORD PTR [rbp - 40], rsi");                       // remember where the walk continues
    emitter.instruction("mov eax, DWORD PTR [rdi + 4]");                        // the owner count
    emitter.instruction("test eax, eax");                                       // free-list block?
    emitter.instruction("jz __rt_shutdown_destructors_next");                   // skip it
    emitter.instruction("test eax, 0x80000000");                                // destruction already in progress?
    emitter.instruction("jnz __rt_shutdown_destructors_next");                  // skip it
    emitter.instruction("mov rax, QWORD PTR [rdi + 8]");                        // the kind word
    emitter.instruction("movzx edx, al");                                       // the public kind byte
    emitter.instruction("cmp edx, 4");                                          // only object instances
    emitter.instruction("jne __rt_shutdown_destructors_next");                  // other heap kinds
    emitter.instruction("test rax, 0x4000");                                    // its destructor already ran?
    emitter.instruction("jnz __rt_shutdown_destructors_next");                  // skip it
    emitter.instruction("add rdi, 16");                                         // the object payload
    emitter.instruction("mov QWORD PTR [rbp - 56], rdi");                       // keep the candidate across the lookups
    emitter.instruction("call __rt_shutdown_has_destructor");                   // does its class declare __destruct?
    emitter.instruction("test rax, rax");                                       // a destructor exists?
    emitter.instruction("jz __rt_shutdown_destructors_next");                   // no __destruct to run
    emitter.instruction("add QWORD PTR [rbp - 48], 1");                         // count this object
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // the handle lookup takes the payload in rax
    emitter.instruction("call __rt_object_handle_of");                          // rax = creation-order handle
    emitter.instruction("mov rcx, QWORD PTR [rbp - 64]");                       // the walk mode
    emitter.instruction("test rcx, rcx");                                       // select?
    emitter.instruction("jz __rt_shutdown_destructors_best");                   // select the oldest
    emitter.instruction("cmp rcx, 1");                                          // measure?
    emitter.instruction("je __rt_shutdown_destructors_max");                    // track the largest handle
    emitter.instruction("mov rdx, QWORD PTR [rbp - 72]");                       // fill: the handle table
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // the object
    emitter.instruction("mov QWORD PTR [rdx + rax * 8], rcx");                  // table[handle] = object
    emitter.instruction("jmp __rt_shutdown_destructors_next");                  // next block
    emitter.label("__rt_shutdown_destructors_max");
    emitter.instruction("cmp rax, QWORD PTR [rbp - 16]");                       // a larger handle?
    emitter.instruction("jbe __rt_shutdown_destructors_next");                  // no
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // new largest handle
    emitter.instruction("jmp __rt_shutdown_destructors_next");                  // next block
    emitter.label("__rt_shutdown_destructors_best");
    emitter.instruction("cmp rax, QWORD PTR [rbp - 16]");                       // an older object wins
    emitter.instruction("jae __rt_shutdown_destructors_next");                  // not older
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // new best handle
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // the candidate
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // new best object
    emitter.label("__rt_shutdown_destructors_next");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // the next block
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // advance the walk
    emitter.instruction("jmp __rt_shutdown_destructors_walk");                  // visit it
    emitter.label("__rt_shutdown_destructors_walked");
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // the walk mode
    emitter.instruction("test rax, rax");                                       // select finished?
    emitter.instruction("jz __rt_shutdown_destructors_run_best");               // call the oldest
    emitter.instruction("cmp rax, 1");                                          // measure finished?
    emitter.instruction("je __rt_shutdown_destructors_sized");                  // size the table
    emitter.instruction("jmp __rt_shutdown_destructors_ordered");               // fill finished: call in handle order
    emitter.label("__rt_shutdown_destructors_run_best");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // the oldest pending object
    emitter.instruction("test rdi, rdi");                                       // none left?
    emitter.instruction("jz __rt_shutdown_destructors_done");                   // finished
    emitter.instruction("call __rt_call_object_destructor");                    // run __destruct and mark it called
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // the object, still alive
    emitter.instruction("and DWORD PTR [rdi - 12], 0x7fffffff");                // clear the free-path guard the entry set
    abi::emit_load_symbol_to_reg(emitter, "rax", "_exc_value", 0);
    emitter.instruction("test rax, rax");                                       // did a destructor throw?
    emitter.instruction("jnz __rt_shutdown_destructors_done");                  // the caller propagates it
    emitter.instruction("jmp __rt_shutdown_destructors_select");                // walk again: the heap changed
    emitter.label("__rt_shutdown_destructors_sized");
    emitter.instruction("cmp QWORD PTR [rbp - 48], 0");                         // anything pending?
    emitter.instruction("je __rt_shutdown_destructors_done");                   // nothing pending
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // the largest handle
    emitter.instruction("add rax, 1");                                          // slots 0..=largest
    emitter.instruction("shl rax, 3");                                          // table bytes
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // keep the table size
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_heap_max", 0);
    abi::emit_load_symbol_to_reg(emitter, "rdx", "_heap_off", 0);
    emitter.instruction("sub rcx, rdx");                                        // bump room left
    emitter.instruction("lea rdx, [rax + 256]");                                // the table plus header and slack
    emitter.instruction("cmp rcx, rdx");                                        // enough room?
    emitter.instruction("jb __rt_shutdown_destructors_select");                 // no: find each oldest object by walking
    emitter.instruction("call __rt_heap_alloc");                                // rax = table
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // keep the table
    emitter.instruction("mov rcx, QWORD PTR [rbp - 80]");                       // table bytes
    emitter.label("__rt_shutdown_destructors_zero");
    emitter.instruction("sub rcx, 8");                                          // next word, from the end
    emitter.instruction("mov QWORD PTR [rax + rcx], 0");                        // clear it
    emitter.instruction("jnz __rt_shutdown_destructors_zero");                  // until the start
    emitter.instruction("mov QWORD PTR [rbp - 64], 2");                         // mode 2 = fill
    emitter.instruction("jmp __rt_shutdown_destructors_start");                 // walk again, recording every object by handle
    emitter.label("__rt_shutdown_destructors_ordered");
    emitter.instruction("mov QWORD PTR [rbp - 88], 1");                         // first handle
    emitter.label("__rt_shutdown_destructors_step");
    emitter.instruction("mov rax, QWORD PTR [rbp - 88]");                       // table index
    emitter.instruction("cmp rax, QWORD PTR [rbp - 16]");                       // past the largest handle?
    emitter.instruction("ja __rt_shutdown_destructors_table_done");             // every handle visited
    emitter.instruction("mov rdx, QWORD PTR [rbp - 72]");                       // the table
    emitter.instruction("mov rax, QWORD PTR [rdx + rax * 8]");                  // the object recorded for this handle
    emitter.instruction("test rax, rax");                                       // no object had it?
    emitter.instruction("jz __rt_shutdown_destructors_step_next");              // skip it
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // keep it
    emitter.instruction("call __rt_object_handle_of");                          // is the block still this handle's object?
    emitter.instruction("cmp rax, QWORD PTR [rbp - 88]");                       // freed or reused by another object
    emitter.instruction("jne __rt_shutdown_destructors_step_next");             // skip it
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // the object
    emitter.instruction("mov eax, DWORD PTR [rdi - 12]");                       // its owner count word
    emitter.instruction("test eax, eax");                                       // freed?
    emitter.instruction("jz __rt_shutdown_destructors_step_next");              // skip it
    emitter.instruction("test eax, 0x80000000");                                // being destroyed?
    emitter.instruction("jnz __rt_shutdown_destructors_step_next");             // skip it
    emitter.instruction("mov rax, QWORD PTR [rdi - 8]");                        // the kind word
    emitter.instruction("movzx edx, al");                                       // the public kind byte
    emitter.instruction("cmp edx, 4");                                          // still an object instance
    emitter.instruction("jne __rt_shutdown_destructors_step_next");             // reused as something else
    emitter.instruction("test rax, 0x4000");                                    // its destructor already ran?
    emitter.instruction("jnz __rt_shutdown_destructors_step_next");             // skip it
    emitter.instruction("call __rt_shutdown_has_destructor");                   // a reused block may hold another class
    emitter.instruction("test rax, rax");                                       // a destructor exists?
    emitter.instruction("jz __rt_shutdown_destructors_step_next");              // nothing to run
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // the object
    emitter.instruction("call __rt_call_object_destructor");                    // run __destruct and mark it called
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // the object, still alive
    emitter.instruction("and DWORD PTR [rdi - 12], 0x7fffffff");                // clear the free-path guard the entry set
    abi::emit_load_symbol_to_reg(emitter, "rax", "_exc_value", 0);
    emitter.instruction("test rax, rax");                                       // did a destructor throw?
    emitter.instruction("jnz __rt_shutdown_destructors_threw");                 // the caller propagates it
    emitter.label("__rt_shutdown_destructors_step_next");
    emitter.instruction("add QWORD PTR [rbp - 88], 1");                         // next handle
    emitter.instruction("jmp __rt_shutdown_destructors_step");                  // visit it
    emitter.label("__rt_shutdown_destructors_table_done");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // the handle table
    emitter.instruction("call __rt_heap_free");                                 // release it
    emitter.instruction("jmp __rt_shutdown_destructors_measure");               // objects created meanwhile may be pending
    emitter.label("__rt_shutdown_destructors_threw");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // the handle table
    emitter.instruction("call __rt_heap_free");                                 // release it before the throw propagates
    emitter.label("__rt_shutdown_destructors_done");
    emitter.instruction("leave");                                               // release the walker frame
    emitter.instruction("ret");                                                 // return to the epilogue

    emitter.blank();
    emitter.comment("--- runtime: shutdown_has_destructor ---");
    emitter.label_global("__rt_shutdown_has_destructor");
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // the runtime class id of the object payload (rdi), result in rax
    abi::emit_cmp_reg_to_symbol(emitter, "rax", "_class_destruct_count");
    emitter.instruction("jae __rt_shutdown_no_destructor");                     // dynamic or unknown class
    abi::emit_symbol_address(emitter, "r10", "_class_destruct_ptrs");
    emitter.instruction("mov rax, QWORD PTR [r10 + rax * 8]");                  // the class destructor, or 0
    emitter.instruction("ret");                                                 // non-zero when a destructor exists
    emitter.label("__rt_shutdown_no_destructor");
    emitter.instruction("xor eax, eax");                                        // no destructor
    emitter.instruction("ret");                                                 // return
}
