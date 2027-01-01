//! Purpose:
//! Emits `__rt_web_call_destructors`, which calls the destructor of every object still alive at
//! the end of a request, without releasing anything, as php-src does before it saves the session.
//!
//! Called from:
//! - The request epilogue of `crate::codegen::frame`, after the request's roots are released.
//!
//! Key details:
//! - The heap is walked block by block, so objects held by arrays, by properties or only by a
//!   reference cycle are all reached once, whatever the shape of the graph. Plain and throwable
//!   objects have their own heap kinds; both are visited.
//! - A destructor can allocate into a block the walk already passed, so passes repeat until one
//!   visits nothing. The completion mark keeps each destructor to one call.
//! - Classes whose destructor elephc declares itself (PDO, WeakMap, the image classes) stand for
//!   php-src internal classes, which are freed after the session save: they are left alone.
//! - The visited object stays retained until the next one is, so a destructor cannot make the
//!   allocator merge away the header the walk advances from.
//! - `__rt_call_object_destructor` leaves its in-progress bit on the reference count; it is
//!   cleared so the later release still frees the object. Its completion mark stays.

use crate::codegen::abi;
use crate::codegen::emit::Emitter;
use crate::codegen::platform::Arch;

/// The label of the walk.
pub(in crate::codegen) const LABEL: &str = "__rt_web_call_destructors";

/// Emits the walk for the active target.
pub(super) fn emit(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: web_call_destructors ---");
    emitter.label_global(LABEL);
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the ARM64 body.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("stp x29, x30, [sp, #-48]!");                           // keep the walk position, the retained object and the pass's flag
    emitter.instruction("mov x29, sp");                                         // establish the walk frame
    abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("str x9, [sp, #16]");                                   // start at the first heap block
    emitter.instruction("str xzr, [sp, #24]");                                  // no object is retained yet
    emitter.instruction("str xzr, [sp, #32]");                                  // no object is visited yet
    emitter.label("__rt_web_destructors_loop");
    abi::emit_load_symbol_to_reg(emitter, "x10", "_heap_off", 0);
    abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("add x10, x9, x10");                                    // the end of the used heap, which destructors can move
    emitter.instruction("ldr x9, [sp, #16]");                                   // the block to inspect
    emitter.instruction("cmp x9, x10");                                         // past the last block?
    emitter.instruction("b.hs __rt_web_destructors_done");                      // the pass is over
    emitter.instruction("ldr w10, [x9, #4]");                                   // the block's reference count
    emitter.instruction("cbz w10, __rt_web_destructors_next");                  // free blocks hold no object
    emitter.instruction("tbnz w10, #31, __rt_web_destructors_next");            // a destructor already runs on this object
    emitter.instruction("ldr x11, [x9, #8]");                                   // the block's kind word
    emitter.instruction("and x12, x11, #0xff");                                 // isolate the storage kind
    emitter.instruction("cmp x12, #4");                                         // an object?
    emitter.instruction("b.eq __rt_web_destructors_object");                    // a plain object
    emitter.instruction("cmp x12, #6");                                         // or a throwable one?
    emitter.instruction("b.ne __rt_web_destructors_next");                      // only objects have destructors
    emitter.label("__rt_web_destructors_object");
    emitter.instruction("tbnz x11, #14, __rt_web_destructors_next");            // its destructor already ran
    emitter.instruction("ldr x12, [x9, #16]");                                  // the object's class id
    abi::emit_load_symbol_to_reg(emitter, "x10", "_class_destruct_count", 0);
    emitter.instruction("cmp x12, x10");                                        // is the class id in the table?
    emitter.instruction("b.hs __rt_web_destructors_visit");                     // a runtime-made class is offered to the helper
    abi::emit_symbol_address(emitter, "x10", "_class_destruct_internal");
    emitter.instruction("ldr x10, [x10, x12, lsl #3]");                         // is the destructor one elephc declares?
    emitter.instruction("cbnz x10, __rt_web_destructors_next");                 // internal objects are freed after the session save
    emitter.label("__rt_web_destructors_visit");
    emitter.instruction("mov x9, #1");                                          // a destructor can put objects behind the walk
    emitter.instruction("str x9, [sp, #32]");                                   // so this pass is followed by another
    emitter.instruction("ldr x0, [sp, #16]");                                   // the block
    emitter.instruction("add x0, x0, #16");                                     // its object
    emitter.instruction("bl __rt_incref");                                      // retain it across the call and the advance
    emitter.instruction("ldr x0, [sp, #24]");                                   // the previously retained object
    emitter.instruction("ldr x9, [sp, #16]");                                   // the block
    emitter.instruction("add x9, x9, #16");                                     // its object
    emitter.instruction("str x9, [sp, #24]");                                   // is now the retained one
    emitter.instruction("cbz x0, __rt_web_destructors_call");                   // nothing to drop on the first visit
    emitter.instruction("bl __rt_decref_any");                                  // drop the previous object's extra reference
    emitter.label("__rt_web_destructors_call");
    emitter.instruction("ldr x0, [sp, #24]");                                   // pass the object to its destructor
    emitter.instruction("bl __rt_call_object_destructor");                      // run it once, keeping the object alive
    emitter.instruction("ldr x0, [sp, #24]");                                   // the object again
    emitter.instruction("ldr w9, [x0, #-12]");                                  // its reference count
    emitter.instruction("and w9, w9, #0x7fffffff");                             // clear the in-progress bit
    emitter.instruction("str w9, [x0, #-12]");                                  // so the last release frees the object
    emitter.label("__rt_web_destructors_next");
    emitter.instruction("ldr x9, [sp, #16]");                                   // the block just inspected
    emitter.instruction("ldr w10, [x9]");                                       // its payload size
    emitter.instruction("add x9, x9, x10");                                     // skip the payload
    emitter.instruction("add x9, x9, #16");                                     // and the header
    emitter.instruction("str x9, [sp, #16]");                                   // the next block
    emitter.instruction("b __rt_web_destructors_loop");                         // continue the walk
    emitter.label("__rt_web_destructors_done");
    emitter.instruction("ldr x0, [sp, #24]");                                   // the last retained object
    emitter.instruction("cbz x0, __rt_web_destructors_again");                  // there was none
    emitter.instruction("str xzr, [sp, #24]");                                  // it is no longer retained
    emitter.instruction("bl __rt_decref_any");                                  // drop its extra reference
    emitter.label("__rt_web_destructors_again");
    emitter.instruction("ldr x9, [sp, #32]");                                   // did this pass visit an object?
    emitter.instruction("cbz x9, __rt_web_destructors_ret");                    // every live object has been seen
    emitter.instruction("str xzr, [sp, #32]");                                  // start a new pass
    abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("str x9, [sp, #16]");                                   // from the first heap block
    emitter.instruction("b __rt_web_destructors_loop");                         // the visited objects are marked and are skipped
    emitter.label("__rt_web_destructors_ret");
    emitter.instruction("ldp x29, x30, [sp], #48");                             // restore the caller's frame
    emitter.instruction("ret");                                                 // return to the request epilogue
}

/// Emits the x86_64 body.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller's frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the walk frame
    emitter.instruction("sub rsp, 32");                                         // keep the walk position, the retained object and the pass's flag
    abi::emit_symbol_address(emitter, "r10", "_heap_buf");
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // start at the first heap block
    emitter.instruction("mov QWORD PTR [rbp - 16], 0");                         // no object is retained yet
    emitter.instruction("mov QWORD PTR [rbp - 24], 0");                         // no object is visited yet
    emitter.label("__rt_web_destructors_loop");
    abi::emit_load_symbol_to_reg(emitter, "r11", "_heap_off", 0);
    abi::emit_symbol_address(emitter, "r10", "_heap_buf");
    emitter.instruction("add r11, r10");                                        // the end of the used heap, which destructors can move
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // the block to inspect
    emitter.instruction("cmp r10, r11");                                        // past the last block?
    emitter.instruction("jae __rt_web_destructors_done");                       // the walk is over
    emitter.instruction("mov eax, DWORD PTR [r10 + 4]");                        // the block's reference count
    emitter.instruction("test eax, eax");                                       // free blocks hold no object
    emitter.instruction("jz __rt_web_destructors_next");                        // skip them
    emitter.instruction("js __rt_web_destructors_next");                        // a destructor already runs on this object
    emitter.instruction("mov rax, QWORD PTR [r10 + 8]");                        // the block's kind word
    emitter.instruction("cmp al, 4");                                           // an object?
    emitter.instruction("je __rt_web_destructors_object");                      // a plain object
    emitter.instruction("cmp al, 6");                                           // or a throwable one?
    emitter.instruction("jne __rt_web_destructors_next");                       // only objects have destructors
    emitter.label("__rt_web_destructors_object");
    emitter.instruction("test rax, 0x4000");                                    // did its destructor already run?
    emitter.instruction("jnz __rt_web_destructors_next");                       // it runs once
    emitter.instruction("mov rcx, QWORD PTR [r10 + 16]");                       // the object's class id
    abi::emit_cmp_reg_to_symbol(emitter, "rcx", "_class_destruct_count");
    emitter.instruction("jae __rt_web_destructors_visit");                      // a runtime-made class is offered to the helper
    abi::emit_symbol_address(emitter, "r11", "_class_destruct_internal");
    emitter.instruction("cmp QWORD PTR [r11 + rcx * 8], 0");                    // is the destructor one elephc declares?
    emitter.instruction("jne __rt_web_destructors_next");                       // internal objects are freed after the session save
    emitter.label("__rt_web_destructors_visit");
    emitter.instruction("mov QWORD PTR [rbp - 24], 1");                         // a destructor can put objects behind the walk
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the block
    emitter.instruction("add rax, 16");                                         // its object
    emitter.instruction("call __rt_incref");                                    // retain it across the call and the advance
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // the previously retained object
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // the block
    emitter.instruction("add r10, 16");                                         // its object
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // is now the retained one
    emitter.instruction("test rax, rax");                                       // anything to drop?
    emitter.instruction("jz __rt_web_destructors_call");                        // nothing on the first visit
    emitter.instruction("call __rt_decref_any");                                // drop the previous object's extra reference
    emitter.label("__rt_web_destructors_call");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // pass the object to its destructor
    emitter.instruction("call __rt_call_object_destructor");                    // run it once, keeping the object alive
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // the object again
    emitter.instruction("and DWORD PTR [rax - 12], 0x7fffffff");                // clear the in-progress bit so the last release frees it
    emitter.label("__rt_web_destructors_next");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // the block just inspected
    emitter.instruction("mov eax, DWORD PTR [r10]");                            // its payload size
    emitter.instruction("lea r10, [r10 + rax + 16]");                           // skip the header and the payload
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // the next block
    emitter.instruction("jmp __rt_web_destructors_loop");                       // continue the walk
    emitter.label("__rt_web_destructors_done");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // the last retained object
    emitter.instruction("test rax, rax");                                       // was there one?
    emitter.instruction("jz __rt_web_destructors_again");                       // nothing to drop
    emitter.instruction("mov QWORD PTR [rbp - 16], 0");                         // it is no longer retained
    emitter.instruction("call __rt_decref_any");                                // drop its extra reference
    emitter.label("__rt_web_destructors_again");
    emitter.instruction("cmp QWORD PTR [rbp - 24], 0");                         // did this pass visit an object?
    emitter.instruction("je __rt_web_destructors_ret");                         // every live object has been seen
    emitter.instruction("mov QWORD PTR [rbp - 24], 0");                         // start a new pass
    abi::emit_symbol_address(emitter, "r10", "_heap_buf");
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // from the first heap block
    emitter.instruction("jmp __rt_web_destructors_loop");                       // the visited objects are marked and are skipped
    emitter.label("__rt_web_destructors_ret");
    emitter.instruction("leave");                                               // restore the caller's frame
    emitter.instruction("ret");                                                 // return to the request epilogue
}
