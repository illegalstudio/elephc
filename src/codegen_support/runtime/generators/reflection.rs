//! Purpose:
//! Emits `__rt_coroutine_part`, which reads one fact of a suspended or running coroutine for
//! `ReflectionGenerator` and `ReflectionFiber`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`, for the
//!   `CoreBuiltinOp::CoroutinePart` lowering.
//!
//! Key details:
//! - Selectors: 0 state, 1 site word, 2 the generator it delegates to, 3 the fiber's callable or
//!   the closure whose call created the generator,
//!   4 the coroutine it is waiting for, 5 whether it is the one running, 6 the compiled name of
//!   the generator function, 7 the frame of a generator that has not started.
//! - Generated code writes the site word at every `yield` and fiber switch: the source line,
//!   above bit 32 which `Fiber` method was called, and above bit 40 the file's number.
//! - The delegate word is borrowed and outlives a delegation an exception ends, so a running
//!   generator's is only believed while the coroutine it waits for is that very delegate.
//! - A generator only keeps the address of its entry wrapper, so its name comes from a table of
//!   `[wrapper, name pointer, name length, frame wrapper]` rows the caller passes.
//! - A generator that has not started has no frame. Its frame wrapper describes the one it will
//!   have from the arguments the object saved, and answers an owned Mixed cell itself.
//! - The result is always an owned Mixed cell.
//! - `__rt_generator_keep_closure` is what fills selector 3 for a generator.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::fibers::{
    COROUTINE_SITE_OFFSET, FIBER_CALLABLE_OFFSET, FIBER_CALLABLE_WRAPPER_OFFSET, FIBER_CALLER_OFFSET, FIBER_STATE_OFFSET,
    FIBER_STATE_SUSPENDED,
};

use super::coro::GEN_DELEGATED_ITER_OFFSET;

/// Emits `__rt_generator_keep_closure`, which records the closure whose call made a generator.
///
/// Input: `x0`/`rax` = the new Generator object, `x1`/`rsi` = the callable descriptor that was
/// invoked. Output: `x0`/`rax` = the same Generator. The generator retains the descriptor of a
/// Closure object; one that stands for a string or an array callable is no closure and is ignored.
pub(crate) fn emit_generator_keep_closure(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: generator_keep_closure ---");
    emitter.label_global("__rt_generator_keep_closure");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #32");                             // reserve both operands and frame linkage
            emitter.instruction("stp x29, x30, [sp, #16]");                     // save frame pointer and return address
            emitter.instruction("add x29, sp, #16");                            // establish the helper frame
            emitter.instruction("stp x0, x1, [sp]");                            // keep the generator and the descriptor
            emitter.instruction("mov x0, x1");                                  // ask about the descriptor
            emitter.instruction("bl __rt_object_handle_of");                    // only a Closure object has a handle
            emitter.instruction("cbz x0, __rt_generator_keep_closure_done");    // a string or array callable leaves no closure
            emitter.instruction("ldr x0, [sp, #8]");                            // reload the closure
            emitter.instruction("bl __rt_incref");                              // the generator owns a reference to it
            emitter.instruction("ldp x0, x1, [sp]");                            // reload both operands
            emitter.instruction(&format!("str x1, [x0, #{FIBER_CALLABLE_OFFSET}]")); // record the closure
            emitter.label("__rt_generator_keep_closure_done");
            emitter.instruction("ldr x0, [sp]");                                // answer the generator
            emitter.instruction("ldp x29, x30, [sp, #16]");                     // restore frame pointer and return address
            emitter.instruction("add sp, sp, #32");                             // release the helper frame
            emitter.instruction("ret");                                         // return to the invoker
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the helper frame
            emitter.instruction("sub rsp, 16");                                 // reserve both operands
            emitter.instruction("mov QWORD PTR [rbp - 8], rax");                // keep the generator
            emitter.instruction("mov QWORD PTR [rbp - 16], rsi");               // keep the descriptor
            abi::emit_reg_move(emitter, "rax", "rsi");
            emitter.instruction("call __rt_object_handle_of");                  // only a Closure object has a handle
            emitter.instruction("test rax, rax");                               // is it one?
            emitter.instruction("jz __rt_generator_keep_closure_done");         // a string or array callable leaves no closure
            emitter.instruction("mov rax, QWORD PTR [rbp - 16]");               // reload the closure
            emitter.instruction("call __rt_incref");                            // the generator owns a reference to it
            emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                // reload the generator
            emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");               // reload the closure
            emitter.instruction(&format!("mov QWORD PTR [rax + {FIBER_CALLABLE_OFFSET}], rsi")); // record the closure
            emitter.label("__rt_generator_keep_closure_done");
            emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                // answer the generator
            emitter.instruction("leave");                                       // release the helper frame
            emitter.instruction("ret");                                         // return to the invoker
        }
    }
}

/// Emits `__rt_coroutine_part` for the active target.
///
/// Input: `x0`/`rax` = a Mixed cell holding the coroutine, `x1`/`rsi` = the selector,
/// `x2`/`rdx` = the generator name table. Output: `x0`/`rax` = an owned Mixed cell.
pub(crate) fn emit_coroutine_part(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
    } else {
        emit_aarch64(emitter);
    }
}

/// Implements the read with the AArch64 runtime convention.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: coroutine_part ---");
    emitter.label_global("__rt_coroutine_part");
    emitter.instruction("sub sp, sp, #32");                                     // reserve argument slots and frame linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame
    emitter.instruction("stp x1, x2, [sp]");                                    // keep selector and table across the unboxing call
    emitter.instruction("bl __rt_mixed_unbox");                                 // x1 = the coroutine object
    emitter.instruction("ldp x10, x11, [sp]");                                  // reload selector and table
    abi::emit_load_symbol_to_reg(emitter, "x12", "_fiber_current", 0);
    emitter.instruction("mov x9, x1");                                          // free the payload registers; the symbol load above uses x9
    emitter.instruction("mov x0, #0");                                          // the first answers are integers
    emitter.instruction("mov x2, #0");                                          // every answer but a name uses one payload word
    emitter.instruction("cmp x10, #1");                                         // which fact is requested?
    emitter.instruction("b.hi __rt_coroutine_part_objects");                    // later selectors answer other types
    emitter.instruction("b.eq __rt_coroutine_part_site");                       // the site word
    emitter.instruction(&format!("ldr x1, [x9, #{FIBER_STATE_OFFSET}]"));       // load the lifecycle state
    emitter.instruction("b __rt_coroutine_part_box");                           // box the state
    emitter.label("__rt_coroutine_part_site");
    emitter.instruction(&format!("ldr x1, [x9, #{COROUTINE_SITE_OFFSET}]"));    // load the last switch site
    emitter.instruction("b __rt_coroutine_part_box");                           // box the site

    emitter.label("__rt_coroutine_part_objects");
    emitter.instruction("cmp x10, #3");                                         // is the callable requested?
    emitter.instruction("b.hi __rt_coroutine_part_links");                      // later selectors look at other coroutines
    emitter.instruction("b.eq __rt_coroutine_part_callable");                   // the callable
    emitter.instruction("cmp x9, x12");                                         // is the coroutine itself running?
    emitter.instruction("b.eq __rt_coroutine_part_null");                       // then it delegates to nothing right now
    emitter.instruction(&format!("ldr x1, [x9, #{GEN_DELEGATED_ITER_OFFSET}]")); // load the generator it last delegated to
    emitter.instruction(&format!("ldr x13, [x9, #{FIBER_STATE_OFFSET}]"));      // a yield clears the word, so a suspended one is right
    emitter.instruction(&format!("cmp x13, #{FIBER_STATE_SUSPENDED}"));         // is it suspended?
    emitter.instruction("b.eq __rt_coroutine_part_object");                     // then it still delegates
    emitter.label("__rt_coroutine_part_delegate_walk");
    emitter.instruction("cbz x12, __rt_coroutine_part_null");                   // it is waiting for nothing
    emitter.instruction(&format!("ldr x13, [x12, #{FIBER_CALLER_OFFSET}]"));    // load who resumed this coroutine
    emitter.instruction("cmp x13, x9");                                         // was it the reflected one?
    emitter.instruction("b.eq __rt_coroutine_part_delegate_found");             // then this is the one it waits for
    emitter.instruction("mov x12, x13");                                        // continue outwards
    emitter.instruction("b __rt_coroutine_part_delegate_walk");                 // inspect the next coroutine
    emitter.label("__rt_coroutine_part_delegate_found");
    emitter.instruction("cmp x12, x1");                                         // does it wait for its delegate?
    emitter.instruction("b.ne __rt_coroutine_part_null");                       // an exception ended the delegation meanwhile
    emitter.instruction("b __rt_coroutine_part_object");                        // box the object
    emitter.label("__rt_coroutine_part_callable");
    emitter.instruction(&format!("ldr x1, [x9, #{FIBER_CALLABLE_OFFSET}]"));    // load the callable descriptor
    emitter.instruction("mov x0, #10");                                         // callable tag
    emitter.instruction("b __rt_coroutine_part_pointer");                       // box it unless absent

    emitter.label("__rt_coroutine_part_links");
    emitter.instruction("cmp x10, #5");                                         // is the running test requested?
    emitter.instruction("b.hi __rt_coroutine_part_name");                       // the last selectors read the table
    emitter.instruction("b.lo __rt_coroutine_part_child");                      // find the coroutine this one waits for
    emitter.instruction("cmp x9, x12");                                         // compare with the running coroutine
    emitter.instruction("cset x1, eq");                                         // answer whether they are the same
    emitter.instruction("b __rt_coroutine_part_box");                           // box the answer
    emitter.label("__rt_coroutine_part_child");
    emitter.instruction("mov x1, x12");                                         // walk outwards from the running coroutine
    emitter.label("__rt_coroutine_part_child_walk");
    emitter.instruction("cbz x1, __rt_coroutine_part_null");                    // the chain does not pass through this one
    emitter.instruction(&format!("ldr x13, [x1, #{FIBER_CALLER_OFFSET}]"));     // load who resumed the coroutine
    emitter.instruction("cmp x13, x9");                                         // was it the reflected one?
    emitter.instruction("b.eq __rt_coroutine_part_object");                     // then this is the coroutine it waits for
    emitter.instruction("mov x1, x13");                                         // continue outwards
    emitter.instruction("b __rt_coroutine_part_child_walk");                    // inspect the next coroutine

    emitter.label("__rt_coroutine_part_name");
    emitter.instruction(&format!("ldr x13, [x9, #{FIBER_CALLABLE_WRAPPER_OFFSET}]")); // load the entry wrapper's address
    emitter.label("__rt_coroutine_part_name_walk");
    emitter.instruction("ldr x14, [x11]");                                      // load the row's wrapper address
    emitter.instruction("cbz x14, __rt_coroutine_part_null");                   // the table ended without a match
    emitter.instruction("cmp x14, x13");                                        // does the row describe this generator?
    emitter.instruction("b.eq __rt_coroutine_part_name_found");                 // then take its name
    emitter.instruction("add x11, x11, #32");                                   // advance to the next row
    emitter.instruction("b __rt_coroutine_part_name_walk");                     // inspect it
    emitter.label("__rt_coroutine_part_name_found");
    emitter.instruction("cmp x10, #6");                                         // is the name requested?
    emitter.instruction("b.ne __rt_coroutine_part_frame");                      // the last selector describes the frame
    emitter.instruction("ldp x1, x2, [x11, #8]");                               // load the function name
    emitter.instruction("mov x0, #1");                                          // string tag
    emitter.instruction("b __rt_coroutine_part_box");                           // the boxing helper copies the bytes
    emitter.label("__rt_coroutine_part_frame");
    emitter.instruction(&format!("ldr x13, [x9, #{FIBER_STATE_OFFSET}]"));      // load the lifecycle state
    emitter.instruction("cbnz x13, __rt_coroutine_part_null");                  // a started generator has a real frame or none
    emitter.instruction("ldr x13, [x11, #24]");                                 // load the wrapper that describes the frame
    emitter.instruction("cbz x13, __rt_coroutine_part_null");                   // this program describes no frames
    emitter.instruction("mov x0, x9");                                          // pass the generator, which owns the arguments
    emitter.instruction("blr x13");                                             // describe the frame as an owned Mixed cell
    emitter.instruction("b __rt_coroutine_part_return");                        // it needs no boxing

    emitter.label("__rt_coroutine_part_object");
    emitter.instruction("mov x0, #6");                                          // object tag
    emitter.label("__rt_coroutine_part_pointer");
    emitter.instruction("cbnz x1, __rt_coroutine_part_box");                    // a present pointer boxes as is
    emitter.label("__rt_coroutine_part_null");
    emitter.instruction("mov x0, #8");                                          // null tag
    emitter.instruction("mov x1, #0");                                          // null has no payload
    emitter.label("__rt_coroutine_part_box");
    emitter.instruction("bl __rt_mixed_from_value");                            // retain or copy the payload into an owned cell
    emitter.label("__rt_coroutine_part_return");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the owned Mixed cell
}

/// Implements the read with the x86_64 runtime convention.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: coroutine_part ---");
    emitter.label_global("__rt_coroutine_part");
    emitter.instruction("push rbp");                                            // save the caller's frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("sub rsp, 16");                                         // reserve argument slots with SysV alignment
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // keep the selector across the unboxing call
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the name table too
    emitter.instruction("call __rt_mixed_unbox");                               // rdi = the coroutine object
    emitter.instruction("mov r9, rdi");                                         // keep the coroutine out of the payload registers
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the selector
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload the name table
    abi::emit_load_symbol_to_reg(emitter, "r8", "_fiber_current", 0);
    emitter.instruction("xor eax, eax");                                        // the first answers are integers
    emitter.instruction("xor esi, esi");                                        // every answer but a name uses one payload word
    emitter.instruction("cmp r10, 1");                                          // which fact is requested?
    emitter.instruction("ja __rt_coroutine_part_objects");                      // later selectors answer other types
    emitter.instruction("je __rt_coroutine_part_site");                         // the site word
    emitter.instruction(&format!("mov rdi, QWORD PTR [r9 + {FIBER_STATE_OFFSET}]")); // load the lifecycle state
    emitter.instruction("jmp __rt_coroutine_part_box");                         // box the state
    emitter.label("__rt_coroutine_part_site");
    emitter.instruction(&format!("mov rdi, QWORD PTR [r9 + {COROUTINE_SITE_OFFSET}]")); // load the last switch site
    emitter.instruction("jmp __rt_coroutine_part_box");                         // box the site

    emitter.label("__rt_coroutine_part_objects");
    emitter.instruction("cmp r10, 3");                                          // is the callable requested?
    emitter.instruction("ja __rt_coroutine_part_links");                        // later selectors look at other coroutines
    emitter.instruction("je __rt_coroutine_part_callable");                     // the callable
    emitter.instruction("cmp r9, r8");                                          // is the coroutine itself running?
    emitter.instruction("je __rt_coroutine_part_null");                         // then it delegates to nothing right now
    emitter.instruction(&format!("mov rdi, QWORD PTR [r9 + {GEN_DELEGATED_ITER_OFFSET}]")); // load the generator it last delegated to
    emitter.instruction(&format!("cmp QWORD PTR [r9 + {FIBER_STATE_OFFSET}], {FIBER_STATE_SUSPENDED}")); // a yield clears the word, so a suspended one is right
    emitter.instruction("je __rt_coroutine_part_object");                       // then it still delegates
    emitter.label("__rt_coroutine_part_delegate_walk");
    emitter.instruction("test r8, r8");                                         // did the chain end?
    emitter.instruction("jz __rt_coroutine_part_null");                         // it is waiting for nothing
    emitter.instruction(&format!("mov rcx, QWORD PTR [r8 + {FIBER_CALLER_OFFSET}]")); // load who resumed this coroutine
    emitter.instruction("cmp rcx, r9");                                         // was it the reflected one?
    emitter.instruction("je __rt_coroutine_part_delegate_found");               // then this is the one it waits for
    emitter.instruction("mov r8, rcx");                                         // continue outwards
    emitter.instruction("jmp __rt_coroutine_part_delegate_walk");               // inspect the next coroutine
    emitter.label("__rt_coroutine_part_delegate_found");
    emitter.instruction("cmp r8, rdi");                                         // does it wait for its delegate?
    emitter.instruction("jne __rt_coroutine_part_null");                        // an exception ended the delegation meanwhile
    emitter.instruction("jmp __rt_coroutine_part_object");                      // box the object
    emitter.label("__rt_coroutine_part_callable");
    emitter.instruction(&format!("mov rdi, QWORD PTR [r9 + {FIBER_CALLABLE_OFFSET}]")); // load the callable descriptor
    emitter.instruction("mov eax, 10");                                         // callable tag
    emitter.instruction("jmp __rt_coroutine_part_pointer");                     // box it unless absent

    emitter.label("__rt_coroutine_part_links");
    emitter.instruction("cmp r10, 5");                                          // is the running test requested?
    emitter.instruction("ja __rt_coroutine_part_name");                         // the last selectors read the table
    emitter.instruction("jb __rt_coroutine_part_child");                        // find the coroutine this one waits for
    emitter.instruction("xor edi, edi");                                        // clear the answer
    emitter.instruction("cmp r9, r8");                                          // compare with the running coroutine
    emitter.instruction("sete dil");                                            // answer whether they are the same
    emitter.instruction("jmp __rt_coroutine_part_box");                         // box the answer
    emitter.label("__rt_coroutine_part_child");
    emitter.instruction("mov rdi, r8");                                         // walk outwards from the running coroutine
    emitter.label("__rt_coroutine_part_child_walk");
    emitter.instruction("test rdi, rdi");                                       // did the chain end?
    emitter.instruction("jz __rt_coroutine_part_null");                         // it does not pass through this one
    emitter.instruction(&format!("mov rcx, QWORD PTR [rdi + {FIBER_CALLER_OFFSET}]")); // load who resumed the coroutine
    emitter.instruction("cmp rcx, r9");                                         // was it the reflected one?
    emitter.instruction("je __rt_coroutine_part_object");                       // then this is the coroutine it waits for
    emitter.instruction("mov rdi, rcx");                                        // continue outwards
    emitter.instruction("jmp __rt_coroutine_part_child_walk");                  // inspect the next coroutine

    emitter.label("__rt_coroutine_part_name");
    emitter.instruction(&format!("mov rcx, QWORD PTR [r9 + {FIBER_CALLABLE_WRAPPER_OFFSET}]")); // load the entry wrapper's address
    emitter.label("__rt_coroutine_part_name_walk");
    emitter.instruction("cmp QWORD PTR [r11], 0");                              // did the table end?
    emitter.instruction("je __rt_coroutine_part_null");                         // no row describes this generator
    emitter.instruction("cmp QWORD PTR [r11], rcx");                            // does the row describe this generator?
    emitter.instruction("je __rt_coroutine_part_name_found");                   // then take its name
    emitter.instruction("add r11, 32");                                         // advance to the next row
    emitter.instruction("jmp __rt_coroutine_part_name_walk");                   // inspect it
    emitter.label("__rt_coroutine_part_name_found");
    emitter.instruction("cmp r10, 6");                                          // is the name requested?
    emitter.instruction("jne __rt_coroutine_part_frame");                       // the last selector describes the frame
    emitter.instruction("mov rdi, QWORD PTR [r11 + 8]");                        // load the function name pointer
    emitter.instruction("mov rsi, QWORD PTR [r11 + 16]");                       // load the function name length
    emitter.instruction("mov eax, 1");                                          // string tag
    emitter.instruction("jmp __rt_coroutine_part_box");                         // the boxing helper copies the bytes
    emitter.label("__rt_coroutine_part_frame");
    emitter.instruction(&format!("cmp QWORD PTR [r9 + {FIBER_STATE_OFFSET}], 0")); // has the generator started?
    emitter.instruction("jne __rt_coroutine_part_null");                        // then it has a real frame or none
    emitter.instruction("mov rcx, QWORD PTR [r11 + 24]");                       // load the wrapper that describes the frame
    emitter.instruction("test rcx, rcx");                                       // is there one?
    emitter.instruction("jz __rt_coroutine_part_null");                         // this program describes no frames
    emitter.instruction("mov rdi, r9");                                         // pass the generator, which owns the arguments
    emitter.instruction("call rcx");                                            // describe the frame as an owned Mixed cell
    emitter.instruction("jmp __rt_coroutine_part_return");                      // it needs no boxing

    emitter.label("__rt_coroutine_part_object");
    emitter.instruction("mov eax, 6");                                          // object tag
    emitter.label("__rt_coroutine_part_pointer");
    emitter.instruction("test rdi, rdi");                                       // is there a pointer?
    emitter.instruction("jnz __rt_coroutine_part_box");                         // a present pointer boxes as is
    emitter.label("__rt_coroutine_part_null");
    emitter.instruction("mov eax, 8");                                          // null tag
    emitter.instruction("xor edi, edi");                                        // null has no payload
    emitter.label("__rt_coroutine_part_box");
    emitter.instruction("call __rt_mixed_from_value");                          // retain or copy the payload into an owned cell
    emitter.label("__rt_coroutine_part_return");
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller's frame pointer
    emitter.instruction("ret");                                                 // return the owned Mixed cell
}
