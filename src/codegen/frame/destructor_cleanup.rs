//! Purpose:
//! Releases every abandoned PHP-frame owner through protected, resumable cleanup steps.
//!
//! Called from:
//! - Native destructor return epilogues and PHP-frame exception activation callbacks.
//!
//! Key details:
//! - Each step borrows the original PHP frame and clears its owner slot before releasing it.
//! - Pending child exceptions replace or chain the active exception without skipping later owners.
//! - Raw reference-cell storage is freed after its payload cleanup, including when that cleanup throws,
//!   once no other alias (such as a by-reference result's lease) still owns the cell.
//! - Tracked Mixed references release their managed wrapper, preserving any other identity owners.

use super::*;
use elephc_memoir::FrameOffset;
use elephc_memoir::frame_owners::{
    emit_raw_ref_payload_callback, emit_release_borrowed_raw_ref_cell, emit_take_reference_owner,
};
pub(super) use elephc_memoir::frame_owners::{enter_borrowed_frame, leave_borrowed_frame};

/// One owner whose cleanup can execute PHP code while the abandoned frame remains readable.
enum Owner {
    Local(LocalSlotId, PhpType, usize),
    Reference(PhpType, usize),
    EvalScope(usize),
    EvalContext(usize),
}

/// Recognizes destructor bodies using the same case-insensitive method identity as PHP.
pub(in crate::codegen) fn is_destructor(function: &Function) -> bool {
    function.name.rsplit_once("::")
        .is_some_and(|(_, method)| method.eq_ignore_ascii_case("__destruct"))
}

/// Calls the complete cleanup walker on normal return and propagates throws after removing its activation.
///
/// `saved_return` is the result type preserved on the stack across the walker. Its owner was
/// already detached from the frame, so a throwing walker releases it before propagating.
pub(super) fn emit_call(ctx: &mut FunctionContext<'_>, saved_return: Option<&PhpType>) {
    let entry = ctx.epilogue_label.as_deref().unwrap().strip_suffix("_epilogue").unwrap();
    let callback = format!("{entry}__cdylib_exception_cleanup");
    let arm = ctx.emitter.target.arch == Arch::AArch64;
    ctx.emitter.instruction(if arm { "mov x0, x29" } else { "mov rdi, rbp" });  // borrow this PHP frame until all owned locals have been released
    abi::emit_call_label(ctx.emitter, &callback);
    let done = ctx.next_label("destructor_cleanup_complete");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
    if let Some(ty) = saved_return {
        emit_release_saved_return(ctx, ty);
    }
    super::emit_exception_activation_pop(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_throw_current");
    ctx.emitter.label(&done);
}

/// Releases the stack-saved result an abandoned destructor return no longer hands to its caller.
fn emit_release_saved_return(ctx: &mut FunctionContext<'_>, ty: &PhpType) {
    super::pop_return_value(ctx, ty);
    let result = abi::int_result_reg(ctx.emitter);
    if ctx.function.flags.by_ref_return {
        let payload = ctx.function.return_php_type.codegen_repr();
        abi::emit_release_local_ref_cell_preserving_exception(ctx.emitter, result, &payload);
    } else if *ty == PhpType::Str {
        let (ptr, _) = abi::string_result_regs(ctx.emitter);
        abi::emit_unary_cleanup_preserving_exception(ctx.emitter, "__rt_heap_free_safe", ptr);
    } else {
        abi::emit_decref_preserving_exception(ctx.emitter, ty);
    }
}

/// Clears the local whose value this return path moved into the result, so the walker skips it.
pub(super) fn emit_detach_returned_local(
    ctx: &mut FunctionContext<'_>, skip_return_slot: Option<LocalSlotId>, selection: Option<usize>,
) {
    let return_cells = super::ref_cell_owner_locals(ctx).into_iter().filter(|(_, slot, _, _)| {
        ctx.function.locals[slot.as_raw() as usize].kind == LocalKind::ReturnRefCell
    });
    let owners = return_cells.chain(super::function_cleanup_locals(ctx, None)).collect::<Vec<_>>();
    for (_, slot, _, offset) in owners {
        if skip_return_slot == Some(slot) {
            abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
        } else if let Some(selection) = selection {
            let done = ctx.next_label("destructor_return_detach_done");
            let result = abi::int_result_reg(ctx.emitter);
            let scratch = abi::secondary_scratch_reg(ctx.emitter);
            abi::load_at_offset(ctx.emitter, result, selection);
            abi::emit_load_int_immediate(ctx.emitter, scratch, i64::from(slot.as_raw()) + 1);
            ctx.emitter.instruction(&format!("cmp {result}, {scratch}"));       // compare this local with the path's transferred owner
            abi::emit_branch_if_not_equal_wide(ctx.emitter, &done);
            abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
            ctx.emitter.label(&done);
        }
    }
}

/// Emits the shared normal/exceptional cleanup walker and its individual protected owner steps.
pub(super) fn emit_callback(ctx: &mut FunctionContext<'_>, entry: &str) {
    let callback = format!("{entry}__cdylib_exception_cleanup");
    let mut owners = super::ref_cell_owner_locals(ctx).into_iter()
        .map(|(_, _, ty, offset)| Owner::Reference(ty, offset)).collect::<Vec<_>>();
    owners.extend(super::function_cleanup_locals(ctx, None).into_iter()
        .map(|(_, slot, ty, offset)| Owner::Local(slot, ty, offset)));
    owners.extend(super::eval_scope_locals(ctx).into_iter().map(|(_, offset)| Owner::EvalScope(offset)));
    owners.extend(super::eval_context_locals(ctx).into_iter().map(|(_, offset)| Owner::EvalContext(offset)));
    ctx.emitter.label_global(&callback);
    enter_borrowed_frame(ctx.emitter);
    super::emit_instr_exit(ctx);
    let arm = ctx.emitter.target.arch == Arch::AArch64;
    ctx.emitter.instruction(if arm { "str xzr, [sp]" } else { "mov QWORD PTR [rsp], 0" }); // accumulate child failures while continuing the cleanup walk
    for index in 0..owners.len() {
        let step = format!("{callback}_owner_{index}");
        abi::emit_symbol_address(ctx.emitter, if arm { "x0" } else { "rdi" }, &step);
        ctx.emitter.instruction(if arm { "mov x1, x29" } else { "mov rsi, rbp" }); // pass the still-readable original frame to this cleanup step
        ctx.emitter.instruction(if arm { "mov x2, sp" } else { "mov rdx, rsp" }); // retain pending status in this walker's own stack storage
        abi::emit_call_label(ctx.emitter, "__rt_cleanup_call");
    }
    ctx.emitter.instruction(if arm { "ldr x0, [sp]" } else { "mov rax, QWORD PTR [rsp]" }); // report whether any owner cleanup produced a throwable
    ctx.emitter.instruction(if arm { "lsl x0, x0, #1" } else { "shl eax, 1" }); // convert the cleanup flag to the shared pending status
    leave_borrowed_frame(ctx.emitter);
    for (index, owner) in owners.iter().enumerate() {
        let step = format!("{callback}_owner_{index}");
        ctx.emitter.label(&step);
        enter_borrowed_frame(ctx.emitter);
        match owner {
            Owner::Local(slot, ty, offset) => super::emit_owned_local_cleanup(ctx, *slot, *offset, ty),
            Owner::Reference(ty, offset) => emit_reference_cleanup(ctx, ty, *offset, &step),
            Owner::EvalScope(offset) => super::emit_eval_scope_cleanup(ctx, *offset),
            Owner::EvalContext(offset) => super::emit_eval_context_cleanup(ctx, *offset),
        }
        leave_borrowed_frame(ctx.emitter);
        if let Owner::Reference(ty, _) = owner {
            if ty.codegen_repr() != PhpType::Mixed {
                emit_reference_payload(ctx.emitter, ty, &format!("{step}_payload"));
            }
        }
    }
}

/// Releases a managed reference or frees raw storage after protected payload destruction.
fn emit_reference_cleanup(ctx: &mut FunctionContext<'_>, ty: &PhpType, offset: usize, step: &str) {
    let done = ctx.next_label("destructor_reference_cleanup_done");
    let result = abi::int_result_reg(ctx.emitter);
    emit_take_reference_owner(ctx.emitter, FrameOffset::new(offset), &done);
    if ty.codegen_repr() == PhpType::Mixed {
        abi::emit_release_local_ref_cell(ctx.emitter, result, ty);
        ctx.emitter.label(&done);
        return;
    }
    let payload_entry = (matches!(ty.codegen_repr(), PhpType::Str | PhpType::Callable)
        || ty.codegen_repr().is_refcounted()).then(|| format!("{step}_payload"));
    emit_release_borrowed_raw_ref_cell(ctx.emitter, payload_entry.as_deref(), &done);
    ctx.emitter.label(&done);
}

/// Releases one borrowed raw reference cell's payload using the authoritative target-aware value ABI.
fn emit_reference_payload(emitter: &mut Emitter, ty: &PhpType, symbol: &str) {
    emit_raw_ref_payload_callback(emitter, symbol, |emitter| match ty.codegen_repr() {
        PhpType::Str => abi::emit_call_label(emitter, "__rt_heap_free_safe"),
        other => abi::emit_decref_if_refcounted(emitter, &other),
    });
}
