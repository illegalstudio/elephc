//! Purpose:
//! Emits `__rt_mixed_box_raw`, which boxes a payload its caller owns without retaining it.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters` during runtime emission.
//!
//! Key details:
//! - The box takes over the caller's reference; the caller must not release the payload afterwards.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_mixed_box_raw`, a minimal "box without retain" helper.
///
/// Allocates a 24-byte boxed Mixed cell `[tag][lo][hi]` and stores the supplied
/// `(tag, lo, hi)` verbatim, taking NO ownership (no incref, no string persist). It is
/// used to adopt a payload whose ownership is being transferred out of an indexed array
/// slot, so the boxed cell becomes the sole owner without inflating the refcount.
///
/// Input:  `x0`/`rax` = value tag, `x1`/`rdi` = value lo word, `x2`/`rsi` = value hi word.
/// Output: `x0`/`rax` = pointer to the freshly allocated boxed Mixed cell.
pub fn emit_mixed_box_raw(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_mixed_box_raw_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: mixed_box_raw ---");
    emitter.label_global("__rt_mixed_box_raw");
    emitter.instruction("sub sp, sp, #48");                                     // reserve the box-construction frame plus saved fp/lr
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the local frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the runtime value tag across the allocation call
    emitter.instruction("stp x1, x2, [sp, #8]");                                // save the payload words that transfer into the boxed cell
    emitter.instruction("mov x0, #24");                                         // Mixed cells store a tag plus two payload words
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the boxed Mixed cell
    emitter.instruction("mov x9, #5");                                          // heap kind 5 = boxed Mixed cell
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp the allocation as a Mixed cell in the uniform header
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the saved runtime value tag
    emitter.instruction("str x10, [x0]");                                       // store the runtime value tag in the Mixed cell
    emitter.instruction("ldp x11, x12, [sp, #8]");                              // reload the transferred payload words
    emitter.instruction("stp x11, x12, [x0, #8]");                              // store the payload words in the Mixed cell
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the box-construction frame
    emitter.instruction("ret");                                                 // return the boxed Mixed cell pointer
}

/// Emits the x86_64 Linux variant of `__rt_mixed_box_raw` (SysV AMD64 ABI).
///
/// Input:  `rax` = value tag, `rdi` = value lo word, `rsi` = value hi word.
/// Output: `rax` = pointer to the freshly allocated boxed Mixed cell.
fn emit_mixed_box_raw_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_box_raw ---");
    emitter.label_global("__rt_mixed_box_raw");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before allocating the box
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for tag and payload words
    emitter.instruction("sub rsp, 32");                                         // reserve helper slots for tag, payload lo, and payload hi
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the runtime value tag across the allocation call
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // save the payload lo word across the allocation call
    emitter.instruction("mov QWORD PTR [rbp - 24], rsi");                       // save the payload hi word across the allocation call
    emitter.instruction("mov rax, 24");                                         // Mixed cells store a tag plus two payload words
    emitter.instruction("call __rt_heap_alloc");                                // allocate the boxed Mixed cell
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(5))); // materialize the x86_64 Mixed heap kind word
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the allocation as a boxed Mixed cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the runtime value tag
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store the runtime value tag in the Mixed cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the payload lo word
    emitter.instruction("mov QWORD PTR [rax + 8], r10");                        // store the payload lo word in the Mixed cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the payload hi word
    emitter.instruction("mov QWORD PTR [rax + 16], r10");                       // store the payload hi word in the Mixed cell
    emitter.instruction("add rsp, 32");                                         // release the helper frame slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the boxed Mixed cell pointer
}
