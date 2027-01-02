//! Purpose:
//! Calls `__get` and `__isset` under PHP's recursion guard: an access to the property the method
//! already runs for reaches the property itself, which is not there.
//!
//! Called from:
//! - Every property read that falls back to a magic method.
//!
//! Key details:
//! - The guards live in `crate::codegen_support::runtime::objects::magic_guard`.
//! - A guarded access leaves PHP null in the method's own return representation, so the code after
//!   the call does not tell the two apart.

use crate::codegen_support::runtime::MagicGuardKind;

use super::super::MethodCallTarget;
use super::*;

/// Calls `target` with the receiver and the name already in the argument registers, or answers
/// null when it is running for both. A `report`ed miss raises PHP's undefined-property warning.
pub(super) fn emit_guarded_magic_call(
    ctx: &mut FunctionContext<'_>,
    target: &MethodCallTarget,
    kind: MagicGuardKind,
    report: Option<&Instruction>,
) -> Result<()> {
    let guarded = ctx.next_label("magic_call_guarded");
    let done = ctx.next_label("magic_call_done");
    emit_magic_call_or_branch(ctx, target, kind, &guarded)?;
    abi::emit_jump(ctx.emitter, &done);

    ctx.emitter.label(&guarded);
    emit_guarded_miss_report(ctx, report);
    emit_null_return(ctx, target);
    ctx.emitter.label(&done);
    Ok(())
}

/// Calls a `__get` like `emit_guarded_magic_call` and leaves its result as an owned Mixed cell.
pub(super) fn emit_boxed_magic_get(
    ctx: &mut FunctionContext<'_>,
    target: &MethodCallTarget,
    report: Option<&Instruction>,
) -> Result<()> {
    let guarded = ctx.next_label("magic_get_guarded");
    let done = ctx.next_label("magic_get_done");
    emit_magic_call_or_branch(ctx, target, MagicGuardKind::Get, &guarded)?;
    box_magic_result(ctx, target);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&guarded);
    emit_guarded_miss_report(ctx, report);
    emit_boxed_null(ctx);
    ctx.emitter.label(&done);
    Ok(())
}

/// Calls a `__get` like `emit_guarded_magic_call` and stores its result as the instruction's own.
pub(super) fn emit_stored_magic_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: &MethodCallTarget,
) -> Result<()> {
    let report = property_fetch_mode(inst).is_read().then_some(inst);
    if !matches!(inst.result_php_type.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        emit_guarded_magic_call(ctx, target, MagicGuardKind::Get, report)?;
        return store_method_call_result(ctx, inst, target);
    }
    // The method's own type may have no null, so the boxed one goes straight to the result.
    let guarded = ctx.next_label("magic_get_guarded");
    let done = ctx.next_label("magic_get_done");
    emit_magic_call_or_branch(ctx, target, MagicGuardKind::Get, &guarded)?;
    store_method_call_result(ctx, inst, target)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&guarded);
    emit_guarded_miss_report(ctx, report);
    emit_boxed_null(ctx);
    store_if_result(ctx, inst)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Raises PHP's undefined-property warning for the receiver and the name in the argument
/// registers when the access `report`s.
pub(super) fn emit_guarded_miss_report(ctx: &mut FunctionContext<'_>, report: Option<&Instruction>) {
    let Some(inst) = report else { return };
    let receiver = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_push_reg(ctx.emitter, receiver);
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    abi::emit_pop_reg(ctx.emitter, receiver);
    abi::emit_call_label(ctx.emitter, "__rt_magic_guard_undefined");
}

/// Raises the same warning for the receiver and the runtime name staged on the stack.
pub(super) fn emit_staged_miss_report(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    receiver_offset: usize,
    name_offset: usize,
) {
    if property_fetch_mode(inst).is_read() {
        super::runtime_magic_reads::emit_runtime_magic_accessor_args(ctx, receiver_offset, name_offset);
        emit_guarded_miss_report(ctx, Some(inst));
    }
}

/// Calls `target` with the receiver and the name already in the argument registers, or branches to
/// `guarded`, with both still there, when it is running for them.
pub(super) fn emit_magic_call_or_branch(
    ctx: &mut FunctionContext<'_>,
    target: &MethodCallTarget,
    kind: MagicGuardKind,
    guarded: &str,
) -> Result<()> {
    let platform = ctx.emitter.target;
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(platform, 3), kind as i64);
    abi::emit_call_label(ctx.emitter, "__rt_magic_guard_enter");
    let entered = crate::codegen_support::runtime::magic_guard_answer_reg(platform.arch);
    abi::emit_branch_if_zero_wide(ctx.emitter, entered, guarded);
    emit_resolved_method_call(ctx, target)?;
    abi::emit_call_label(ctx.emitter, "__rt_magic_guard_leave");
    Ok(())
}

/// Leaves PHP null where a call to `target` would leave its result.
fn emit_null_return(ctx: &mut FunctionContext<'_>, target: &MethodCallTarget) {
    let representation = target.return_ty.codegen_repr();
    let boxed = matches!(representation, PhpType::Mixed | PhpType::Union(_));
    let result = abi::int_result_reg(ctx.emitter);
    if target.by_ref_return {
        if boxed {
            emit_boxed_null(ctx);
        } else {
            abi::emit_load_int_immediate(ctx.emitter, result, 0);
        }
        abi::emit_push_reg(ctx.emitter, result);
        let tag = crate::codegen_support::runtime::reference_cells::payload_tag(&representation);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), tag);
        abi::emit_call_label(ctx.emitter, "__rt_reference_cell_new");
        let value = abi::symbol_scratch_reg(ctx.emitter);
        abi::emit_pop_reg(ctx.emitter, value);
        abi::emit_store_to_address(ctx.emitter, value, result, 0);
        return;
    }
    match representation {
        PhpType::Void | PhpType::Never => {}
        PhpType::Bool => abi::emit_load_int_immediate(ctx.emitter, result, 0),
        _ if boxed => {
            emit_boxed_null(ctx);
            abi::emit_php_return_status(ctx.emitter, true);
        }
        other => {
            super::super::arrays::emit_array_get_null_fallback(ctx, &other, false);
            abi::emit_php_return_status(ctx.emitter, false);
        }
    }
}
