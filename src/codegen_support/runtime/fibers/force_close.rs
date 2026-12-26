//! Purpose:
//! Closes suspended native coroutines through ordinary PHP finally and frame unwinding.
//!
//! Called from:
//! - Native Fiber/Generator destructor table entries and suspension guards.
//!
//! Key details:
//! - Class sentinel -3 is an internal unwind marker that matches no PHP catch clause.
//! - The entry boundary consumes only that marker; real cleanup exceptions propagate.
//! - A reserved coroutine word records force-close state without changing public layouts.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch, sentinels::{emit_throwable_creation_line_from_call_site, x86_64_heap_kind_word}};
use crate::codegen_support::runtime::arrays::gc_candidates::{load, op, restore, save};

/// Offset of a borrowed forced-unwind marker, zero outside a force-close operation.
pub(crate) const FORCE_CLOSE_OFFSET: i32 = 224;

/// Emits destruction, marker absorption and forbidden suspension errors on both ABIs.
pub(crate) fn emit(e: &mut Emitter) {
    close(e);
    absorb(e);
    error(e);
    throw_new(e);
}

/// Executes the existing suspension point's exceptional continuation under protected cleanup.
fn close(e: &mut Emitter) {
    e.blank();
    e.label_global("__rt_coroutine_force_close");
    abi::emit_frame_prologue(e, 64);
    op(e, "str x0, [sp]", "mov QWORD PTR [rsp], rdi", "keep the borrowed coroutine alive under its destructor guard or GC pin");
    restore(e, 0);
    op(e, "ldr x9, [x0, #8]", "mov r10, QWORD PTR [rax + 8]", "not-started and completed coroutines have no suspended body to unwind");
    op(e, "cmp x9, #2", "cmp r10, 2", "force-close only a stable suspended coroutine");
    op(e, "b.ne __rt_coroutine_close_return", "jne __rt_coroutine_close_return", "leave empty or already completed coroutine bodies untouched");
    op(e, "mov x0, #8", "mov eax, 8", "allocate one internal object-shaped marker with no PHP properties");
    abi::emit_call_label(e, "__rt_heap_alloc");
    kind(e, 4);
    op(e, "mov x9, #-3", "mov QWORD PTR [rax], -3", "the internal class sentinel is outside every PHP catch hierarchy");
    if e.target.arch == Arch::AArch64 { op(e, "str x9, [x0]", "", "stamp the uncatchable forced-unwind class identity"); }
    save(e, 8);
    op(e, "ldr x9, [sp]", "mov r10, QWORD PTR [rsp]", "publish a borrowed marker as this coroutine's force-close guard");
    op(e, "str x0, [x9, #224]", "mov QWORD PTR [r10 + 224], rax", "prevent yield or suspend from abandoning the cancellation unwind");
    op(e, "str xzr, [sp, #16]", "mov QWORD PTR [rsp + 16], 0", "initialize the independently owned real-cleanup exception output");
    abi::emit_symbol_address(e, abi::int_arg_reg_name(e.target, 0), "__rt_coroutine_close_resume");
    op(e, "ldr x1, [sp]", "mov rsi, QWORD PTR [rsp]", "resume the same suspended coroutine with its private marker");
    op(e, "add x2, sp, #16", "lea rdx, [rsp + 16]", "retain a real finally exception while remaining native teardown continues");
    abi::emit_call_label(e, "__rt_cleanup_invoke");
    op(e, "ldr x9, [sp]", "mov r10, QWORD PTR [rsp]", "restore ordinary coroutine state after the exceptional continuation completes");
    op(e, "str xzr, [x9, #224]", "mov QWORD PTR [r10 + 224], 0", "retire only this coroutine's force-close guard");
    restore(e, 8);
    abi::emit_call_label(e, "__rt_decref_any");
    restore(e, 16);
    abi::emit_branch_if_int_result_zero(e, "__rt_coroutine_close_return");
    abi::emit_store_reg_to_symbol(e, abi::int_result_reg(e), "_exc_value", 0);
    abi::emit_frame_restore(e, 64);
    abi::emit_jump(e, "__rt_throw_current");
    e.label("__rt_coroutine_close_return");
    abi::emit_frame_restore(e, 64);
    abi::emit_return(e);
    e.label_global("__rt_coroutine_close_resume");
    abi::emit_frame_prologue(e, 16);
    op(e, "ldr x1, [x0, #224]", "mov rsi, QWORD PTR [rdi + 224]", "the pending throw slot retains its own marker reference");
    abi::emit_call_label(e, "__rt_fiber_throw");
    abi::emit_call_label(e, "__rt_decref_any");
    abi::emit_frame_restore(e, 16);
    abi::emit_return(e);
}

/// Moves an escaping Throwable to the resumer, consuming only internal forced-unwind markers.
fn absorb(e: &mut Emitter) {
    e.label_global("__rt_coroutine_unwind_result");
    abi::emit_frame_prologue(e, 16);
    op(e, "mov x9, x0", "mov rax, rdi", "take the escaping exception owner through the native result convention");
    op(e, "ldr x10, [x0]", "cmp QWORD PTR [rax], -3", "an internal unwind marker must never become a PHP-visible exception");
    if e.target.arch == Arch::AArch64 { op(e, "cmn x10, #3", "", "recognize the private class sentinel without consulting PHP metadata"); }
    op(e, "b.ne __rt_coroutine_unwind_real", "jne __rt_coroutine_unwind_real", "transfer real finally or destructor exceptions unchanged");
    load(e, "x10", "r11", "_fiber_current");
    op(e, &format!("ldr x10, [x10, #{FORCE_CLOSE_OFFSET}]"), &format!("cmp QWORD PTR [r11 + {FORCE_CLOSE_OFFSET}], 0"), "is this the coroutine being force-closed?");
    op(e, "cbz x10, __rt_coroutine_unwind_real", "je __rt_coroutine_unwind_real", "a generator passes its closing Fiber's marker on to it");
    abi::emit_call_label(e, "__rt_decref_any");
    op(e, "mov x0, #0", "xor eax, eax", "normal forced termination has no pending PHP Throwable");
    e.label("__rt_coroutine_unwind_real");
    abi::emit_frame_restore(e, 16);
    abi::emit_return(e);
}

/// Emits the inline fast guard of `__rt_coroutine_suspend`, with the running context in
/// x19/r12, the yielded value in x20/r13 and the coroutine to suspend in x21/r14.
pub(super) fn suspend_guard(e: &mut Emitter) {
    op(e, "cmp x19, x21", "cmp r12, r14", "does this suspension cross generator stacks?");
    op(e, "b.eq __rt_fiber_suspend_close_own", "je __rt_fiber_suspend_close_own", "a coroutine suspending itself has a single guard");
    op(e, &format!("ldr x9, [x19, #{FORCE_CLOSE_OFFSET}]"), &format!("cmp QWORD PTR [r12 + {FORCE_CLOSE_OFFSET}], 0"), "a force-closed generator cannot switch its Fiber away");
    op(e, "cbz x9, __rt_fiber_suspend_close_own", "je __rt_fiber_suspend_close_own", "live generators may suspend the enclosing Fiber");
    super::api::emit_force_close_unpark(e, "__rt_fiber_suspend_switch_no_instr");
    op(e, "mov x0, x20", "mov rax, r13", "the forbidden suspension still consumes its yielded Mixed owner");
    abi::emit_call_label(e, "__rt_decref_mixed");
    abi::emit_symbol_address(e, abi::int_arg_reg_name(e.target, 0), "_fiber_msg_switch_signal");
    op(e, "mov x1, #49", "mov esi, 49", "retain the exact static PHP diagnostic length");
    abi::emit_call_label(e, "__rt_fiber_throw_state_error");
    e.label("__rt_fiber_suspend_close_own");
    op(e, &format!("ldr x9, [x21, #{FORCE_CLOSE_OFFSET}]"), &format!("cmp QWORD PTR [r14 + {FORCE_CLOSE_OFFSET}], 0"), "force-close may run finally code but cannot suspend again");
    op(e, "cbz x9, __rt_fiber_suspend_close_ok", "je __rt_fiber_suspend_close_ok", "ordinary suspension keeps its existing ownership path");
    super::api::emit_force_close_unpark(e, "__rt_fiber_suspend_close_no_instr");
    op(e, "mov x0, x20", "mov rdi, r13", "the forbidden suspension still consumes its yielded Mixed owner");
    op(e, "mov x1, x21", "mov rsi, r14", "the diagnostic depends on what was being suspended");
    abi::emit_call_label(e, "__rt_coroutine_close_error");
    e.label("__rt_fiber_suspend_close_ok");
}

/// Releases a rejected yield value, then raises PHP's forbidden-suspension diagnostic for the
/// coroutine in x1/rsi: an `Error` for a generator, a `FiberError` for a Fiber.
fn error(e: &mut Emitter) {
    e.label_global("__rt_coroutine_close_error");
    abi::emit_frame_prologue(e, 32);
    op(e, "str x1, [sp]", "mov QWORD PTR [rsp], rsi", "keep the rejected coroutine across the release");
    if e.target.arch == Arch::X86_64 { op(e, "", "mov rax, rdi", "release the consumed suspension argument through the native GC ABI"); }
    abi::emit_call_label(e, "__rt_decref_any");
    op(e, "ldr x11, [sp]", "mov r10, QWORD PTR [rsp]", "recover the rejected coroutine");
    abi::emit_frame_restore(e, 32);
    op(e, "ldr x11, [x11]", "mov r10, QWORD PTR [r10]", "choose PHP's forced-close diagnostic from the native class");
    load(e, "x10", "r11", "_generator_class_id");
    op(e, "cmp x11, x10", "cmp r10, r11", "Generator yield and Fiber suspend have distinct Error subclasses");
    op(e, "b.ne __rt_coroutine_close_fiber_error", "jne __rt_coroutine_close_fiber_error", "use FiberError for a suspended Fiber's forbidden switch");
    let cases = [("_spl_error_class_id", "_generator_msg_force_close", 53), ("_fiber_error_class_id", "_fiber_msg_force_close", 38)];
    for (index, (class, message, length)) in cases.into_iter().enumerate() {
        if index == 1 { e.label("__rt_coroutine_close_fiber_error"); }
        load(e, abi::int_arg_reg_name(e.target, 0), abi::int_arg_reg_name(e.target, 0), class);
        abi::emit_symbol_address(e, abi::int_arg_reg_name(e.target, 1), message);
        op(e, &format!("mov x2, #{length}"), &format!("mov edx, {length}"), "retain the exact static PHP diagnostic length");
        abi::emit_jump(e, "__rt_throw_new_error");
    }
}

/// Emits `__rt_throw_new_error`, which constructs a Throwable and raises it without returning.
/// Input: x0/rdi = class id, x1/rsi = message bytes, x2/rdx = message length.
fn throw_new(e: &mut Emitter) {
    e.label_global("__rt_throw_new_error");
    abi::emit_frame_prologue(e, 48);
    for index in 0..3 {
        let register = abi::int_arg_reg_name(e.target, index);
        op(e, &format!("str {register}, [sp, #{}]", index * 8), &format!("mov QWORD PTR [rsp + {}], {register}", index * 8), "save one Throwable field across the allocation");
    }
    op(e, "mov x0, #56", "mov eax, 56", "allocate the standard Throwable payload");
    abi::emit_call_label(e, "__rt_heap_alloc");
    kind(e, 6);
    abi::emit_call_label(e, "__rt_object_handle_acquire");
    for offset in [0, 8, 16] {
        op(e, &format!("ldr x9, [sp, #{offset}]"), &format!("mov r10, QWORD PTR [rsp + {offset}]"), "recover one saved error field");
        op(e, &format!("str x9, [x0, #{offset}]"), &format!("mov QWORD PTR [rax + {offset}], r10"), "publish the native class or immutable message metadata");
    }
    op(e, "str xzr, [x0, #24]", "mov QWORD PTR [rax + 24], 0", "the exception code defaults to zero");
    op(e, "str xzr, [x0, #40]", "mov QWORD PTR [rax + 40], 0", "the previous exception defaults to null");
    emit_throwable_creation_line_from_call_site(e, abi::int_result_reg(e));
    abi::emit_store_reg_to_symbol(e, abi::int_result_reg(e), "_exc_value", 0);
    abi::emit_frame_restore(e, 48);
    abi::emit_jump(e, "__rt_throw_current");
}

/// Stamps heap kind `kind` (4 for the internal marker, 6 for a PHP Throwable) on a new object.
fn kind(e: &mut Emitter, kind: u32) {
    op(e, &format!("mov x9, #{kind}"), &format!("mov r10, 0x{:x}", x86_64_heap_kind_word(kind)), "use the canonical target-aware physical object representation");
    op(e, "str x9, [x0, #-8]", "mov QWORD PTR [rax - 8], r10", "publish managed object storage before exception handling observes it");
}
