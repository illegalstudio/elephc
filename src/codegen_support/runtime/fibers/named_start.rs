//! Purpose:
//! Emits the Fiber wrapper that hands a whole argument container to the callable descriptor's
//! uniform invoker, so `start()` arguments can be bound by parameter name.
//!
//! Called from:
//! - `__rt_fiber_entry`, after `__elephc_eval_value_fiber_named_start` installed it.
//!
//! Key details:
//! - `start_args[0]` holds the boxed container and the Fiber keeps owning it until it is freed.
//! - The invoker's boxed Mixed result is the wrapper's result and is returned unchanged.

use super::{FIBER_CALLABLE_OFFSET, FIBER_START_ARGS_OFFSET};
use crate::codegen_support::callable_descriptor::CALLABLE_DESC_INVOKER_OFFSET;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::{abi, platform::Arch};

/// Emits `__rt_fiber_named_start_wrapper` for the current target. Input: the Fiber object.
pub(crate) fn emit_fiber_named_start_wrapper(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fiber_named_start_wrapper ---");
    emitter.label_global("__rt_fiber_named_start_wrapper");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction(&format!("mov rsi, QWORD PTR [rdi + {FIBER_START_ARGS_OFFSET}]")); // pass the argument container as invoker argument 2
        emitter.instruction(&format!("mov rdi, QWORD PTR [rdi + {FIBER_CALLABLE_OFFSET}]")); // pass the callable descriptor as invoker argument 1
        emitter.instruction(&format!("mov rax, QWORD PTR [rdi + {CALLABLE_DESC_INVOKER_OFFSET}]")); // load the uniform invoker
        emitter.instruction("test rax, rax");                                   // does the descriptor expose an invoker?
        emitter.instruction("jz __rt_fiber_named_start_unsupported");           // reject callables that cannot bind names
        emitter.instruction("sub rsp, 8");                                      // align the stack for the invoker call
        emitter.instruction("call rax");                                        // the invoker result is the fiber result
        emitter.instruction("add rsp, 8");                                      // release the alignment slot
        emitter.instruction("ret");                                             // return the invoker result to the fiber entry
        emitter.label("__rt_fiber_named_start_unsupported");
        emitter.instruction("sub rsp, 8");                                      // align the stack for the throwing call
        abi::emit_symbol_address(emitter, "rdi", "_fiber_msg_unsupported_callable");
        emitter.instruction("mov rsi, 48");                                     // diagnostic byte length
        emitter.instruction("call __rt_fiber_throw_state_error");               // raise FiberError; does not return
    } else {
        emitter.instruction(&format!("ldr x1, [x0, #{FIBER_START_ARGS_OFFSET}]")); // pass the argument container as invoker argument 2
        emitter.instruction(&format!("ldr x0, [x0, #{FIBER_CALLABLE_OFFSET}]")); // pass the callable descriptor as invoker argument 1
        emitter.instruction(&format!("ldr x9, [x0, #{CALLABLE_DESC_INVOKER_OFFSET}]")); // load the uniform invoker
        emitter.instruction("cbz x9, __rt_fiber_named_start_unsupported");      // reject callables that cannot bind names
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // keep the fiber entry linkage across the call
        emitter.instruction("blr x9");                                          // the invoker result is the fiber result
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore the fiber entry linkage
        emitter.instruction("ret");                                             // return the invoker result to the fiber entry
        emitter.label("__rt_fiber_named_start_unsupported");
        abi::emit_symbol_address(emitter, "x0", "_fiber_msg_unsupported_callable");
        emitter.instruction("mov x1, #48");                                     // diagnostic byte length
        emitter.instruction("bl __rt_fiber_throw_state_error");                 // raise FiberError; does not return
    }
}
