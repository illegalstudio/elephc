//! Purpose:
//! Emits the `__rt_closure_bind` runtime helper that implements PHP's
//! `Closure::bind` / `Closure::bindTo` / `Closure::call`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::callables`
//!
//! Key details:
//! - Binding copies the complete runtime descriptor, whatever it captures, and gives the copy its
//!   own owner of every capture the descriptor release drops (heap values, strings, reference
//!   cell leases), then replaces the `this` capture with the new receiver.
//! - A closure that captures no `this` is copied unchanged.
//! - Verified on Linux x86_64; other targets rely on the CI matrix.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_closure_bind` runtime helper for the active target.
///
/// Input: `x0`/`rdi` = source closure descriptor pointer, `x1`/`rsi` = the new
/// `$this` object pointer. Output: `x0`/`rax` = a freshly heap-allocated
/// descriptor copy whose `this` capture is the new receiver. Aborts (exit 1) when
/// an eval adapter rejects the rebinding.
pub(crate) fn emit_closure_bind(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_closure_bind_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: closure bind ---");
    emitter.label_global("__rt_closure_bind");

    // -- frame and argument save --
    emitter.instruction("sub sp, sp, #80");                                     // reserve closure-bind spill slots
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address across helper calls
    emitter.instruction("add x29, sp, #64");                                    // establish a frame pointer for the helper
    emitter.instruction("str x0, [sp, #0]");                                    // save the source descriptor pointer
    emitter.instruction("str x1, [sp, #8]");                                    // save the new $this receiver

    // -- an eval callback adapter is rebound by Magician, then wrapped again --
    // Its two captures are the eval context and the boxed callback, never `$this`, so the
    // native shape check below would abort. Both hooks are installed only when eval support is
    // linked; without them the descriptor stays unsupported exactly as before.
    emitter.instruction("ldr x9, [x0]");                                        // x9 = descriptor kind word
    emitter.instruction(&format!(                                               // is this an eval callback adapter?
        "cmp x9, #{}",
        crate::codegen_support::callable_descriptor::CALLABLE_DESC_KIND_CALLBACK_ADAPTER
    ));
    emitter.instruction("b.ne __rt_closure_bind_native");                       // native descriptors keep the capture-shape path
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_elephc_eval_closure_bind_fn");
    emitter.instruction("ldr x10, [x10]");                                      // x10 = Magician's rebinding callback, or null
    emitter.instruction("cbz x10, __rt_closure_bind_unsupported");              // no eval support linked: keep the fatal answer
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the adapter descriptor
    emitter.instruction("ldr x0, [x9, #64]");                                   // pass the captured eval context
    emitter.instruction("ldr x1, [x9, #80]");                                   // pass the captured boxed callback
    emitter.instruction("ldr x2, [sp, #8]");                                    // pass the raw new $this receiver
    emitter.instruction("add x3, sp, #16");                                     // pass the bound-closure output slot
    emitter.instruction("blr x10");                                             // ask Magician to rebind $this on the eval closure
    emitter.instruction("cbz x0, __rt_closure_bind_unsupported");               // a rejected rebinding keeps the fatal answer
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_elephc_eval_wrap_callback_fn");
    emitter.instruction("ldr x10, [x10]");                                      // x10 = generated adapter wrapper, installed with the eval context
    emitter.instruction("cbz x10, __rt_closure_bind_unsupported");              // no wrapper means no eval context ever existed
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the adapter descriptor
    emitter.instruction("ldr x0, [x9, #64]");                                   // pass the eval context to the wrapper
    emitter.instruction("ldr x1, [sp, #16]");                                   // pass the owned bound closure cell
    emitter.instruction("blr x10");                                             // x0 = adapter descriptor for the bound closure
    emitter.instruction("str x0, [sp, #24]");                                   // park the descriptor while Magician's owner is retired
    emitter.instruction("ldr x0, [sp, #16]");                                   // the wrapper retained its own capture owner
    emitter.instruction("bl __rt_decref_mixed");                                // so drop the owner Magician handed back
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the adapter descriptor
    emitter.instruction("str x0, [sp, #16]");                                   // publish it as the bind result
    emitter.instruction("b __rt_closure_bind_return");                          // return through the shared epilogue
    emitter.label("__rt_closure_bind_native");

    // -- copy every capture, whatever its shape, into a new Closure --
    emitter.instruction("str xzr, [sp, #32]");                                  // default to a closure without captures
    emitter.instruction("ldr x9, [x0, #40]");                                   // x9 = descriptor environment record pointer
    emitter.instruction("cbz x9, __rt_closure_bind_allocate");                  // no environment, no captures
    emitter.instruction("ldr x10, [x9]");                                       // x10 = capture count
    emitter.instruction("str x10, [sp, #32]");                                  // remember how many slots to copy
    emitter.label("__rt_closure_bind_allocate");
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the capture count
    emitter.instruction("mov x0, #64");                                         // the fixed descriptor header
    emitter.instruction("add x0, x0, x10, lsl #4");                             // plus one 16-byte slot per capture
    emitter.instruction("bl __rt_heap_alloc");                                  // x0 = fresh descriptor block
    crate::codegen_support::callable_descriptor::emit_initialize_runtime_descriptor(emitter, "x0");
    emitter.instruction("bl __rt_object_handle_acquire");                       // Closure::bind creates a NEW Closure in PHP, so it takes a new object handle
    emitter.instruction("str x0, [sp, #16]");                                   // save the new descriptor pointer
    emitter.instruction("ldr x1, [sp, #0]");                                    // x1 = source descriptor
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the capture count
    emitter.instruction("mov x14, #0");                                         // start with the first descriptor word
    emitter.instruction("mov x15, #64");                                        // the header size
    emitter.instruction("add x15, x15, x10, lsl #4");                           // offset past the last capture slot
    emitter.label("__rt_closure_bind_copy");
    emitter.instruction("cmp x14, x15");                                        // has the whole descriptor been copied?
    emitter.instruction("b.hs __rt_closure_bind_copied");                       // continue with the capture owners
    emitter.instruction("ldr x2, [x1, x14]");                                   // load a descriptor word
    emitter.instruction("str x2, [x0, x14]");                                   // store it into the bound Closure
    emitter.instruction("add x14, x14, #8");                                    // advance to the next word
    emitter.instruction("b __rt_closure_bind_copy");                            // continue copying

    // -- the bound Closure owns its own captures; $this is replaced afterwards --
    emitter.label("__rt_closure_bind_copied");
    emitter.instruction("str xzr, [sp, #40]");                                  // start with the first capture
    emitter.instruction("str xzr, [sp, #48]");                                  // no $this capture found yet
    emitter.label("__rt_closure_bind_owner");
    emitter.instruction("ldr x13, [sp, #40]");                                  // reload the capture index
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the capture count
    emitter.instruction("cmp x13, x10");                                        // has every capture been visited?
    emitter.instruction("b.hs __rt_closure_bind_this");                         // install the new receiver
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the source descriptor
    emitter.instruction("ldr x10, [x9, #40]");                                  // reload its environment record
    emitter.instruction("ldr x12, [x10, #16]");                                 // x12 = capture binding metadata table
    emitter.instruction("cbz x12, __rt_closure_bind_unsupported");              // untyped captures cannot be retained safely
    emitter.instruction("add x14, x12, x13, lsl #5");                           // x14 = this capture's 32-byte binding entry
    emitter.instruction("ldr x16, [sp, #16]");                                  // reload the bound descriptor
    emitter.instruction("add x16, x16, #64");                                   // address its first capture slot
    emitter.instruction("add x16, x16, x13, lsl #4");                           // address this capture slot
    emitter.instruction("ldr x12, [x14, #8]");                                  // x12 = capture name length
    emitter.instruction("cmp x12, #4");                                         // is the name as long as \"this\"?
    emitter.instruction("b.ne __rt_closure_bind_retain");                       // any other name is an ordinary capture
    emitter.instruction("ldr x11, [x14]");                                      // x11 = capture name bytes
    emitter.instruction("ldr w11, [x11]");                                      // load the four name bytes
    emitter.instruction("movz w15, #0x6874");                                   // low half of \"this\" little-endian
    emitter.instruction("movk w15, #0x7369, lsl #16");                          // high half of \"this\" little-endian
    emitter.instruction("cmp w11, w15");                                        // is this capture $this?
    emitter.instruction("b.ne __rt_closure_bind_retain");                       // no: keep the captured value
    emitter.instruction("str x16, [sp, #48]");                                  // remember the slot of $this
    emitter.instruction("ldr x11, [x14, #16]");                                 // x11 = capture type tag (6=object, 7=mixed)
    emitter.instruction("str x11, [sp, #24]");                                  // save it for the store
    emitter.instruction("b __rt_closure_bind_next");                            // the new receiver is retained instead
    emitter.label("__rt_closure_bind_retain");
    emitter.instruction("ldr x15, [x14, #24]");                                 // load the capture's reference flag
    emitter.instruction("cbnz x15, __rt_closure_bind_reference");               // a reference capture leases its cell
    emitter.instruction("ldr x15, [x14, #16]");                                 // x15 = capture type tag
    emitter.instruction("cmp x15, #1");                                         // is it an owned string?
    emitter.instruction("b.eq __rt_closure_bind_string");                       // strings are copied
    emitter.instruction("cmp x15, #4");                                         // is the capture a refcounted heap value?
    emitter.instruction("b.eq __rt_closure_bind_heap");                         // retain it
    emitter.instruction("cmp x15, #5");                                         // is the capture a refcounted heap value?
    emitter.instruction("b.eq __rt_closure_bind_heap");                         // retain it
    emitter.instruction("cmp x15, #6");                                         // is the capture a refcounted heap value?
    emitter.instruction("b.eq __rt_closure_bind_heap");                         // retain it
    emitter.instruction("cmp x15, #7");                                         // is the capture a refcounted heap value?
    emitter.instruction("b.eq __rt_closure_bind_heap");                         // retain it
    emitter.instruction("cmp x15, #10");                                        // is the capture a refcounted heap value?
    emitter.instruction("b.eq __rt_closure_bind_heap");                         // retain it
    emitter.instruction("cmp x15, #12");                                        // is the capture a refcounted heap value?
    emitter.instruction("b.eq __rt_closure_bind_heap");                         // retain it
    emitter.instruction("b __rt_closure_bind_next");                            // scalars own nothing
    emitter.label("__rt_closure_bind_string");
    emitter.instruction("ldr x1, [x16]");                                       // string capture pointer
    emitter.instruction("ldr x2, [x16, #8]");                                   // string capture length
    emitter.instruction("bl __rt_str_persist");                                 // the bound Closure releases its own copy
    emitter.instruction("ldr x13, [sp, #40]");                                  // reload the capture index
    emitter.instruction("ldr x16, [sp, #16]");                                  // reload the bound descriptor
    emitter.instruction("add x16, x16, #64");                                   // address its first capture slot
    emitter.instruction("add x16, x16, x13, lsl #4");                           // address this capture slot
    emitter.instruction("str x1, [x16]");                                       // publish the owned pointer
    emitter.instruction("str x2, [x16, #8]");                                   // publish its length
    emitter.instruction("b __rt_closure_bind_next");                            // continue with the next capture
    emitter.label("__rt_closure_bind_reference");
    emitter.instruction("ldr x0, [x16]");                                       // x0 = captured reference address
    emitter.instruction("bl __rt_reference_cell_owner");                        // x0 = the managed cell behind it, or zero
    emitter.instruction("bl __rt_incref");                                      // lease the cell for the bound Closure
    emitter.instruction("b __rt_closure_bind_next");                            // continue with the next capture
    emitter.label("__rt_closure_bind_heap");
    emitter.instruction("ldr x0, [x16]");                                       // pass the captured heap value to the incref helper
    emitter.instruction("bl __rt_incref");                                      // the bound Closure owns its own reference
    emitter.label("__rt_closure_bind_next");
    emitter.instruction("ldr x13, [sp, #40]");                                  // reload the capture index
    emitter.instruction("add x13, x13, #1");                                    // advance to the next capture
    emitter.instruction("str x13, [sp, #40]");                                  // persist the capture index
    emitter.instruction("b __rt_closure_bind_owner");                           // continue retaining captures

    // -- install the new $this, matching the capture representation --
    emitter.label("__rt_closure_bind_this");
    emitter.instruction("ldr x16, [sp, #48]");                                  // x16 = slot of $this, or zero
    emitter.instruction("cbz x16, __rt_closure_bind_return");                   // a closure without $this is only copied
    emitter.instruction("ldr x14, [sp, #24]");                                  // x14 = capture type tag
    emitter.instruction("cmp x14, #7");                                         // a Mixed capture stores a boxed cell, not a raw object
    emitter.instruction("b.eq __rt_closure_bind_box_this");                     // top-level closures use a Mixed $this receiver
    emitter.instruction("ldr x2, [sp, #8]");                                    // x2 = new $this receiver
    emitter.instruction("str x2, [x16]");                                       // replace the captured object with the new receiver
    emitter.instruction("mov x0, x2");                                          // pass the new receiver to the incref helper
    emitter.instruction("bl __rt_incref");                                      // the bound descriptor now owns a reference to $this
    emitter.instruction("b __rt_closure_bind_return");                          // skip the Mixed boxing path
    emitter.label("__rt_closure_bind_box_this");
    emitter.instruction("mov x0, #6");                                          // boxed payload tag 6 = object
    emitter.instruction("ldr x1, [sp, #8]");                                    // payload low word = new $this object pointer
    emitter.instruction("mov x2, #0");                                          // payload high word is unused for objects
    emitter.instruction("bl __rt_mixed_from_value");                            // box (and retain) the receiver into a Mixed cell
    emitter.instruction("ldr x16, [sp, #48]");                                  // reload the slot of $this
    emitter.instruction("str x0, [x16]");                                       // store the boxed Mixed receiver into the capture slot

    // -- return the new descriptor --
    emitter.label("__rt_closure_bind_return");
    emitter.instruction("ldr x0, [sp, #16]");                                   // x0 = bound descriptor result
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // tear down the closure-bind frame
    emitter.instruction("ret");                                                 // return the rebound closure descriptor

    // -- unsupported capture shape: fatal --
    emitter.label("__rt_closure_bind_unsupported");
    emitter.instruction("mov x0, #2");                                          // write the unsupported-bind fatal to stderr
    crate::codegen_support::abi::emit_symbol_address(emitter, "x1", "_closure_bind_unsupported_msg");
    emitter.instruction("mov x2, #54");                                         // byte length of the unsupported-bind fatal message
    emitter.syscall(4);
    crate::codegen_support::abi::emit_exit(emitter, 1);
}

/// Emits the Linux x86_64 `__rt_closure_bind` helper (mirror of the aarch64 path).
fn emit_closure_bind_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: closure bind (x86_64) ---");
    emitter.label_global("__rt_closure_bind");

    // -- frame and argument save --
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish this helper's frame
    emitter.instruction("sub rsp, 64");                                         // reserve spill slots (16-byte aligned)
    emitter.instruction("mov [rsp+0], rdi");                                    // save the source descriptor pointer
    emitter.instruction("mov [rsp+8], rsi");                                    // save the new $this receiver

    // -- an eval callback adapter is rebound by Magician, then wrapped again (see AArch64) --
    emitter.instruction("mov r10, [rdi]");                                      // r10 = descriptor kind word
    emitter.instruction(&format!(                                               // is this an eval callback adapter?
        "cmp r10, {}",
        crate::codegen_support::callable_descriptor::CALLABLE_DESC_KIND_CALLBACK_ADAPTER
    ));
    emitter.instruction("jne __rt_closure_bind_native");                        // native descriptors keep the capture-shape path
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_elephc_eval_closure_bind_fn");
    emitter.instruction("mov r11, [r11]");                                      // r11 = Magician's rebinding callback, or null
    emitter.instruction("test r11, r11");                                       // is eval support linked at all?
    emitter.instruction("jz __rt_closure_bind_unsupported");                    // no: keep the fatal answer
    emitter.instruction("mov r10, [rsp+0]");                                    // reload the adapter descriptor
    emitter.instruction("mov rdi, [r10+64]");                                   // pass the captured eval context
    emitter.instruction("mov rsi, [r10+80]");                                   // pass the captured boxed callback
    emitter.instruction("mov rdx, [rsp+8]");                                    // pass the raw new $this receiver
    emitter.instruction("lea rcx, [rsp+16]");                                   // pass the bound-closure output slot
    emitter.instruction("call r11");                                            // ask Magician to rebind $this on the eval closure
    emitter.instruction("test rax, rax");                                       // was the rebinding accepted?
    emitter.instruction("jz __rt_closure_bind_unsupported");                    // no: keep the fatal answer
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_elephc_eval_wrap_callback_fn");
    emitter.instruction("mov r11, [r11]");                                      // r11 = generated adapter wrapper, installed with the eval context
    emitter.instruction("test r11, r11");                                       // did an eval context ever install it?
    emitter.instruction("jz __rt_closure_bind_unsupported");                    // no wrapper: keep the fatal answer
    emitter.instruction("mov r10, [rsp+0]");                                    // reload the adapter descriptor
    emitter.instruction("mov rdi, [r10+64]");                                   // pass the eval context to the wrapper
    emitter.instruction("mov rsi, [rsp+16]");                                   // pass the owned bound closure cell
    emitter.instruction("call r11");                                            // rax = adapter descriptor for the bound closure
    emitter.instruction("mov [rsp+24], rax");                                   // park the descriptor while Magician's owner is retired
    emitter.instruction("mov rax, [rsp+16]");                                   // the wrapper retained its own capture owner
    emitter.instruction("call __rt_decref_mixed");                              // so drop the owner Magician handed back
    emitter.instruction("mov rax, [rsp+24]");                                   // reload the adapter descriptor
    emitter.instruction("mov [rsp+16], rax");                                   // publish it as the bind result
    emitter.instruction("jmp __rt_closure_bind_return");                        // return through the shared epilogue
    emitter.label("__rt_closure_bind_native");

    // -- copy every capture, whatever its shape, into a new Closure --
    emitter.instruction("mov QWORD PTR [rsp+32], 0");                           // default to a closure without captures
    emitter.instruction("mov r8, [rdi+40]");                                    // r8 = descriptor environment record pointer
    emitter.instruction("test r8, r8");                                         // is there an environment?
    emitter.instruction("jz __rt_closure_bind_allocate");                       // no environment, no captures
    emitter.instruction("mov r9, [r8]");                                        // r9 = capture count
    emitter.instruction("mov [rsp+32], r9");                                    // remember how many slots to copy
    emitter.label("__rt_closure_bind_allocate");
    emitter.instruction("mov rax, [rsp+32]");                                   // reload the capture count
    emitter.instruction("shl rax, 4");                                          // one 16-byte slot per capture
    emitter.instruction("add rax, 64");                                         // plus the fixed descriptor header
    emitter.instruction("call __rt_heap_alloc");                                // rax = fresh descriptor block
    crate::codegen_support::callable_descriptor::emit_initialize_runtime_descriptor(emitter, "rax");
    emitter.instruction("call __rt_object_handle_acquire");                     // Closure::bind creates a NEW Closure in PHP, so it takes a new object handle
    emitter.instruction("mov [rsp+16], rax");                                   // save the new descriptor pointer
    emitter.instruction("mov rsi, [rsp+0]");                                    // rsi = source descriptor
    emitter.instruction("mov rdi, rax");                                        // rdi = destination descriptor
    emitter.instruction("mov rcx, [rsp+32]");                                   // reload the capture count
    emitter.instruction("lea rcx, [rcx*2+8]");                                  // eight header words plus two words per capture
    emitter.instruction("cld");                                                 // copy forward
    emitter.instruction("rep movsq");                                           // copy the descriptor payload word by word

    // -- the bound Closure owns its own captures; $this is replaced afterwards --
    emitter.instruction("mov QWORD PTR [rsp+40], 0");                           // start with the first capture
    emitter.instruction("mov QWORD PTR [rsp+48], 0");                           // no $this capture found yet
    emitter.label("__rt_closure_bind_owner");
    emitter.instruction("mov rcx, [rsp+40]");                                   // reload the capture index
    emitter.instruction("cmp rcx, [rsp+32]");                                   // has every capture been visited?
    emitter.instruction("jae __rt_closure_bind_this");                          // install the new receiver
    emitter.instruction("mov r8, [rsp+0]");                                     // reload the source descriptor
    emitter.instruction("mov r8, [r8+40]");                                     // reload its environment record
    emitter.instruction("mov r8, [r8+16]");                                     // r8 = capture binding metadata table
    emitter.instruction("test r8, r8");                                         // is the capture metadata present?
    emitter.instruction("jz __rt_closure_bind_unsupported");                    // untyped captures cannot be retained safely
    emitter.instruction("mov r10, rcx");                                        // copy the index
    emitter.instruction("shl r10, 5");                                          // each binding entry is 32 bytes
    emitter.instruction("add r8, r10");                                         // r8 = this capture's binding entry
    emitter.instruction("shl rcx, 4");                                          // each capture slot is 16 bytes
    emitter.instruction("mov r9, [rsp+16]");                                    // reload the bound descriptor
    emitter.instruction("lea r9, [r9+rcx+64]");                                 // r9 = this capture slot
    emitter.instruction("cmp QWORD PTR [r8+8], 4");                             // is the name as long as \"this\"?
    emitter.instruction("jne __rt_closure_bind_retain");                        // any other name is an ordinary capture
    emitter.instruction("mov r11, [r8]");                                       // r11 = capture name bytes
    emitter.instruction("cmp DWORD PTR [r11], 0x73696874");                     // is this capture $this?
    emitter.instruction("jne __rt_closure_bind_retain");                        // no: keep the captured value
    emitter.instruction("mov [rsp+48], r9");                                    // remember the slot of $this
    emitter.instruction("mov rax, [r8+16]");                                    // rax = capture type tag (6=object, 7=mixed)
    emitter.instruction("mov [rsp+24], rax");                                   // save it for the store
    emitter.instruction("jmp __rt_closure_bind_next");                          // the new receiver is retained instead
    emitter.label("__rt_closure_bind_retain");
    emitter.instruction("cmp QWORD PTR [r8+24], 0");                            // check the capture's reference flag
    emitter.instruction("jne __rt_closure_bind_reference");                     // a reference capture leases its cell
    emitter.instruction("mov r10, [r8+16]");                                    // r10 = capture type tag
    emitter.instruction("cmp r10, 1");                                          // is it an owned string?
    emitter.instruction("je __rt_closure_bind_string");                         // strings are copied
    emitter.instruction("cmp r10, 4");                                          // is the capture a refcounted heap value?
    emitter.instruction("je __rt_closure_bind_heap");                           // retain it
    emitter.instruction("cmp r10, 5");                                          // is the capture a refcounted heap value?
    emitter.instruction("je __rt_closure_bind_heap");                           // retain it
    emitter.instruction("cmp r10, 6");                                          // is the capture a refcounted heap value?
    emitter.instruction("je __rt_closure_bind_heap");                           // retain it
    emitter.instruction("cmp r10, 7");                                          // is the capture a refcounted heap value?
    emitter.instruction("je __rt_closure_bind_heap");                           // retain it
    emitter.instruction("cmp r10, 10");                                         // is the capture a refcounted heap value?
    emitter.instruction("je __rt_closure_bind_heap");                           // retain it
    emitter.instruction("cmp r10, 12");                                         // is the capture a refcounted heap value?
    emitter.instruction("je __rt_closure_bind_heap");                           // retain it
    emitter.instruction("jmp __rt_closure_bind_next");                          // scalars own nothing
    emitter.label("__rt_closure_bind_string");
    emitter.instruction("mov rax, [r9]");                                       // string capture pointer
    emitter.instruction("mov rdx, [r9+8]");                                     // string capture length
    emitter.instruction("call __rt_str_persist");                               // the bound Closure releases its own copy
    emitter.instruction("mov rcx, [rsp+40]");                                   // reload the capture index
    emitter.instruction("shl rcx, 4");                                          // each capture slot is 16 bytes
    emitter.instruction("mov r9, [rsp+16]");                                    // reload the bound descriptor
    emitter.instruction("mov [r9+rcx+64], rax");                                // publish the owned pointer
    emitter.instruction("mov [r9+rcx+72], rdx");                                // publish its length
    emitter.instruction("jmp __rt_closure_bind_next");                          // continue with the next capture
    emitter.label("__rt_closure_bind_reference");
    emitter.instruction("mov rax, [r9]");                                       // rax = captured reference address
    emitter.instruction("call __rt_reference_cell_owner");                      // rax = the managed cell behind it, or zero
    emitter.instruction("call __rt_incref");                                    // lease the cell for the bound Closure
    emitter.instruction("jmp __rt_closure_bind_next");                          // continue with the next capture
    emitter.label("__rt_closure_bind_heap");
    emitter.instruction("mov rax, [r9]");                                       // pass the captured heap value to the incref helper
    emitter.instruction("call __rt_incref");                                    // the bound Closure owns its own reference
    emitter.label("__rt_closure_bind_next");
    emitter.instruction("add QWORD PTR [rsp+40], 1");                           // advance to the next capture
    emitter.instruction("jmp __rt_closure_bind_owner");                         // continue retaining captures

    // -- install the new $this, matching the capture representation --
    emitter.label("__rt_closure_bind_this");
    emitter.instruction("cmp QWORD PTR [rsp+48], 0");                           // did the closure capture $this?
    emitter.instruction("je __rt_closure_bind_return");                         // a closure without $this is only copied
    emitter.instruction("cmp QWORD PTR [rsp+24], 7");                           // a Mixed capture stores a boxed cell, not a raw object
    emitter.instruction("je __rt_closure_bind_box_this");                       // top-level closures use a Mixed $this receiver
    emitter.instruction("mov rax, [rsp+48]");                                   // rax = slot of $this
    emitter.instruction("mov rdx, [rsp+8]");                                    // rdx = new $this receiver
    emitter.instruction("mov [rax], rdx");                                      // replace the captured object with the new receiver
    emitter.instruction("mov rax, rdx");                                        // pass the new receiver in the incref helper's input register
    emitter.instruction("call __rt_incref");                                    // the bound descriptor now owns a reference to $this
    emitter.instruction("jmp __rt_closure_bind_return");                        // skip the Mixed boxing path
    emitter.label("__rt_closure_bind_box_this");
    emitter.instruction("mov rax, 6");                                          // boxed payload tag 6 = object
    emitter.instruction("mov rdi, [rsp+8]");                                    // payload low word = new $this object pointer
    emitter.instruction("mov rsi, 0");                                          // payload high word is unused for objects
    emitter.instruction("call __rt_mixed_from_value");                          // box (and retain) the receiver into a Mixed cell
    emitter.instruction("mov rdx, [rsp+48]");                                   // reload the slot of $this
    emitter.instruction("mov [rdx], rax");                                      // store the boxed Mixed receiver into the capture slot

    // -- return the new descriptor --
    emitter.label("__rt_closure_bind_return");
    emitter.instruction("mov rax, [rsp+16]");                                   // rax = bound descriptor result
    emitter.instruction("mov rsp, rbp");                                        // tear down the closure-bind frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the rebound closure descriptor

    // -- unsupported capture shape: fatal --
    emitter.label("__rt_closure_bind_unsupported");
    emitter.instruction("mov edi, 2");                                          // write the unsupported-bind fatal to stderr
    crate::codegen_support::abi::emit_symbol_address(emitter, "rsi", "_closure_bind_unsupported_msg");
    emitter.instruction("mov edx, 54");                                         // byte length of the unsupported-bind fatal message
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
    emitter.instruction("syscall");                                             // emit the fatal before exiting
    crate::codegen_support::abi::emit_exit(emitter, 1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};

    /// Heap payload retains use the runtime helper's result-register ABI on every target.
    #[test]
    fn test_runtime_heap_payload_retains_use_incref_input_register() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut binding = Emitter::new(target);
            emit_closure_bind(&mut binding);
            let mut unique = Emitter::new(target);
            crate::codegen_support::runtime::arrays::emit_hash_to_hash_unique(&mut unique);
            let instructions = |assembly: String| -> Vec<String> {
                assembly.lines().map(|line| line.split("//").next().unwrap().trim().to_string())
                    .filter(|line| !line.is_empty()).collect()
            };
            let binding = instructions(binding.output());
            let unique = instructions(unique.output());
            let (bind_load, hash_load, call) = if target.arch == Arch::X86_64 {
                ("mov rax, rdx", "mov rax, QWORD PTR [rbp - 56]", "call __rt_incref")
            } else {
                ("mov x0, x2", "ldr x0, [sp, #48]", "bl __rt_incref")
            };
            for (assembly, load) in [(&binding, bind_load), (&unique, hash_load)] {
                assert!(assembly.windows(2).any(|pair| pair[0] == load && pair[1] == call),
                    "{name}: missing helper input materialization {load} before {call}");
            }
        }
    }

    /// Every supported target retains string and reference captures of the closure it rebinds.
    #[test]
    fn test_closure_bind_retains_every_capture_shape() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_closure_bind(&mut emitter);
            let asm = emitter.output();
            for helper in ["__rt_str_persist", "__rt_reference_cell_owner", "__rt_incref"] {
                assert!(asm.contains(helper), "{target:?}: missing {helper}");
            }
        }
    }
}
