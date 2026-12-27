//! Purpose:
//! Emits the `__rt_throw_current`, `__rt_throw_current_uncaught` runtime helper assembly for throw current.
//! Keeps exception object matching, unwinding state, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::exceptions`.
//!
//! Key details:
//! - Exception matching and unwinding must keep handler-stack, call-frame cleanup, and class metadata invariants aligned.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::try_handlers::TRY_HANDLER_JMP_BUF_OFFSET;
use crate::codegen_support::{abi, emit::Emitter};
use crate::codegen_support::callable_descriptor::CALLABLE_DESC_INVOKER_OFFSET;

/// Emits `__rt_throw_current`, the runtime helper that propagates an exception upward through
/// the handler stack. Saves callee-saved registers, retrieves the top handler record from
/// `_exc_handler_top`, runs `__rt_exception_cleanup_frames` to unwind all activation frames,
/// then calls `longjmp` with return value 1 to resume at the nearest catch block. If no handler
/// is registered, falls through to `__rt_throw_current_uncaught`, which writes a 32-byte fatal
/// message to stderr and terminates the process with exit code 1.
/// Tells the exact profiler that an exception has begun unwinding, if it is
/// linked and this program carries the capability.
///
/// Emitted inside the throw helper rather than at each `throw` lowering, because
/// the runtime raises exceptions of its own — bcmath, array value errors, enum
/// cases, static property access, the eval callable helpers — and every one of
/// them jumps to this helper. A hook at the lowering sites would have covered
/// what PHP code throws and silently missed the rest, which is the worse kind of
/// partial: the profile would be right for some exceptions and wrong for others
/// with nothing to say which.
///
/// The slot is null unless `--with-monitoring` filled it, so a binary without
/// the capability pays one load and a not-taken branch, on a path only a throw
/// reaches. The counters are read after the branch, so a dormant binary does not
/// read them at all.
///
/// It passes `_gc_allocs` and `_gc_frees` for the same reason the enter and exit
/// hooks do: the frames an exception destroys are closed at the instant of the
/// throw, and closing them at the throw's clock while using the CATCHER's
/// allocation counters charged the function that threw for every object the
/// handler allocated.
fn emit_instr_throw_hook(emitter: &mut Emitter) {
    let slot = emitter.target.extern_symbol("elephc_instr_throw_fn");
    let skip = "__rt_throw_current_no_instr";
    if emitter.target.arch == Arch::X86_64 {
        abi::emit_load_symbol_to_reg(emitter, "rax", &slot, 0);
        emitter.instruction("test rax, rax");                                   // is the exact profiler linked into this binary?
        emitter.instruction(&format!("jz {skip}"));                             // no capability: skip the hook entirely
        abi::emit_load_symbol_to_reg(emitter, "rdi", "_gc_allocs", 0);          // arg 0: allocations so far, sampled at the throw
        abi::emit_load_symbol_to_reg(emitter, "rsi", "_gc_frees", 0);           // arg 1: frees so far, sampled at the throw
        emitter.instruction("call rax");                                        // record that an unwind started, and where the counters stood
    } else {
        abi::emit_load_symbol_to_reg(emitter, "x9", &slot, 0);
        emitter.instruction(&format!("cbz x9, {skip}"));                        // no capability: skip the hook entirely
        // Both AArch64 symbol loads borrow x9, which is holding the slot.
        emitter.instruction("mov x10, x9");                                     // keep the hook address clear of the loads below
        abi::emit_load_symbol_to_reg(emitter, "x0", "_gc_allocs", 0);           // arg 0: allocations so far, sampled at the throw
        abi::emit_load_symbol_to_reg(emitter, "x1", "_gc_frees", 0);            // arg 1: frees so far, sampled at the throw
        emitter.instruction("blr x10");                                         // record that an unwind started, and where the counters stood
    }
    emitter.label(skip);
}

/// `_web_shutdown_phase` value while the registered shutdown functions run.
pub(crate) const WEB_PHASE_SHUTDOWN: i64 = 1;

/// `_web_shutdown_phase` value while the epilogue releases the main-local variables (destructors).
pub(crate) const WEB_PHASE_CLEANUP: i64 = 2;

/// `_web_shutdown_phase` value once the PHP exception handler answered a throw of a shutdown
/// function and the remaining functions have run: the epilogue goes on right after them.
pub(crate) const WEB_PHASE_HANDLED: i64 = 3;

/// `_web_shutdown_phase` value while the session of a registered handler object is saved.
pub(crate) const WEB_PHASE_SESSION: i64 = 4;

/// Emits the runtime helper that throws the exception in the current slot.
///
/// x86_64 takes its own path: the two architectures differ in which register
/// carries the helper's single argument, which is not a detail the shared
/// body can paper over.
#[cfg(test)]
pub fn emit_throw_current(emitter: &mut Emitter) {
    emit_throw_current_for(emitter, false);
}

/// Emits `__rt_throw_current` with or without the `--web` exit targeting.
///
/// A `--web` binary ends a request on `exit()`/`die()` by raising an unwind that php would not
/// let any `catch` or `finally` see. While the bridge reports an exit in flight, the helper
/// aims the unwind at the OLDEST handler of the current chain: the request's catch-all in the
/// main chain, or the boundary handler of a fiber, whose resumer throws again and so
/// re-targets in its own chain. Handlers in between are abandoned like activation frames are.
pub fn emit_throw_current_for(emitter: &mut Emitter, web: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_throw_current_linux_x86_64(emitter, web);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: throw_current ---");
    emitter.label_global("__rt_throw_current");

    // -- save callee-saved state while the throw helper inspects handler stacks --
    emitter.instruction("sub sp, sp, #48");                                     // reserve stack space for handler state and frame linkage
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address for the throw helper
    emitter.instruction("stp x19, x20, [sp, #16]");                             // preserve callee-saved registers that hold handler metadata
    emitter.instruction("add x29, sp, #32");                                    // install the throw helper's frame pointer
    emit_instr_throw_hook(emitter);
    // Errors the runtime synthesizes were not built by a `new`: record their trace while the
    // throwing frames are still live. Anything already traced, null or private is left alone.
    abi::emit_load_symbol_to_reg(emitter, "x0", "_exc_value", 0);
    emitter.instruction("bl __rt_throwable_capture_trace");                     // record the frames of a runtime-synthesized error
    abi::emit_load_symbol_to_reg(emitter, "x19", "_exc_handler_top", 0);
    abi::emit_load_symbol_to_reg(emitter, "x10", "_debuginfo_guard", 0);
    emitter.instruction("cbz x10, __rt_throw_current_no_debuginfo");            // no run-time __debugInfo() call in flight: ordinary dispatch
    emitter.instruction("orr x11, x19, #1");                                    // tag the handler top so an empty stack still compares non-zero
    emitter.instruction("cmp x10, x11");                                        // did the exception escape the __debugInfo() call without a newer handler?
    emitter.instruction("b.ne __rt_throw_current_no_debuginfo");                // a newer handler (a `try` inside the method) catches it as usual
    emitter.instruction("b __rt_report_debuginfo_exception");                   // PHP: `Warning: Uncaught ...` then `__debuginfo() must return an array`
    emitter.label("__rt_throw_current_no_debuginfo");
    if web {
        emit_web_exit_target(emitter);
    }
    emitter.instruction("cbz x19, __rt_throw_current_uncaught");                // fall back to a fatal uncaught-exception path when no handler exists
    if web {
        emitter.label_shared("__rt_throw_current_land");
    }
    emitter.instruction("bl __rt_pcntl_abort_dispatch");                        // restore PCNTL mask/guard state before a handler exception longjmps
    emitter.instruction("ldr x0, [x19, #8]");                                   // x0 = activation record that should survive this catch
    emitter.instruction("bl __rt_exception_cleanup_frames");                    // run cleanup callbacks for every unwound activation frame
    abi::emit_store_reg_to_symbol(emitter, "xzr", "_concat_off", 0);
    emitter.instruction(&format!("add x0, x19, #{}", TRY_HANDLER_JMP_BUF_OFFSET)); // x0 = jmp_buf base stored inside the active handler record
    emitter.instruction("mov x1, #1");                                          // longjmp return value = 1 to indicate exceptional control flow
    emitter.resume_exception_handler();                                         // transfer control directly back to the saved catch resume point

    // -- uncaught exceptions terminate the process with a fatal message --
    emitter.label("__rt_throw_current_uncaught");
    emitter.instruction("b __rt_dispatch_uncaught_exception");                  // invoke a registered PHP handler or report the uncaught Throwable
    emit_uncaught_exception_handler_aarch64(emitter, web);
}

/// Emits `__rt_throw_current` for Linux x86_64. Uses the System V AMD64 ABI: preserves rbp as
/// frame pointer, saves r12/r13 callee-saved registers, loads `_exc_handler_top` into r12,
/// checks for null handler to branch to the uncaught path, calls
/// `__rt_exception_cleanup_frames` for frame unwinding, then invokes `longjmp` to transfer
/// control to the saved catch resume point. The uncaught path writes 32 bytes to stderr via
/// syscall 1 (write) and terminates via syscall 231 (`exit_group`).
fn emit_throw_current_linux_x86_64(emitter: &mut Emitter, web: bool) {
    emitter.blank();
    emitter.comment("--- runtime: throw_current ---");
    emitter.label_global("__rt_throw_current");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer while the throw helper inspects handler stacks
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the x86_64 throw helper
    emitter.instruction("push r12");                                            // preserve the active handler record pointer across helper calls
    emitter.instruction("push r13");                                            // preserve the scratch callee-saved register used for the fatal path
    emitter.instruction("and rsp, -16");                                        // align nested calls for both called and tail-entered throw paths
    emit_instr_throw_hook(emitter);
    abi::emit_load_symbol_to_reg(emitter, "rax", "_exc_value", 0);
    emitter.instruction("call __rt_throwable_capture_trace");                   // record the frames of a runtime-synthesized error
    abi::emit_load_symbol_to_reg(emitter, "r12", "_exc_handler_top", 0);
    abi::emit_load_symbol_to_reg(emitter, "r10", "_debuginfo_guard", 0);
    emitter.instruction("test r10, r10");                                       // is a run-time __debugInfo() call in flight?
    emitter.instruction("jz __rt_throw_current_no_debuginfo");                  // no: ordinary dispatch
    emitter.instruction("mov r11, r12");                                        // copy the handler top
    emitter.instruction("or r11, 1");                                           // tag it so an empty stack still compares non-zero
    emitter.instruction("cmp r10, r11");                                        // did the exception escape the __debugInfo() call without a newer handler?
    emitter.instruction("je __rt_report_debuginfo_exception");                  // PHP: `Warning: Uncaught ...` then `__debuginfo() must return an array`
    emitter.label("__rt_throw_current_no_debuginfo");
    if web {
        emit_web_exit_target(emitter);
    }
    emitter.instruction("test r12, r12");                                       // is there an active exception handler to receive this throw?
    emitter.instruction("jz __rt_throw_current_uncaught");                      // fall back to a fatal uncaught-exception path when no handler exists
    if web {
        emitter.label_shared("__rt_throw_current_land");
    }
    emitter.instruction("call __rt_pcntl_abort_dispatch");                      // restore PCNTL mask/guard state before a handler exception longjmps
    emitter.instruction("mov rdi, QWORD PTR [r12 + 8]");                        // rdi = activation record that should survive this catch
    emitter.instruction("call __rt_exception_cleanup_frames");                  // run cleanup callbacks for every unwound activation frame
    abi::emit_store_zero_to_symbol(emitter, "_concat_off", 0);
    emitter.instruction(&format!("lea rdi, [r12 + {}]", TRY_HANDLER_JMP_BUF_OFFSET)); // rdi = jmp_buf base stored inside the active handler record
    emitter.instruction("mov esi, 1");                                          // longjmp return value = 1 to indicate exceptional control flow
    emitter.resume_exception_handler();                                         // transfer control directly back to the saved catch resume point

    emitter.label("__rt_throw_current_uncaught");
    emitter.instruction("jmp __rt_dispatch_uncaught_exception");                // invoke a registered PHP handler or report the uncaught Throwable
    emit_uncaught_exception_handler_x86_64(emitter, web);
}

/// Re-aims a throw at the oldest handler of the current chain while an `exit()` is unwinding.
///
/// Runs inside `__rt_throw_current` with the handler top in the helper's handler register
/// (`x19` / `r12`, callee-saved, so the bridge call keeps it). Nothing changes when the bridge
/// reports no exit in flight. An exit with an empty chain is a shutdown callback (the runner
/// clears the chain so ordinary throws stay uncaught): it targets `_web_exit_handler` directly,
/// so the exit ends the request instead of reaching the uncaught-error path.
///
/// An ordinary throw that only the request-wide record is left for (a shutdown callback, a
/// destructor of the request's end) is php's uncaught exception of a request: the registered PHP
/// handler answers it, or the record lands and the response becomes a 500. The worker lives on.
fn emit_web_exit_target(emitter: &mut Emitter) {
    emitter.bl_c("elephc_web_exit_pending");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cbz x0, __rt_throw_current_ordinary");         // no exit() in flight: an ordinary throw
            emitter.instruction("cbnz x19, __rt_throw_current_exit_chain");     // a handler chain exists: walk it toward the oldest record
            abi::emit_symbol_address(emitter, "x11", "_web_exit_handler");
            emitter.instruction("ldr x10, [x11, #8]");                          // x10 = the record's activation word, zero once the handler returned
            emitter.instruction("cbz x10, __rt_throw_current_not_exiting");     // handler frame gone (worker shutdown): the uncaught path decides
            emitter.instruction("mov x19, x11");                                // target the request-wide exit handler record
            emitter.instruction("b __rt_throw_current_not_exiting");            // empty chain (shutdown callback): the request-wide exit handler receives the exit
            emitter.label("__rt_throw_current_exit_chain");
            abi::emit_symbol_address(emitter, "x11", "_web_exit_handler");
            emitter.label("__rt_throw_current_exit_walk");
            emitter.instruction("ldr x10, [x19]");                              // x10 = the next older handler record
            emitter.instruction("cbz x10, __rt_throw_current_not_exiting");     // x19 is the oldest handler: the exit lands there
            emitter.instruction("cmp x10, x11");                                // is the older record the request-wide exit handler?
            emitter.instruction("b.eq __rt_throw_current_not_exiting");         // yes: x19 is the catch-all, the last handler before it
            emitter.instruction("mov x19, x10");                                // skip the newer handler: user catch and finally never see an exit
            emitter.instruction("b __rt_throw_current_exit_walk");              // keep walking toward the oldest handler
            emitter.label("__rt_throw_current_ordinary");
            abi::emit_load_symbol_to_reg(emitter, "x12", "_php_exception_handler_callable", 0);
            abi::emit_symbol_address(emitter, "x11", "_web_exit_handler");
            emitter.instruction("cmp x19, x11");                                // is the request-wide record the only handler left?
            emitter.instruction("b.eq __rt_throw_current_request_end");         // yes: no catch of the program can take the throw
            emitter.instruction("cbnz x19, __rt_throw_current_not_exiting");    // a nearer handler receives the throw
            emitter.instruction("ldr x10, [x11, #8]");                          // x10 = the record's activation word, zero outside a request
            emitter.instruction("cbz x10, __rt_throw_current_not_exiting");     // no request to end: the uncaught path decides
            emitter.label("__rt_throw_current_request_end");
            emitter.instruction("mov x19, x11");                                // the request-wide record ends the phase that threw
            emitter.instruction("cbz x12, __rt_throw_current_not_exiting");     // no PHP exception handler: land there, which answers the 500
            emitter.instruction("b __rt_dispatch_uncaught_exception");          // call the PHP exception handler first
        }
        Arch::X86_64 => {
            emitter.instruction("test rax, rax");                               // is an exit() unwinding the request?
            emitter.instruction("jz __rt_throw_current_ordinary");              // no exit() in flight: an ordinary throw
            emitter.instruction("test r12, r12");                               // is there any handler at all?
            emitter.instruction("jnz __rt_throw_current_exit_chain");           // a handler chain exists: walk it toward the oldest record
            abi::emit_symbol_address(emitter, "r11", "_web_exit_handler");
            emitter.instruction("mov r10, QWORD PTR [r11 + 8]");                // r10 = the record's activation word, zero once the handler returned
            emitter.instruction("test r10, r10");                               // is the --web handler frame still live?
            emitter.instruction("jz __rt_throw_current_not_exiting");           // handler frame gone (worker shutdown): the uncaught path decides
            emitter.instruction("mov r12, r11");                                // target the request-wide exit handler record
            emitter.instruction("jmp __rt_throw_current_not_exiting");          // empty chain (shutdown callback): the request-wide exit handler receives the exit
            emitter.label("__rt_throw_current_exit_chain");
            abi::emit_symbol_address(emitter, "r11", "_web_exit_handler");
            emitter.label("__rt_throw_current_exit_walk");
            emitter.instruction("mov r10, QWORD PTR [r12]");                    // r10 = the next older handler record
            emitter.instruction("test r10, r10");                               // is r12 the oldest handler?
            emitter.instruction("jz __rt_throw_current_not_exiting");           // yes: the exit lands there
            emitter.instruction("cmp r10, r11");                                // is the older record the request-wide exit handler?
            emitter.instruction("je __rt_throw_current_not_exiting");           // yes: r12 is the catch-all, the last handler before it
            emitter.instruction("mov r12, r10");                                // skip the newer handler: user catch and finally never see an exit
            emitter.instruction("jmp __rt_throw_current_exit_walk");            // keep walking toward the oldest handler
            emitter.label("__rt_throw_current_ordinary");
            abi::emit_load_symbol_to_reg(emitter, "rcx", "_php_exception_handler_callable", 0);
            abi::emit_symbol_address(emitter, "r11", "_web_exit_handler");
            emitter.instruction("cmp r12, r11");                                // is the request-wide record the only handler left?
            emitter.instruction("je __rt_throw_current_request_end");           // yes: no catch of the program can take the throw
            emitter.instruction("test r12, r12");                               // is there a nearer handler?
            emitter.instruction("jnz __rt_throw_current_not_exiting");          // yes: it receives the throw
            emitter.instruction("cmp QWORD PTR [r11 + 8], 0");                  // is a request live (activation word set)?
            emitter.instruction("je __rt_throw_current_not_exiting");           // no request to end: the uncaught path decides
            emitter.label("__rt_throw_current_request_end");
            emitter.instruction("mov r12, r11");                                // the request-wide record ends the phase that threw
            emitter.instruction("test rcx, rcx");                               // is a PHP exception handler registered?
            emitter.instruction("jz __rt_throw_current_not_exiting");           // no: land there, which answers the 500
            emitter.instruction("jmp __rt_dispatch_uncaught_exception");        // call the PHP exception handler first
        }
    }
    emitter.label("__rt_throw_current_not_exiting");
}

/// Registers the PHP exception handler that has just run again, unless it registered another.
///
/// php-src only suspends the handler during its own call, so the next uncaught exception of the
/// shutdown reaches it too. The callable is in `x19` / `r12` and the PHP value in `x22` / `r13`.
fn emit_exception_handler_rearm(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x10", "_php_exception_handler_callable", 0);
            emitter.instruction("cbz x10, 3f");                                 // no newer handler: this one stays registered
            emitter.instruction("mov x0, x19");                                 // release the normalized handler descriptor owner
            emitter.instruction("bl __rt_callable_descriptor_release");         // static descriptors are ignored, runtime descriptors are decref'd
            emitter.instruction("mov x0, x22");                                 // release the PHP-visible callback cell retained at registration
            emitter.instruction("bl __rt_decref_mixed");                        // drop the callback value of the replaced handler
            emitter.instruction("b 4f");                                        // keep the handler registered by the call
            emitter.label("3");
            abi::emit_store_reg_to_symbol(emitter, "x19", "_php_exception_handler_callable", 0);
            abi::emit_store_reg_to_symbol(emitter, "x22", "_php_exception_handler_value", 0);
            emitter.label("4");
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", "_php_exception_handler_callable", 0);
            emitter.instruction("test r10, r10");                               // did the handler register another one?
            emitter.instruction("jz 3f");                                       // no newer handler: this one stays registered
            emitter.instruction("mov rax, r12");                                // release the normalized handler descriptor owner
            emitter.instruction("call __rt_callable_descriptor_release");       // static descriptors are ignored, runtime descriptors are decref'd
            emitter.instruction("mov rax, r13");                                // release the PHP-visible callback cell retained at registration
            emitter.instruction("call __rt_decref_mixed");                      // drop the callback value of the replaced handler
            emitter.instruction("jmp 4f");                                      // keep the handler registered by the call
            emitter.label("3");
            abi::emit_store_reg_to_symbol(emitter, "r12", "_php_exception_handler_callable", 0);
            abi::emit_store_reg_to_symbol(emitter, "r13", "_php_exception_handler_value", 0);
            emitter.label("4");
        }
    }
}

/// Releases the registered PHP exception handler before the process exits.
fn emit_exception_handler_drop(emitter: &mut Emitter) {
    let value = match emitter.target.arch {
        Arch::AArch64 => "x0",
        Arch::X86_64 => "rax",
    };
    for (symbol, release) in [
        ("_php_exception_handler_callable", "__rt_callable_descriptor_release"),
        ("_php_exception_handler_value", "__rt_decref_mixed"),
    ] {
        abi::emit_load_symbol_to_reg(emitter, value, symbol, 0);
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
        abi::emit_call_label(emitter, release);
    }
}

/// Ends the phase of a `--web` request whose uncaught exception the PHP handler answered.
///
/// The remaining shutdown functions run first, as in php, and `WEB_PHASE_HANDLED` then tells the
/// landing that the queue is drained. The unwind to the request-wide record is announced to the
/// bridge as an exit, so the status the handler left stands. Falls through to the process exit
/// when no request is live, or in a process the request forked.
fn emit_web_handled_return(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x11", "_web_exit_handler");
            emitter.instruction("ldr x10, [x11, #8]");                          // x10 = the record's activation word, zero outside a request
            emitter.instruction("cbz x10, 6f");                                 // no request to return to: end the process
            abi::emit_load_symbol_to_reg(emitter, "x10", "_web_shutdown_phase", 0);
            emitter.instruction(&format!("cmp x10, #{WEB_PHASE_SHUTDOWN}"));    // did a shutdown function throw?
            emitter.instruction("b.ne 5f");                                     // no: a destructor did, and the queue has already run
            abi::emit_shutdown_functions_call(emitter, true);
            abi::emit_store_imm_to_symbol(emitter, "_web_shutdown_phase", 0, WEB_PHASE_HANDLED);
            emitter.label("5");
            emitter.instruction("mov x0, #0");                                  // the status is ignored by a web response
            emitter.bl_c("elephc_web_exit_begin");
            emitter.instruction("cbz x0, 6f");                                  // a forked child ends here instead
            abi::emit_symbol_address(emitter, "x19", "_web_exit_handler");
            emitter.instruction("b __rt_throw_current_land");                   // unwind to the request-wide record
            emitter.label("6");
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r11", "_web_exit_handler");
            emitter.instruction("cmp QWORD PTR [r11 + 8], 0");                  // is a request live (activation word set)?
            emitter.instruction("je 6f");                                       // no request to return to: end the process
            abi::emit_load_symbol_to_reg(emitter, "r10", "_web_shutdown_phase", 0);
            emitter.instruction(&format!("cmp r10, {WEB_PHASE_SHUTDOWN}"));     // did a shutdown function throw?
            emitter.instruction("jne 5f");                                      // no: a destructor did, and the queue has already run
            abi::emit_shutdown_functions_call(emitter, true);
            abi::emit_store_imm_to_symbol(emitter, "_web_shutdown_phase", 0, WEB_PHASE_HANDLED);
            emitter.label("5");
            emitter.instruction("xor edi, edi");                                // the status is ignored by a web response
            emitter.bl_c("elephc_web_exit_begin");
            emitter.instruction("test rax, rax");                               // is this the process serving the request?
            emitter.instruction("jz 6f");                                       // a forked child ends here instead
            abi::emit_symbol_address(emitter, "r12", "_web_exit_handler");
            emitter.instruction("jmp __rt_throw_current_land");                 // unwind to the request-wide record
            emitter.label("6");
        }
    }
}

/// Emits the AArch64 terminal dispatcher for a registered PHP exception handler.
fn emit_uncaught_exception_handler_aarch64(emitter: &mut Emitter, web: bool) {
    emitter.label_global("__rt_dispatch_uncaught_exception");
    abi::emit_load_symbol_to_reg(emitter, "x19", "_php_exception_handler_callable", 0);
    emitter.instruction("cbnz x19, 1f");                                        // dispatch through the PHP handler when one is active
    emitter.instruction("b __rt_report_uncaught_exception");                    // preserve the ordinary fatal report through a linkable branch
    emitter.label("1");
    abi::emit_store_zero_to_symbol(emitter, "_php_exception_handler_callable", 0);
    abi::emit_load_symbol_to_reg(emitter, "x22", "_php_exception_handler_value", 0);
    abi::emit_store_zero_to_symbol(emitter, "_php_exception_handler_value", 0);
    abi::emit_load_symbol_to_reg(emitter, "x21", "_exc_value", 0);

    emitter.instruction("mov x0, #6");                                          // runtime tag 6 boxes the thrown object for the handler argument
    emitter.instruction("mov x1, x21");                                         // pass the active Throwable payload
    emitter.instruction("mov x2, #0");                                          // object values have no high payload word
    emitter.instruction("bl __rt_mixed_from_value");                            // create the boxed Throwable argument
    emitter.instruction("mov x20, x0");                                         // preserve the argument cell across array allocation
    emitter.instruction("mov x0, #1");                                          // allocate one visible handler argument slot
    emitter.instruction("mov x1, #8");                                          // indexed array elements begin with the generic runtime shape
    emitter.instruction("bl __rt_array_new");                                   // create the descriptor invoker argument array
    emitter.instruction("mov x1, x20");                                         // append the boxed Throwable cell
    emitter.instruction("bl __rt_array_push_refcounted");                       // the array retains its own argument-cell owner
    emitter.instruction("mov x21, x0");                                         // preserve the completed raw argument array
    emitter.instruction("mov x0, x20");                                         // release the construction-time Mixed owner
    emitter.instruction("bl __rt_decref_mixed");                                // leave ownership solely with the array
    emitter.instruction("mov x0, #4");                                          // runtime tag 4 boxes the indexed argument array
    emitter.instruction("mov x1, x21");                                         // pass the raw array payload
    emitter.instruction("mov x2, #0");                                          // arrays have no high payload word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the argument container for the uniform invoker ABI
    emitter.instruction("mov x20, x0");                                         // keep the boxed container across raw-array release
    emitter.instruction("mov x0, x21");                                         // drop the raw array's construction owner
    emitter.instruction("bl __rt_decref_any");                                  // the boxed container now owns the array

    emitter.instruction(&format!("ldr x9, [x19, #{CALLABLE_DESC_INVOKER_OFFSET}]")); // load the handler's uniform invoker entry
    emitter.instruction("cbnz x9, 2f");                                         // continue only with a valid uniform invoker
    emitter.instruction("b __rt_report_uncaught_exception");                    // fall back to the safe fatal report through a linkable branch
    emitter.label("2");
    emitter.instruction("mov x0, x19");                                         // invoker argument 0 is the callable descriptor
    emitter.instruction("mov x1, x20");                                         // invoker argument 1 is the boxed argument array
    emitter.instruction("blr x9");                                              // execute the user exception handler exactly once
    emitter.instruction("bl __rt_decref_mixed");                                // release the handler's boxed return value
    emitter.instruction("mov x0, x20");                                         // release the boxed argument container
    emitter.instruction("bl __rt_decref_mixed");                                // deep-release its retained Throwable argument
    emit_exception_handler_rearm(emitter);
    abi::emit_load_symbol_to_reg(emitter, "x0", "_exc_value", 0);
    emitter.instruction("bl __rt_decref_any");                                  // release the uncaught Throwable after the callback returns
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    if web {
        emit_web_handled_return(emitter);
    }
    // php-src keeps calling the shutdown functions after the handler, even when the exception
    // escaped one of them: force the run in progress to drain the rest.
    abi::emit_shutdown_functions_call(emitter, true);
    emit_exception_handler_drop(emitter);
    emitter.instruction("bl __rt_ob_flush_all");                                // flush output produced by the terminal handler
    abi::emit_exit(emitter, 0);
}

/// Emits the Linux x86_64 terminal dispatcher for a registered PHP exception handler.
fn emit_uncaught_exception_handler_x86_64(emitter: &mut Emitter, web: bool) {
    emitter.label_global("__rt_dispatch_uncaught_exception");
    emitter.instruction("and rsp, -16");                                        // establish SysV call alignment on the terminal path
    abi::emit_load_symbol_to_reg(emitter, "r12", "_php_exception_handler_callable", 0);
    emitter.instruction("test r12, r12");                                       // is a PHP exception handler registered?
    emitter.instruction("jz __rt_report_uncaught_exception");                   // no, preserve the ordinary uncaught fatal report
    abi::emit_store_zero_to_symbol(emitter, "_php_exception_handler_callable", 0);
    abi::emit_load_symbol_to_reg(emitter, "r13", "_php_exception_handler_value", 0);
    abi::emit_store_zero_to_symbol(emitter, "_php_exception_handler_value", 0);
    abi::emit_load_symbol_to_reg(emitter, "r15", "_exc_value", 0);

    emitter.instruction("mov rax, 6");                                          // runtime tag 6 boxes the thrown object
    emitter.instruction("mov rdi, r15");                                        // pass the active Throwable payload
    emitter.instruction("xor esi, esi");                                        // object values have no high payload word
    emitter.instruction("call __rt_mixed_from_value");                          // create the boxed Throwable argument
    emitter.instruction("mov r14, rax");                                        // preserve the argument cell across array allocation
    emitter.instruction("mov edi, 1");                                          // allocate one visible handler argument slot
    emitter.instruction("mov esi, 8");                                          // indexed array elements begin with the generic runtime shape
    emitter.instruction("call __rt_array_new");                                 // create the descriptor invoker argument array
    emitter.instruction("mov rdi, rax");                                        // append into the new raw array
    emitter.instruction("mov rsi, r14");                                        // append the boxed Throwable cell
    emitter.instruction("call __rt_array_push_refcounted");                     // the array retains its own argument-cell owner
    emitter.instruction("mov r15, rax");                                        // preserve the completed raw argument array
    emitter.instruction("mov rax, r14");                                        // release the construction-time Mixed owner
    emitter.instruction("call __rt_decref_mixed");                              // leave ownership solely with the array
    emitter.instruction("mov rax, 4");                                          // runtime tag 4 boxes the indexed argument array
    emitter.instruction("mov rdi, r15");                                        // pass the raw array payload
    emitter.instruction("xor esi, esi");                                        // arrays have no high payload word
    emitter.instruction("call __rt_mixed_from_value");                          // box the argument container for the uniform invoker ABI
    emitter.instruction("mov r14, rax");                                        // keep the boxed container across raw-array release
    emitter.instruction("mov rax, r15");                                        // drop the raw array's construction owner
    emitter.instruction("call __rt_decref_any");                                // the boxed container now owns the array

    emitter.instruction(&format!("mov r10, QWORD PTR [r12 + {CALLABLE_DESC_INVOKER_OFFSET}]")); // load the handler's uniform invoker entry
    emitter.instruction("test r10, r10");                                       // reject malformed descriptors without an invoker
    emitter.instruction("jz __rt_report_uncaught_exception");                   // fall back to the safe fatal report
    emitter.instruction("mov rdi, r12");                                        // invoker argument 0 is the callable descriptor
    emitter.instruction("mov rsi, r14");                                        // invoker argument 1 is the boxed argument array
    emitter.instruction("call r10");                                            // execute the user exception handler exactly once
    emitter.instruction("call __rt_decref_mixed");                              // release the handler's boxed return value
    emitter.instruction("mov rax, r14");                                        // release the boxed argument container
    emitter.instruction("call __rt_decref_mixed");                              // deep-release its retained Throwable argument
    emit_exception_handler_rearm(emitter);
    abi::emit_load_symbol_to_reg(emitter, "rax", "_exc_value", 0);
    emitter.instruction("call __rt_decref_any");                                // release the uncaught Throwable after the callback returns
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    if web {
        emit_web_handled_return(emitter);
    }
    // php-src keeps calling the shutdown functions after the handler, even when the exception
    // escaped one of them: force the run in progress to drain the rest.
    abi::emit_shutdown_functions_call(emitter, true);
    emit_exception_handler_drop(emitter);
    emitter.instruction("call __rt_ob_flush_all");                              // flush output produced by the terminal handler
    abi::emit_exit(emitter, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// The helper's assembly for one platform/arch pair, so a test can assert
    /// on what each target actually emits.
    fn emitted(platform: Platform, arch: Arch) -> String {
        let mut emitter = Emitter::new(Target::new(platform, arch));
        emit_throw_current(&mut emitter);
        emitter.output()
    }

    /// Only a `--web` runtime asks the bridge whether an `exit()` is unwinding, and walks the
    /// handler chain to its oldest record when it is, on every target; the plain runtime is
    /// byte-for-byte what it was.
    #[test]
    fn web_exit_targeting_is_emitted_only_for_web_runtimes() {
        for (platform, arch, call, walk) in [
            (Platform::MacOS, Arch::AArch64, "bl _elephc_web_exit_pending", "ldr x10, [x19]"),
            (Platform::Linux, Arch::AArch64, "bl elephc_web_exit_pending", "ldr x10, [x19]"),
            (Platform::Linux, Arch::X86_64, "call elephc_web_exit_pending", "mov r10, QWORD PTR [r12]"),
        ] {
            let mut web = Emitter::new(Target::new(platform, arch));
            emit_throw_current_for(&mut web, true);
            let asm = web.output();
            assert!(asm.contains(call), "{platform:?} {arch:?}: no exit query\n{asm}");
            assert!(asm.contains(walk), "{platform:?} {arch:?}: no oldest-handler walk\n{asm}");
            assert!(!emitted(platform, arch).contains("elephc_web_exit_pending"));
        }
    }

    /// An exit with an empty handler chain (a shutdown callback; the runner clears the chain)
    /// targets the request-wide record, but only while its activation word is live, on every
    /// target.
    #[test]
    fn web_exit_with_an_empty_chain_targets_the_live_request_record() {
        for (platform, arch, live_check, retarget) in [
            (Platform::MacOS, Arch::AArch64, "ldr x10, [x11, #8]", "mov x19, x11"),
            (Platform::Linux, Arch::AArch64, "ldr x10, [x11, #8]", "mov x19, x11"),
            (Platform::Linux, Arch::X86_64, "mov r10, QWORD PTR [r11 + 8]", "mov r12, r11"),
        ] {
            let mut web = Emitter::new(Target::new(platform, arch));
            emit_throw_current_for(&mut web, true);
            let asm = web.output();
            assert!(asm.contains(live_check), "{platform:?} {arch:?}: no liveness check\n{asm}");
            assert!(asm.contains(retarget), "{platform:?} {arch:?}: no retarget\n{asm}");
        }
    }

    /// An ordinary throw only the request-wide record is left for goes to the PHP exception handler
    /// when there is one, and a handled one unwinds to that record as an exit, on every target. The
    /// plain runtime still ends the process.
    #[test]
    fn web_uncaught_throws_end_the_request_on_every_target() {
        for (platform, arch, dispatch, land) in [
            (Platform::MacOS, Arch::AArch64, "b __rt_dispatch_uncaught_exception", "b __rt_throw_current_land"),
            (Platform::Linux, Arch::AArch64, "b __rt_dispatch_uncaught_exception", "b __rt_throw_current_land"),
            (Platform::Linux, Arch::X86_64, "jmp __rt_dispatch_uncaught_exception", "jmp __rt_throw_current_land"),
        ] {
            let mut web = Emitter::new(Target::new(platform, arch));
            emit_throw_current_for(&mut web, true);
            let asm = web.output();
            let request_end = asm.split_once("__rt_throw_current_request_end:").unwrap().1;
            let request_end = request_end.split_once("__rt_throw_current_not_exiting:").unwrap().0;
            assert!(request_end.contains(dispatch), "{platform:?} {arch:?}: no dispatch\n{asm}");
            assert!(asm.contains(land), "{platform:?} {arch:?}: no landing\n{asm}");
            assert!(asm.contains("elephc_web_exit_begin"), "{platform:?} {arch:?}: status not kept\n{asm}");
            let plain = emitted(platform, arch);
            assert!(!plain.contains("__rt_throw_current_land"), "{platform:?} {arch:?}\n{plain}");
            assert!(!plain.contains("_web_shutdown_phase"), "{platform:?} {arch:?}\n{plain}");
        }
    }

    /// Tail branches and ordinary calls both enter an unwinder that makes aligned SysV calls.
    #[test]
    fn x86_unwinder_aligns_nested_calls_from_both_entry_shapes() {
        let asm = emitted(Platform::Linux, Arch::X86_64);
        let body = asm.split_once("__rt_throw_current:").unwrap().1
            .split_once("call __rt_pcntl_abort_dispatch").unwrap().0;
        for initial in [0i64, 8] {
            let mut stack = initial;
            let mut calls = 0;
            for line in body.lines() {
                let instruction = line.split("//").next().unwrap().trim();
                if instruction.starts_with("push ") { stack -= 8; }
                else if instruction == "and rsp, -16" { stack &= -16; }
                else if instruction.starts_with("call ") {
                    assert_eq!(stack.rem_euclid(16), 0, "entry alignment {initial}: {instruction}");
                    calls += 1;
                }
            }
            assert!(calls > 0, "the instrumentation hook must be covered");
            assert_eq!(stack.rem_euclid(16), 0, "PCNTL cleanup alignment for entry {initial}");
        }
    }

    /// Every throw tells the profiler, and pays nothing when there is none.
    ///
    /// The call is INDIRECT through a runtime slot rather than a direct call to
    /// `elephc_instr_throw`, so a binary without the capability links and runs
    /// with a null slot instead of an undefined symbol.
    #[test]
    fn the_unwinder_notifies_the_profiler_through_a_nullable_slot() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let asm = emitted(platform, arch);
            let target = Target::new(platform, arch);
            let slot = target.extern_symbol("elephc_instr_throw_fn");
            assert!(
                asm.contains(&slot),
                "{platform:?}/{arch:?} never reads the throw slot:\n{asm}"
            );
            let guarded = asm.contains("cbz x9,") || asm.contains("jz __rt_throw_current_no_instr");
            assert!(guarded, "{platform:?}/{arch:?} calls the hook unguarded:\n{asm}");
            let indirect = asm.contains("blr x10") || asm.contains("call rax");
            assert!(indirect, "{platform:?}/{arch:?} does not call through the slot:\n{asm}");
        }
    }

    /// The hook hands over the heap counters, and does not lose the slot doing it.
    ///
    /// Both AArch64 symbol loads use x9 as scratch, so reading the counters into
    /// the argument registers overwrites a slot pointer left in x9. The call has
    /// to go through a register the loads do not touch — and the loads have to
    /// sit after the guard, so a binary without the capability still pays only
    /// the load and the branch.
    #[test]
    fn the_hook_passes_the_heap_counters_without_clobbering_itself() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let asm = emitted(platform, arch);
            for counter in ["_gc_allocs", "_gc_frees"] {
                assert!(
                    asm.contains(counter),
                    "{platform:?}/{arch:?} never reads {counter}:\n{asm}"
                );
            }
            let (guard, call) = match arch {
                Arch::X86_64 => ("jz __rt_throw_current_no_instr", "call rax"),
                Arch::AArch64 => ("cbz x9, __rt_throw_current_no_instr", "blr x10"),
            };
            let guard_at = asm.find(guard).expect("the hook is guarded");
            let allocs_at = asm.find("_gc_allocs").expect("the hook reads _gc_allocs");
            let call_at = asm.find(call).expect("the hook calls through the slot");
            assert!(
                guard_at < allocs_at,
                "{platform:?}/{arch:?} reads the counters before the guard, so a \
                 dormant binary pays for them:\n{asm}"
            );
            assert!(allocs_at < call_at, "{platform:?}/{arch:?} reads them too late:\n{asm}");
            if arch == Arch::AArch64 {
                assert!(
                    asm.contains("mov x10, x9"),
                    "{platform:?}/{arch:?} calls a slot the counter loads clobbered:\n{asm}"
                );
            }
        }
    }

    /// The hook must come after the callee-saved registers are pushed.
    ///
    /// That is what makes the call safe — the return address is already stored —
    /// and on x86_64 it is also what leaves `rsp` 16-byte aligned at the call
    /// site, which the ABI requires and which this branch has already had to fix
    /// once in `main`'s epilogue.
    #[test]
    fn the_hook_sits_after_the_registers_are_saved() {
        let asm = emitted(Platform::Linux, Arch::X86_64);
        let saves = asm.find("push r13").expect("x86_64 saves r13");
        let hook = asm.find("call rax").expect("x86_64 calls the hook");
        assert!(hook > saves, "the hook runs before the registers are saved:\n{asm}");

        let asm = emitted(Platform::MacOS, Arch::AArch64);
        let saves = asm.find("stp x19, x20").expect("aarch64 saves x19/x20");
        let hook = asm.find("blr x10").expect("aarch64 calls the hook");
        assert!(hook > saves, "the hook runs before the registers are saved:\n{asm}");
    }
}
