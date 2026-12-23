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

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::runtime::arrays::gc_candidates::{load, op, restore, save};

use elephc_memoir::coroutine_storage;

/// Emits destruction, marker absorption and forbidden suspension errors on both ABIs.
pub(crate) fn emit(e: &mut Emitter) {
    close(e);
    absorb(e);
    error(e);
}

/// Executes the existing suspension point's exceptional continuation under protected cleanup.
fn close(e: &mut Emitter) {
    e.blank();
    e.label_global("__rt_coroutine_force_close");
    abi::emit_frame_prologue(e, 64);
    op(e, "str x0, [sp]", "mov QWORD PTR [rsp], rdi", "keep the borrowed coroutine alive under its destructor guard or GC pin");
    restore(e, 0);
    let (coroutine, state) = match e.target.arch {
        Arch::AArch64 => ("x0", "x9"),
        Arch::X86_64 => ("rax", "r10"),
    };
    coroutine_storage::emit_load_state(e, state, coroutine);
    coroutine_storage::emit_compare_loaded_state(e, state, coroutine_storage::CoroutineState::Suspended);
    op(e, "b.ne __rt_coroutine_close_return", "jne __rt_coroutine_close_return", "leave empty or already completed coroutine bodies untouched");
    op(e, "mov x0, #8", "mov eax, 8", "allocate one internal object-shaped marker with no PHP properties");
    elephc_memoir::coroutine_storage::emit_unwind_marker(e);
    save(e, 8);
    op(e, "ldr x9, [sp]", "mov r10, QWORD PTR [rsp]", "publish a borrowed marker as this coroutine's force-close guard");
    match e.target.arch {
        Arch::AArch64 => coroutine_storage::emit_publish_force_close(e, "x9", "x0"),
        Arch::X86_64 => coroutine_storage::emit_publish_force_close(e, "r10", "rax"),
    }
    op(e, "str xzr, [sp, #16]", "mov QWORD PTR [rsp + 16], 0", "initialize the independently owned real-cleanup exception output");
    abi::emit_symbol_address(e, abi::int_arg_reg_name(e.target, 0), "__rt_coroutine_close_resume");
    op(e, "ldr x1, [sp]", "mov rsi, QWORD PTR [rsp]", "resume the same suspended coroutine with its private marker");
    op(e, "add x2, sp, #16", "lea rdx, [rsp + 16]", "retain a real finally exception while remaining native teardown continues");
    abi::emit_call_label(e, "__rt_cleanup_invoke");
    op(e, "ldr x9, [sp]", "mov r10, QWORD PTR [rsp]", "restore ordinary coroutine state after the exceptional continuation completes");
    match e.target.arch {
        Arch::AArch64 => coroutine_storage::emit_clear_force_close(e, "x9"),
        Arch::X86_64 => coroutine_storage::emit_clear_force_close(e, "r10"),
    }
    restore(e, 8);
    abi::emit_call_label(e, "__rt_decref_any");
    restore(e, 16);
    abi::emit_branch_if_int_result_zero(e, "__rt_coroutine_close_return");
    elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_publish(e, abi::int_result_reg(e));
    abi::emit_frame_restore(e, 64);
    abi::emit_jump(e, "__rt_throw_current");
    e.label("__rt_coroutine_close_return");
    abi::emit_frame_restore(e, 64);
    abi::emit_return(e);
    e.label_global("__rt_coroutine_close_resume");
    abi::emit_frame_prologue(e, 16);
    match e.target.arch {
        Arch::AArch64 => coroutine_storage::emit_borrow_force_close(e, "x0", "x1"),
        Arch::X86_64 => coroutine_storage::emit_borrow_force_close(e, "rdi", "rsi"),
    }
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
    abi::emit_call_label(e, "__rt_decref_any");
    op(e, "mov x0, #0", "xor eax, eax", "normal forced termination has no pending PHP Throwable");
    e.label("__rt_coroutine_unwind_real");
    abi::emit_frame_restore(e, 16);
    abi::emit_return(e);
}

/// Emits the inline fast guard while suspension keeps current/value in x19/x20 or r12/r13.
pub(super) fn suspend_guard(e: &mut Emitter) {
    let fiber = match e.target.arch {
        Arch::AArch64 => "x19",
        Arch::X86_64 => "r12",
    };
    coroutine_storage::emit_branch_without_force_close(e, fiber, "__rt_fiber_suspend_close_ok");
    super::api::emit_force_close_unpark(e);
    op(e, "mov x0, x20", "mov rdi, r13", "the forbidden suspension still consumes its yielded Mixed owner");
    abi::emit_call_label(e, "__rt_coroutine_close_error");
    e.label("__rt_fiber_suspend_close_ok");
}

/// Constructs PHP's distinct Generator Error or FiberError after releasing a rejected yield value.
fn error(e: &mut Emitter) {
    e.label_global("__rt_coroutine_close_error");
    abi::emit_frame_prologue(e, 48);
    if e.target.arch == Arch::X86_64 { op(e, "", "mov rax, rdi", "release the consumed suspension argument through the native GC ABI"); }
    abi::emit_call_label(e, "__rt_decref_any");
    elephc_memoir::coroutine_storage::CURRENT_FIBER.emit_load(
        e, if e.target.arch == Arch::AArch64 { "x9" } else { "r10" },
    );
    op(e, "ldr x9, [x9]", "mov r10, QWORD PTR [r10]", "choose PHP's forced-close diagnostic from the current native class");
    load(e, "x10", "r11", "_generator_class_id");
    op(e, "cmp x9, x10", "cmp r10, r11", "Generator yield and Fiber suspend have distinct Error subclasses");
    op(e, "b.ne __rt_coroutine_close_fiber_error", "jne __rt_coroutine_close_fiber_error", "use FiberError for a suspended Fiber's forbidden switch");
    let cases = [("_spl_error_class_id", "_generator_msg_force_close", 53), ("_fiber_error_class_id", "_fiber_msg_force_close", 38)];
    for (index, (class, message, length)) in cases.into_iter().enumerate() {
        if index == 1 { e.label("__rt_coroutine_close_fiber_error"); }
        load(e, "x0", "rax", class); save(e, 0);
        abi::emit_symbol_address(e, abi::int_result_reg(e), message); save(e, 8);
        op(e, &format!("mov x0, #{length}"), &format!("mov eax, {length}"), "retain the exact static PHP diagnostic length"); save(e, 16);
        if index == 0 { abi::emit_jump(e, "__rt_coroutine_close_error_alloc"); }
    }
    e.label("__rt_coroutine_close_error_alloc");
    elephc_memoir::coroutine_storage::emit_compact_error(e);
    crate::codegen_support::sentinels::emit_throwable_creation_line_from_call_site(e, abi::int_result_reg(e));
    elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_publish(e, abi::int_result_reg(e));
    abi::emit_frame_restore(e, 48);
    abi::emit_jump(e, "__rt_throw_current");
}
