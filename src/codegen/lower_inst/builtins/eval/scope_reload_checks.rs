//! Purpose:
//! Checks boxed eval replacements before writing through native heap reference cells.
//!
//! Called from:
//! - The eval local and global scope reload paths.
//!
//! Key details:
//! - Rejected values leave the original native storage intact.
//! - Guarded reload accumulates a TypeError and continues the remaining scope writeback.

use super::*;

/// Accepts only the physical payload tags and nominal or Traversable contracts.
pub(super) fn guard_heap_replacement(
    ctx: &mut FunctionContext<'_>, ty: &PhpType, name: &str,
    pending_throw: Option<usize>, rejected: &str,
) {
    let repr = ty.codegen_repr();
    let (tag, class): (i64, Option<&str>) = match &repr {
        PhpType::Object(class) => (6, Some(class.as_str())),
        PhpType::Array(_) => (4, None),
        PhpType::AssocArray { .. } => (5, None),
        PhpType::Callable => (10, None),
        PhpType::Iterable => (0, None),
        _ => return,
    };
    let invalid = ctx.next_label("eval_reload_invalid_heap_value");
    let accepted = ctx.next_label("eval_reload_checked_heap_value");
    let iterable_object = ctx.next_label("eval_reload_iterable_object");
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    if repr == PhpType::Iterable {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {result}, #4"));          // indexed arrays satisfy the physical iterable payload ABI
                ctx.emitter.instruction(&format!("b.eq {accepted}"));           // accept the unboxed array pointer
                ctx.emitter.instruction(&format!("cmp {result}, #5"));          // associative arrays share the raw iterable pointer ABI
                ctx.emitter.instruction(&format!("b.eq {accepted}"));           // accept the unboxed hash pointer
                ctx.emitter.instruction(&format!("cmp {result}, #6"));          // objects need a Traversable contract check
                ctx.emitter.instruction(&format!("b.eq {iterable_object}"));    // validate the concrete object before replacing the cell
                ctx.emitter.instruction(&format!("b {invalid}"));               // reject every scalar and callable tag
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {result}, 4"));           // indexed arrays satisfy the physical iterable payload ABI
                ctx.emitter.instruction(&format!("je {accepted}"));             // accept the unboxed array pointer
                ctx.emitter.instruction(&format!("cmp {result}, 5"));           // associative arrays share the raw iterable pointer ABI
                ctx.emitter.instruction(&format!("je {accepted}"));             // accept the unboxed hash pointer
                ctx.emitter.instruction(&format!("cmp {result}, 6"));           // objects need a Traversable contract check
                ctx.emitter.instruction(&format!("je {iterable_object}"));      // validate the concrete object before replacing the cell
                ctx.emitter.instruction(&format!("jmp {invalid}"));             // reject every scalar and callable tag
            }
        }
        ctx.emitter.label(&iterable_object);
        super::super::type_predicates::emit_runtime_object_iterable_check(
            ctx,
            &accepted,
            &invalid,
        );
    } else {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {result}, #{tag}"));      // require the declared native heap payload tag
                ctx.emitter.instruction(&format!("b.ne {invalid}"));            // reject an incompatible box before touching the destination
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {result}, {tag}"));       // require the declared native heap payload tag
                ctx.emitter.instruction(&format!("jne {invalid}"));             // reject an incompatible box before touching the destination
            }
        }
    }
    if let Some(class) = class.filter(|class| !class.is_empty() && !class.eq_ignore_ascii_case("object")) {
        let info = ctx.module.class_infos.iter().find(|(name, _)| name.eq_ignore_ascii_case(class))
            .map(|(_, info)| (info.class_id, 0))
            .or_else(|| ctx.module.interface_infos.iter().find(|(name, _)| name.eq_ignore_ascii_case(class))
                .map(|(_, info)| (info.interface_id, 1)));
        if let Some((id, kind)) = info {
            abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), 0);
            abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), id as i64);
            abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 2), kind);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_instanceof");
            abi::emit_branch_if_int_result_zero(ctx.emitter, &invalid);
        } else {
            abi::emit_jump(ctx.emitter, &invalid);
        }
    }
    abi::emit_jump(ctx.emitter, &accepted);
    ctx.emitter.label(&invalid);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    let expected = crate::types::diagnostic_names::php_type_name(ty);
    let message = format!("Unsupported assignment through native reference ${name}: value must be of type {expected}");
    if let Some(offset) = pending_throw {
        super::super::super::exceptions::emit_type_error_owner(ctx, &message);
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, offset + 16);
        let previous = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_reg_move(ctx.emitter, previous, result);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, 0);
        abi::emit_store_to_sp(ctx.emitter, result, offset + 16);
        abi::emit_reg_move(ctx.emitter, result, previous);
        abi::emit_release_temporary_stack(ctx.emitter, 16);
        scope_reload::retire_eval_replacement_owner(ctx.emitter, &PhpType::Object("Throwable".into()), Some(offset));
    } else {
        super::super::super::exceptions::emit_type_error(ctx, &message);
    }
    abi::emit_jump(ctx.emitter, rejected);
    ctx.emitter.label(&accepted);
    abi::emit_pop_reg(ctx.emitter, result);
}

/// Gives a name that eval() bound to another reference a cell of its own holding that wrapper.
/// Ordinary values stay in the detached slot, and other aliases of the former cell keep it.
fn attach_rebound_reference(
    ctx: &mut FunctionContext<'_>, local: &EvalSyncLocal, done: &str,
) -> Result<()> {
    // A slot that stays in a cell already received a new one, which the reload rebinds.
    if local.ty.codegen_repr() != PhpType::Mixed || stays_in_cell(ctx, local) { return Ok(()); }
    let owner = ctx.function.locals[local.slot.as_raw() as usize].ref_cell_owner;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, 0);
    scope_reload::branch_unless_reference_wrapper(ctx, result, done);
    // Promotion takes its own reference to the slot's value.
    let offset = ctx.local_offset(local.slot)?;
    abi::store_at_offset(ctx.emitter, result, offset);
    ctx.emit_conditional_promotion(local.slot, |ctx| {
        super::super::super::core_closures::promote_local_slot_for_ref_capture_unchecked(
            ctx, local.slot, owner, &PhpType::Mixed, false,
        )
    })
}

/// Detaches a removed PHP name before writing its raw missing-value fallback.
/// Other aliases keep their cell and payload, while this activation retires its own leases.
pub(super) fn detach_missing_local(
    ctx: &mut FunctionContext<'_>, local: &EvalSyncLocal, pending_throw: Option<usize>,
) -> Result<()> {
    let Some(state) = ctx.ref_cell_state_offset(local.slot) else { return Ok(()); };
    let offset = ctx.local_offset(local.slot)?;
    let result = abi::int_result_reg(ctx.emitter);
    let raw = ctx.next_label("eval_unset_raw_local");
    let owner = ctx.next_label("eval_unset_hidden_owner");
    abi::load_at_offset(ctx.emitter, result, state);
    abi::emit_store_zero_to_local_slot(ctx.emitter, state);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &raw);
    abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {result}, #1"));              // ordinary borrowed cells have no counted state-word lease
            ctx.emitter.instruction(&format!("b.ls {owner}"));                  // leave the shared cell's payload intact
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {result}, 1"));               // ordinary borrowed cells have no counted state-word lease
            ctx.emitter.instruction(&format!("jbe {owner}"));                   // leave the shared cell's payload intact
        }
    }
    scope_reload::retire_eval_owner_with_entry(ctx.emitter, "__rt_decref_any", pending_throw);
    abi::emit_jump(ctx.emitter, &owner);
    ctx.emitter.label(&raw);
    abi::load_at_offset(ctx.emitter, result, offset);
    abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    scope_reload::retire_eval_replacement_owner(ctx.emitter, &local.ty, pending_throw);
    ctx.emitter.label(&owner);
    if local.ty.stack_size() > 8 {
        abi::emit_store_zero_to_local_slot(ctx.emitter, offset - 8);
    }
    if let Some(owner) = ctx.function.locals[local.slot.as_raw() as usize].ref_cell_owner {
        let offset = ctx.local_offset(owner)?;
        abi::load_at_offset(ctx.emitter, result, offset);
        abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
        scope_reload::retire_eval_owner_with_entry(ctx.emitter, "__rt_reference_cell_release", pending_throw);
    }
    renew_promoted_cell(ctx, local)
}

/// Gives a detached local whose storage is always read through a cell a new, empty one.
///
/// Such a slot has no raw representation: leaving it zeroed would make every later read and the
/// following reload dereference a null cell pointer.
fn renew_promoted_cell(ctx: &mut FunctionContext<'_>, local: &EvalSyncLocal) -> Result<()> {
    if !stays_in_cell(ctx, local) { return Ok(()); }
    let owner = ctx.function.locals[local.slot.as_raw() as usize].ref_cell_owner;
    let offset = ctx.local_offset(local.slot)?;
    abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    super::super::super::core_closures::promote_local_slot_for_ref_capture_unchecked(
        ctx, local.slot, owner, &PhpType::Mixed, false,
    )
}

/// Returns whether generated code reads this boxed local through a reference cell on every path.
fn stays_in_cell(ctx: &FunctionContext<'_>, local: &EvalSyncLocal) -> bool {
    matches!(local.ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        && ctx.slot_is_always_ref_cell(local.slot)
}

/// A present value after unset belongs to the newly bound PHP name, not its former property cell.
pub(super) fn detach_rebound_local(
    ctx: &mut FunctionContext<'_>, local: &EvalSyncLocal, pending_throw: Option<usize>,
) -> Result<()> {
    if ctx.ref_cell_state_offset(local.slot).is_none() { return Ok(()); }
    let attached = ctx.next_label("eval_reload_still_attached");
    let flags = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, flags, 8);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("tst {flags}, #{EVAL_SCOPE_FLAG_NATIVE_DETACHED}")); // test the persistent native-name detachment marker
            ctx.emitter.instruction(&format!("b.eq {attached}"));               // preserve the original alias unless unset detached this name
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {flags}, {EVAL_SCOPE_FLAG_NATIVE_DETACHED}")); // test the persistent native-name detachment marker
            ctx.emitter.instruction(&format!("je {attached}"));                 // preserve the original alias unless unset detached this name
        }
    }
    detach_missing_local(ctx, local, pending_throw)?;
    attach_rebound_reference(ctx, local, &attached)?;
    ctx.emitter.label(&attached);
    Ok(())
}
