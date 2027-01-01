//! Purpose:
//! Emits the `__rt_mixed_from_value` runtime helper assembly for common.
//! Keeps emitted runtime labels and generated code call sites aligned across supported targets.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Runtime labels, registers, and data symbols here are ABI shared with generated assembly call sites.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::runtime::fibers::{FIBER_CALLER_OFFSET, FIBER_HIDDEN_OFFSET, FIBER_RESUME_POINT_OFFSET};
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_mixed_from_value` call sequence to allocate a boxed `Mixed` null cell.
///
/// For both targets the sequence sets x0/rax to tag 8 (PHP null) and clears the low/high
/// payload words before branching to the runtime allocator. The result is returned in the
/// ABI's normal scalar return location (x0 for ARM64, rax for x86_64).
pub(super) fn emit_box_null_mixed(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x0, #8");                                  // runtime tag 8 = PHP null
            emitter.instruction("mov x1, #0");                                  // null has no low payload word
            emitter.instruction("mov x2, #0");                                  // null has no high payload word
            emitter.instruction("bl __rt_mixed_from_value");                    // allocate a boxed Mixed null cell for the PHP-visible result
        }
        Arch::X86_64 => {
            emitter.instruction("mov rax, 8");                                  // runtime tag 8 = PHP null
            emitter.instruction("xor edi, edi");                                // null has no low payload word
            emitter.instruction("xor esi, esi");                                // null has no high payload word
            emitter.instruction("call __rt_mixed_from_value");                  // allocate a boxed Mixed null cell for the PHP-visible result
        }
    }
}

/// Emits the `--instrument` unpark hook: puts this coroutine's activations back
/// on the profiler's stack before control leaves without returning.
///
/// Every exceptional exit from `__rt_fiber_suspend` reaches PHP
/// handlers: `Fiber::suspend()` outside a fiber and a live `unserialize()` both
/// raise `FiberError` before the stack switch, and a pending
/// `Fiber::throw()`/`Generator::throw()` raises after it. The hook at the
/// suspension site brackets the CALL, so its second half is skipped on all
/// of these exits, and the activation stayed parked while its own `catch` ran, so the
/// handler's work charged to whatever frame was below it, and the function's own
/// exit later finding no frame and closing nothing. Generators reach the same
/// helper through `__rt_gen_suspend`, so this covers `yield` too.
///
/// `coro_reg` names the running coroutine (`_fiber_current`), which is the key
/// the park recorded. A frame pointer would not do: read from the frame chain it
/// gives the PHP function for a direct `Fiber::suspend()` and gives
/// `__rt_gen_suspend`'s own frame for a `yield`, because that path is one level
/// deeper.
///
/// The slot is null unless `--with-monitoring` filled it, so a binary without
/// the capability pays one load and a not-taken branch — and only on a path that
/// is already raising. `skip` must be unique per call site, since these are
/// file-local labels in one emitted function.
pub(super) fn emit_instr_unpark_hook(emitter: &mut Emitter, skip: &str, coro_reg: &str) {
    let slot = emitter.target.extern_symbol("elephc_instr_unpark_fn");
    if emitter.target.arch == Arch::X86_64 {
        abi::emit_load_symbol_to_reg(emitter, "rax", &slot, 0);
        emitter.instruction("test rax, rax");                                   // is the exact profiler linked into this binary?
        emitter.instruction(&format!("jz {skip}"));                             // no capability: skip the hook entirely
        emitter.instruction(&format!("mov rdx, {coro_reg}"));                   // arg 2: the coroutine, before the loads below take rdi/rsi
        abi::emit_load_symbol_to_reg(emitter, "rdi", "_gc_allocs", 0);          // arg 0: allocations so far
        abi::emit_load_symbol_to_reg(emitter, "rsi", "_gc_frees", 0);           // arg 1: frees so far
        emitter.instruction("call rax");                                        // put this coroutine's activations back before the raise
    } else {
        abi::emit_load_symbol_to_reg(emitter, "x9", &slot, 0);
        emitter.instruction(&format!("cbz x9, {skip}"));                        // no capability: skip the hook entirely
        // Both AArch64 symbol loads borrow x9, which is holding the slot.
        emitter.instruction("mov x11, x9");                                     // keep the hook address clear of the loads below
        emitter.instruction(&format!("mov x2, {coro_reg}"));                    // arg 2: the coroutine, before the loads below take x0/x1
        abi::emit_load_symbol_to_reg(emitter, "x0", "_gc_allocs", 0);           // arg 0: allocations so far
        abi::emit_load_symbol_to_reg(emitter, "x1", "_gc_frees", 0);            // arg 1: frees so far
        emitter.instruction("blr x11");                                         // put this coroutine's activations back before the raise
    }
    emitter.label(skip);
}

/// Loads the nearest enclosing coroutine that is not a generator into `x1`/`rsi`, or NULL when
/// only generators run on top of the main thread. PHP's generators live on their caller's
/// stack, so `Fiber::suspend()` and `Fiber::getCurrent()` inside one act on that Fiber.
///
/// The Fiber that drives an evaluated generator is stepped over too: PHP never shows it, and a
/// `Fiber::suspend()` in its body suspends the Fiber around the generator.
///
/// Clobbers `x9`/`x10`/`x11` (`r10`/`r11` on x86_64) and preserves the first argument register.
/// `prefix` must be unique per call site, since the walk uses file-local labels.
pub(super) fn emit_enclosing_fiber(emitter: &mut Emitter, prefix: &str) {
    let walk = format!("{prefix}_walk");
    let walked = format!("{prefix}_walked");
    let step = format!("{prefix}_step");
    if emitter.target.arch == Arch::X86_64 {
        abi::emit_load_symbol_to_reg(emitter, "rsi", "_fiber_current", 0);
        abi::emit_load_symbol_to_reg(emitter, "r10", "_generator_class_id", 0);
        emitter.label(&walk);
        emitter.instruction("test rsi, rsi");                                   // did the walk reach the main thread?
        emitter.instruction(&format!("jz {walked}"));                           // no Fiber encloses the running code
        emitter.instruction("cmp QWORD PTR [rsi], r10");                        // is this context a generator?
        emitter.instruction(&format!("je {step}"));                             // generators are always stepped over
        emitter.instruction(&format!("cmp QWORD PTR [rsi + {FIBER_HIDDEN_OFFSET}], 0")); // is this Fiber internal to eval()?
        emitter.instruction(&format!("je {walked}"));                           // a user Fiber owns the running stack chain
        emitter.label(&step);
        emitter.instruction(&format!("mov rsi, QWORD PTR [rsi + {FIBER_CALLER_OFFSET}]")); // step out to whoever resumed this generator
        emitter.instruction(&format!("jmp {walk}"));                            // keep walking through nested generators
    } else {
        abi::emit_load_symbol_to_reg(emitter, "x1", "_fiber_current", 0);
        abi::emit_load_symbol_to_reg(emitter, "x10", "_generator_class_id", 0);
        emitter.label(&walk);
        emitter.instruction(&format!("cbz x1, {walked}"));                      // no Fiber encloses the running code
        emitter.instruction("ldr x11, [x1]");                                   // x11 = class of this context
        emitter.instruction("cmp x11, x10");                                    // is this context a generator?
        emitter.instruction(&format!("b.eq {step}"));                           // generators are always stepped over
        emitter.instruction(&format!("ldr x11, [x1, #{FIBER_HIDDEN_OFFSET}]")); // x11 = is this Fiber internal to eval()?
        emitter.instruction(&format!("cbz x11, {walked}"));                     // a user Fiber owns the running stack chain
        emitter.label(&step);
        emitter.instruction(&format!("ldr x1, [x1, #{FIBER_CALLER_OFFSET}]"));  // step out to whoever resumed this generator
        emitter.instruction(&format!("b {walk}"));                              // keep walking through nested generators
    }
    emitter.label(&walked);
}

/// Selects the context that resumes the coroutine in x19/r12 into x0/rdi: the generator stack
/// recorded when a `Fiber::suspend()` inside it suspended this Fiber, else the coroutine itself.
///
/// Only Fibers carry a resume point; generators keep their yielded key at that offset.
/// `prefix` must be unique per call site, since the branches use file-local labels.
pub(super) fn emit_resume_target(emitter: &mut Emitter, prefix: &str) {
    let own = format!("{prefix}_own_stack");
    let ready = format!("{prefix}_target_ready");
    if emitter.target.arch == Arch::X86_64 {
        abi::emit_load_symbol_to_reg(emitter, "r10", "_generator_class_id", 0);
        emitter.instruction("cmp QWORD PTR [r12], r10");                        // is the receiver a generator?
        emitter.instruction(&format!("je {own}"));                              // generators continue on their own stack
        emitter.instruction(&format!("mov rdi, QWORD PTR [r12 + {FIBER_RESUME_POINT_OFFSET}]")); // rdi = generator stack that suspended this Fiber
        emitter.instruction("test rdi, rdi");                                   // did a generator suspend it?
        emitter.instruction(&format!("jnz {ready}"));                           // continue inside that generator
        emitter.label(&own);
        emitter.instruction("mov rdi, r12");                                    // pass the receiver as the switch target
    } else {
        abi::emit_load_symbol_to_reg(emitter, "x10", "_generator_class_id", 0);
        emitter.instruction("ldr x11, [x19]");                                  // x11 = receiver class
        emitter.instruction("cmp x11, x10");                                    // is the receiver a generator?
        emitter.instruction(&format!("b.eq {own}"));                            // generators continue on their own stack
        emitter.instruction(&format!("ldr x0, [x19, #{FIBER_RESUME_POINT_OFFSET}]")); // x0 = generator stack that suspended this Fiber
        emitter.instruction(&format!("cbnz x0, {ready}"));                      // continue inside that generator
        emitter.label(&own);
        emitter.instruction("mov x0, x19");                                     // pass the receiver as the switch target
    }
    emitter.label(&ready);
}
