//! Purpose:
//! Restores locals and globals from boxed eval scope cells.
//!
//! Called from:
//! - The eval lowering facade and sibling eval support modules.
//!
//! Key details:
//! - Ownership retention and missing-entry fallbacks remain type-aware.
//! - Global reload publishes the replacement before releasing the prior owner.

use super::*;

/// Converts a scope Mixed cell back to the local's native storage type.
pub(super) fn store_mixed_scope_cell_to_local(
    ctx: &mut FunctionContext<'_>,
    local: &EvalSyncLocal,
    pending_throw: Option<usize>,
) -> Result<()> {
    let payload_ty = ctx.ref_cell_payload_type(local.slot)?.codegen_repr();
    if ctx.local_slot_ever_stores_ref_cell_pointer(local.slot) {
        if let Some(state) = ctx.ref_cell_state_offset(local.slot) {
            let attached = ctx.next_label("eval_local_reload_attached_ref_cell");
            let done = ctx.next_label("eval_local_reload_representation_done");
            let result = abi::int_result_reg(ctx.emitter);
            abi::emit_push_reg(ctx.emitter, result);
            abi::load_at_offset(ctx.emitter, result, state);
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cbnz {result}, {attached}")); // attached aliases retain their physical cell payload ABI
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!("test {result}, {result}")); // distinguish a raw widened local from an attached reference cell
                    ctx.emitter.instruction(&format!("jne {attached}"));        // attached aliases use their physical cell payload ABI
                }
            }
            abi::emit_pop_reg(ctx.emitter, result);
            store_mixed_scope_cell_to_logical_local(ctx, local, pending_throw)?;
            abi::emit_jump(ctx.emitter, &done);
            ctx.emitter.label(&attached);
            abi::emit_pop_reg(ctx.emitter, result);
            store_mixed_scope_cell_to_ref_cell(ctx, local, &payload_ty, pending_throw)?;
            ctx.emitter.label(&done);
            return Ok(());
        }
    }
    if ctx.local_slot_ever_stores_ref_cell_pointer(local.slot) {
        return store_mixed_scope_cell_to_ref_cell(ctx, local, &payload_ty, pending_throw);
    }
    store_mixed_scope_cell_to_logical_local(ctx, local, pending_throw)
}

/// Converts a scope Mixed cell back to the local's logical raw storage representation.
fn store_mixed_scope_cell_to_logical_local(
    ctx: &mut FunctionContext<'_>,
    local: &EvalSyncLocal,
    pending_throw: Option<usize>,
) -> Result<()> {
    let rejected = ctx.next_label("eval_local_reload_rejected");
    scope_reload_checks::guard_heap_replacement(ctx, &local.ty, &local.name, pending_throw, &rejected);
    match local.ty.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
            replace_owned_eval_local(ctx, local, pending_throw)?;
        }
        PhpType::Int => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            ctx.store_current_result_to_local(local.slot)?;
        }
        PhpType::TaggedScalar => {
            emit_nullable_int_reload(ctx);
            ctx.store_current_result_to_local(local.slot)?;
        }
        PhpType::Bool => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
            ctx.store_current_result_to_local(local.slot)?;
        }
        PhpType::Float => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            ctx.store_current_result_to_local(local.slot)?;
        }
        PhpType::Str => {
            let string = ctx.next_label("eval_reload_string_payload");
            let persist = ctx.next_label("eval_reload_persist_string");
            abi::emit_owned_mixed_string(ctx.emitter, &string, &persist);
            replace_owned_eval_local(ctx, local, pending_throw)?;
        }
        PhpType::Object(_) | PhpType::Array(_) | PhpType::AssocArray { .. } => {
            // Objects, arrays, and hashes are heap pointers boxed in the
            // scope cell; unbox and store the raw payload pointer.
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            let payload_reg = match ctx.emitter.target.arch {
                Arch::AArch64 => "x1",
                Arch::X86_64 => "rdi",
            };
            let result_reg = abi::int_result_reg(ctx.emitter);
            ctx.emitter
                .instruction(&format!("mov {}, {}", result_reg, payload_reg));  // move the unboxed heap pointer into the local-store result register
            abi::emit_incref_if_refcounted(ctx.emitter, &local.ty);
            replace_owned_eval_local(ctx, local, pending_throw)?;
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "eval scope reload for PHP type {:?}",
                other
            )))
        }
    }
    ctx.emitter.label(&rejected);
    Ok(())
}

/// Converts a scope Mixed cell back to an attached reference cell's physical payload ABI.
fn store_mixed_scope_cell_to_ref_cell(
    ctx: &mut FunctionContext<'_>,
    local: &EvalSyncLocal,
    payload_ty: &PhpType,
    pending_throw: Option<usize>,
) -> Result<()> {
    let rejected = ctx.next_label("eval_ref_cell_reload_rejected");
    // A canonical snapshot imports the wrapper itself. Eval has already published
    // assignments through that wrapper, so writing its projected bits back would corrupt C.
    let incoming = abi::int_result_reg(ctx.emitter);
    let snapshot = abi::secondary_scratch_reg(ctx.emitter);
    let converted = ctx.next_label("eval_ref_cell_reload_shared_wrapper");
    let offset = ctx.local_offset(local.slot)?;
    abi::emit_push_reg(ctx.emitter, incoming);
    abi::load_at_offset(ctx.emitter, incoming, offset);
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_canonical");
    abi::emit_load_temporary_stack_slot(ctx.emitter, snapshot, 0);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {incoming}, {snapshot}"));    // detect the exact shared wrapper imported into this eval scope
            ctx.emitter.instruction(&format!("b.eq {converted}"));              // its current child is already visible through the native alias
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {incoming}, {snapshot}"));    // detect the exact shared wrapper imported into this eval scope
            ctx.emitter.instruction(&format!("je {converted}"));                // its current child is already visible through the native alias
        }
    }
    abi::emit_pop_reg(ctx.emitter, incoming);
    if payload_ty.codegen_repr() == PhpType::Mixed {
        rebind_eval_ref_cell(ctx, local, pending_throw, &rejected)?;
    }
    scope_reload_checks::guard_heap_replacement(
        ctx,
        payload_ty,
        &local.name,
        pending_throw,
        &rejected,
    );
    match payload_ty.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
            replace_owned_eval_ref_cell(ctx, local, payload_ty, pending_throw)?;
        }
        PhpType::Int => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            ctx.store_current_result_to_ref_cell_local(local.slot, payload_ty)?;
        }
        PhpType::TaggedScalar => {
            emit_nullable_int_reload(ctx);
            ctx.store_current_result_to_ref_cell_local(local.slot, payload_ty)?;
        }
        PhpType::Bool => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
            ctx.store_current_result_to_ref_cell_local(local.slot, payload_ty)?;
        }
        PhpType::Float => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            ctx.store_current_result_to_ref_cell_local(local.slot, payload_ty)?;
        }
        PhpType::Str => {
            let string = ctx.next_label("eval_ref_reload_string_payload");
            let persist = ctx.next_label("eval_ref_reload_persist_string");
            abi::emit_owned_mixed_string(ctx.emitter, &string, &persist);
            replace_owned_eval_ref_cell(ctx, local, payload_ty, pending_throw)?;
        }
        PhpType::Object(_)
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Iterable
        | PhpType::Callable => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            let payload_reg = match ctx.emitter.target.arch {
                Arch::AArch64 => "x1",
                Arch::X86_64 => "rdi",
            };
            abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), payload_reg);
            abi::emit_incref_if_refcounted(ctx.emitter, payload_ty);
            replace_owned_eval_ref_cell(ctx, local, payload_ty, pending_throw)?;
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "eval reference-cell reload for PHP type {:?}",
                other
            )))
        }
    }
    abi::emit_jump(ctx.emitter, &rejected);
    ctx.emitter.label(&converted);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.label(&rejected);
    Ok(())
}

/// Branches to `ordinary` unless the Mixed cell in `value` is a persistent PHP reference wrapper.
pub(super) fn branch_unless_reference_wrapper(
    ctx: &mut FunctionContext<'_>, value: &str, ordinary: &str,
) {
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    for (offset, expected) in [(0, 7), (16, 1)] {
        abi::emit_load_from_address(ctx.emitter, scratch, value, offset);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {scratch}, #{expected}")); // only a persistent reference wrapper carries this word
                ctx.emitter.instruction(&format!("b.ne {ordinary}"));           // ordinary values are not references
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {scratch}, {expected}")); // only a persistent reference wrapper carries this word
                ctx.emitter.instruction(&format!("jne {ordinary}"));            // ordinary values are not references
            }
        }
    }
}

/// Writes the boxed result through a global that eval() made a reference, then jumps to `done`.
/// Falls through with the result untouched when the symbol holds an ordinary value.
pub(crate) fn emit_store_through_global_reference(
    ctx: &mut FunctionContext<'_>, symbol: &str, done: &str,
) {
    let ordinary = ctx.next_label("global_store_no_reference");
    let result = abi::int_result_reg(ctx.emitter);
    let cell = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, cell, symbol, 0);
    abi::emit_branch_if_zero_wide(ctx.emitter, cell, &ordinary);
    branch_unless_reference_wrapper(ctx, cell, &ordinary);
    // -- convert the value as every typed property sharing the reference declares --
    let target = ctx.emitter.target;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 1), result);
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 0), symbol);
    let strict = i64::from(ctx.strict_store);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), strict);
    abi::emit_call_label(ctx.emitter, "__rt_reference_eval_write");
    abi::emit_load_symbol_to_reg(ctx.emitter, cell, symbol, 0);
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_from_address(ctx.emitter, scratch, cell, 8);
    abi::emit_store_to_address(ctx.emitter, result, cell, 8);
    abi::emit_reg_move(ctx.emitter, result, scratch);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_jump(ctx.emitter, done);
    ctx.emitter.label(&ordinary);
}

/// Points a variable's cell at the reference eval() bound it to, as `$a = &$b` does, when the
/// incoming scope value is another PHP reference wrapper. Falls through for ordinary values.
fn rebind_eval_ref_cell(
    ctx: &mut FunctionContext<'_>,
    local: &EvalSyncLocal,
    pending_throw: Option<usize>,
    done: &str,
) -> Result<()> {
    let ordinary = ctx.next_label("eval_ref_cell_reload_value");
    let incoming = abi::int_result_reg(ctx.emitter);
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    branch_unless_reference_wrapper(ctx, incoming, &ordinary);
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    let offset = ctx.local_offset(local.slot)?;
    let cell = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, cell, offset);
    abi::emit_load_from_address(ctx.emitter, scratch, cell, 0);
    abi::emit_store_to_address(ctx.emitter, incoming, cell, 0);
    abi::emit_reg_move(ctx.emitter, incoming, scratch);
    retire_eval_replacement_owner(ctx.emitter, &PhpType::Mixed, pending_throw);
    abi::emit_jump(ctx.emitter, done);
    ctx.emitter.label(&ordinary);
    Ok(())
}

/// Preserves null and applies the integer reload policy before storing a nullable scalar.
/// Foreign heap tags must never enter the two-word nullable-integer representation.
fn emit_nullable_int_reload(ctx: &mut FunctionContext<'_>) {
    let null = ctx.next_label("eval_reload_nullable_int_null");
    let done = ctx.next_label("eval_reload_nullable_int_done");
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {result}, #8"));              // distinguish null from values that require integer conversion
            ctx.emitter.instruction(&format!("b.eq {null}"));                   // preserve a nullable integer's null arm
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {result}, 8"));               // distinguish null from values that require integer conversion
            ctx.emitter.instruction(&format!("je {null}"));                     // preserve a nullable integer's null arm
        }
    }
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
    crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&null);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    crate::codegen::sentinels::emit_tagged_scalar_null(ctx.emitter);
    ctx.emitter.label(&done);
}

/// Converts a scope Mixed cell back to a program-global storage symbol.
pub(super) fn store_mixed_scope_cell_to_global(
    ctx: &mut FunctionContext<'_>,
    global: &EvalSyncGlobal,
    pending_throw: Option<usize>,
) -> Result<()> {
    let symbol = ir_global_symbol(&global.name);
    let ty = global.ty.codegen_repr();
    ctx.data.add_comm(symbol.clone(), ty.stack_size().max(8));
    let rejected = ctx.next_label("eval_global_reload_rejected");
    // A boxed superglobal still only holds an array, as its hash-typed form does.
    let guarded = if ctx.module.web && crate::superglobals::is_boxed_superglobal(&global.name) {
        crate::superglobals::superglobal_type()
    } else {
        ty.clone()
    };
    scope_reload_checks::guard_heap_replacement(ctx, &guarded, &global.name, pending_throw, &rejected);
    match &ty {
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
            replace_owned_eval_global(ctx.emitter, &symbol, &ty, pending_throw);
        }
        PhpType::Int => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            abi::emit_store_result_to_symbol(ctx.emitter, &symbol, &PhpType::Int, false);
        }
        PhpType::Bool => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
            abi::emit_store_result_to_symbol(ctx.emitter, &symbol, &PhpType::Bool, false);
        }
        PhpType::Float => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            abi::emit_store_result_to_symbol(ctx.emitter, &symbol, &PhpType::Float, false);
        }
        PhpType::Str => {
            let string = ctx.next_label("eval_reload_global_string_payload");
            let persist = ctx.next_label("eval_reload_global_persist_string");
            abi::emit_owned_mixed_string(ctx.emitter, &string, &persist);
            replace_owned_eval_global(ctx.emitter, &symbol, &ty, pending_throw);
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } => {
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            let payload_reg = match ctx.emitter.target.arch {
                Arch::AArch64 => "x1",
                Arch::X86_64 => "rdi",
            };
            let result_reg = abi::int_result_reg(ctx.emitter);
            ctx.emitter
                .instruction(&format!("mov {}, {}", result_reg, payload_reg));  // move the unboxed array payload into the ABI result register
            abi::emit_incref_if_refcounted(ctx.emitter, &ty);
            replace_owned_eval_global(ctx.emitter, &symbol, &ty, pending_throw);
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "eval global reload for PHP type {:?}",
                other
            )))
        }
    }
    ctx.emitter.label(&rejected);
    Ok(())
}

/// Publishes an acquired global owner before retiring its old payload, including identical pointers.
fn replace_owned_eval_global(
    emitter: &mut crate::codegen_support::emit::Emitter,
    symbol: &str,
    ty: &PhpType,
    pending_throw: Option<usize>,
) {
    emitter.comment("publish eval global replacement before retiring the previous owner");
    abi::emit_push_result_value(emitter, ty);
    abi::emit_load_symbol_to_result(emitter, symbol, ty);
    abi::emit_push_result_value(emitter, ty);
    if *ty == PhpType::Str {
        let (ptr, len) = abi::string_result_regs(emitter);
        abi::emit_load_temporary_stack_slot(emitter, ptr, 16);
        abi::emit_load_temporary_stack_slot(emitter, len, 24);
    } else {
        abi::emit_load_temporary_stack_slot(emitter, abi::int_result_reg(emitter), 16);
    }
    abi::emit_store_result_to_symbol(emitter, symbol, ty, false);
    // Only the retired pointer is needed for release, including a string's first saved word.
    abi::emit_load_temporary_stack_slot(emitter, abi::int_result_reg(emitter), 0);
    abi::emit_release_temporary_stack(emitter, 32);
    retire_eval_replacement_owner(emitter, ty, pending_throw);
    emitter.comment("eval global replacement owns its native payload");
}

/// Publishes an acquired replacement before releasing the old raw or reference-cell payload.
fn replace_owned_eval_local(
    ctx: &mut FunctionContext<'_>,
    local: &EvalSyncLocal,
    pending_throw: Option<usize>,
) -> Result<()> {
    let ty = local.ty.codegen_repr();
    ctx.emitter.comment("publish eval local replacement before retiring the previous owner");
    abi::emit_push_result_value(ctx.emitter, &ty);
    ctx.load_local_to_result(local.slot)?;
    abi::emit_push_result_value(ctx.emitter, &ty);
    load_saved_eval_local_result(ctx, &ty, 16);
    ctx.store_current_result_to_local(local.slot)?;
    load_saved_eval_local_result(ctx, &ty, 0);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    if ty == PhpType::Str {
        let (ptr, _) = abi::string_result_regs(ctx.emitter);
        abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), ptr);
    }
    retire_eval_replacement_owner(ctx.emitter, &ty, pending_throw);
    ctx.emitter.comment("eval local replacement owns its native payload");
    Ok(())
}

/// Publishes an acquired replacement through an attached cell before retiring its old payload.
fn replace_owned_eval_ref_cell(
    ctx: &mut FunctionContext<'_>,
    local: &EvalSyncLocal,
    payload_ty: &PhpType,
    pending_throw: Option<usize>,
) -> Result<()> {
    let ty = payload_ty.codegen_repr();
    ctx.emitter.comment("publish eval reference-cell replacement before retiring its previous payload");
    abi::emit_push_result_value(ctx.emitter, &ty);
    ctx.load_ref_cell_payload_to_result(local.slot, &ty)?;
    abi::emit_push_result_value(ctx.emitter, &ty);
    load_saved_eval_local_result(ctx, &ty, 16);
    ctx.store_current_result_to_ref_cell_local(local.slot, &ty)?;
    load_saved_eval_local_result(ctx, &ty, 0);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    if ty == PhpType::Str {
        let (ptr, _) = abi::string_result_regs(ctx.emitter);
        abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), ptr);
    }
    retire_eval_replacement_owner(ctx.emitter, &ty, pending_throw);
    ctx.emitter.comment("eval reference cell owns its converted payload");
    Ok(())
}

/// Retires one published replacement's old owner without interrupting guarded scope writeback.
pub(super) fn retire_eval_replacement_owner(
    emitter: &mut crate::codegen_support::emit::Emitter,
    ty: &PhpType,
    pending_throw: Option<usize>,
) {
    let entry = if *ty == PhpType::Str {
        Some("__rt_heap_free_safe")
    } else {
        abi::refcount_release_helper(ty)
    };
    let Some(entry) = entry else { return; };
    retire_eval_owner_with_entry(emitter, entry, pending_throw);
}

/// Retires a unary owner through the same exception boundary as ordinary scope replacements.
pub(super) fn retire_eval_owner_with_entry(
    emitter: &mut crate::codegen_support::emit::Emitter,
    entry: &str, pending_throw: Option<usize>,
) {
    if let Some(offset) = pending_throw {
        let payload = abi::int_arg_reg_name(emitter.target, 1);
        abi::emit_reg_move(emitter, payload, abi::int_result_reg(emitter));
        abi::emit_symbol_address(emitter, abi::int_arg_reg_name(emitter.target, 0), entry);
        abi::emit_temporary_stack_address(emitter, abi::int_arg_reg_name(emitter.target, 2), offset);
        abi::emit_call_label(emitter, "__rt_cleanup_invoke");
    } else {
        abi::emit_call_label(emitter, entry);
    }
}

/// Restores a heap pointer or string pair from a saved eval replacement operand.
fn load_saved_eval_local_result(ctx: &mut FunctionContext<'_>, ty: &PhpType, offset: usize) {
    if *ty == PhpType::Str {
        let (ptr, len) = abi::string_result_regs(ctx.emitter);
        abi::emit_load_temporary_stack_slot(ctx.emitter, ptr, offset);
        abi::emit_load_temporary_stack_slot(ctx.emitter, len, offset + 8);
    } else {
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), offset);
    }
}

/// Stores the local fallback used when eval unsets or removes a synchronized local.
pub(super) fn store_missing_scope_entry_to_local(
    ctx: &mut FunctionContext<'_>,
    local: &EvalSyncLocal,
    pending_throw: Option<usize>,
) -> Result<()> {
    scope_reload_checks::detach_missing_local(ctx, local, pending_throw)?;
    match local.ty.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => {
            ensure_eval_local_writeback_owns_value(ctx, local)?;
            ctx.release_local_before_refcounted_writeback(local.slot)?;
            let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_value_null");
            abi::emit_call_label(ctx.emitter, &symbol);
            replace_owned_eval_local(ctx, local, pending_throw)?;
        }
        PhpType::Int | PhpType::Bool => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            ctx.store_current_result_to_local(local.slot)?;
        }
        PhpType::TaggedScalar => {
            crate::codegen::sentinels::emit_tagged_scalar_null(ctx.emitter);
            ctx.store_current_result_to_local(local.slot)?;
        }
        PhpType::Float => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            abi::emit_int_result_to_float_result(ctx.emitter);
            ctx.store_current_result_to_local(local.slot)?;
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_load_int_immediate(ctx.emitter, ptr_reg, 0);
            abi::emit_load_int_immediate(ctx.emitter, len_reg, 0);
            replace_owned_eval_local(ctx, local, pending_throw)?;
        }
        PhpType::Object(_) | PhpType::Array(_) | PhpType::AssocArray { .. } => {
            // Heap-pointer locals fall back to the null pointer when eval
            // removed the entry, matching the object fallback.
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            replace_owned_eval_local(ctx, local, pending_throw)?;
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "eval scope missing reload for PHP type {:?}",
                other
            )))
        }
    }
    Ok(())
}

/// Rejects a reload whose destination has no owner for its stored Mixed value.
fn ensure_eval_local_writeback_owns_value(
    ctx: &FunctionContext<'_>,
    local: &EvalSyncLocal,
) -> Result<()> {
    if ctx.owns_eval_local_writeback_target(local.slot) {
        return Ok(());
    }
    Err(CodegenIrError::invalid_module(format!(
        "eval scope reload target ${} has no local owner",
        local.name
    )))
}



/// Stores the program-global fallback for a missing eval global entry.
pub(super) fn store_missing_scope_entry_to_global(
    ctx: &mut FunctionContext<'_>,
    global: &EvalSyncGlobal,
    pending_throw: Option<usize>,
) -> Result<()> {
    let symbol = ir_global_symbol(&global.name);
    let ty = global.ty.codegen_repr();
    ctx.data.add_comm(symbol.clone(), ty.stack_size().max(8));
    match &ty {
        PhpType::Mixed | PhpType::Union(_) => {
            let symbol_name = ctx.emitter.target.extern_symbol("__elephc_eval_value_null");
            abi::emit_call_label(ctx.emitter, &symbol_name);
            replace_owned_eval_global(ctx.emitter, &symbol, &ty, pending_throw);
        }
        PhpType::Int => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            abi::emit_store_result_to_symbol(ctx.emitter, &symbol, &PhpType::Int, false);
        }
        PhpType::Bool => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            abi::emit_store_result_to_symbol(ctx.emitter, &symbol, &PhpType::Bool, false);
        }
        PhpType::Float => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            abi::emit_int_result_to_float_result(ctx.emitter);
            abi::emit_store_result_to_symbol(ctx.emitter, &symbol, &PhpType::Float, false);
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_load_int_immediate(ctx.emitter, ptr_reg, 0);
            abi::emit_load_int_immediate(ctx.emitter, len_reg, 0);
            replace_owned_eval_global(ctx.emitter, &symbol, &ty, pending_throw);
        }
        PhpType::Array(_) | PhpType::AssocArray { .. } => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            replace_owned_eval_global(ctx.emitter, &symbol, &ty, pending_throw);
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "eval global missing reload for PHP type {:?}",
                other
            )))
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::replace_owned_eval_global;
    use crate::codegen_support::{emit::Emitter, platform::Target};
    use crate::types::PhpType;

    /// Guarded writeback routes every retired heap representation through the non-escaping boundary.
    #[test]
    fn eval_global_replacement_accumulates_cleanup_throws_on_all_targets() {
        let cases = [
            PhpType::Mixed, PhpType::Str, PhpType::Object("Exception".into()),
            PhpType::Array(Box::new(PhpType::Mixed)),
            PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed) },
        ];
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for ty in &cases {
                let mut emitter = Emitter::new(Target::parse(target).unwrap());
                replace_owned_eval_global(&mut emitter, "_eval_guarded_reload_global", ty, Some(88));
                let asm = emitter.output();
                let publication = asm.rfind("_eval_guarded_reload_global").unwrap();
                let cleanup = asm.find("__rt_cleanup_invoke").unwrap();
                assert!(publication < cleanup, "{target}: {ty}: {asm}");
                let pending: &[&str] = if target == "linux-x86_64" {
                    &["lea rdx, [rsp + 88]"]
                } else {
                    &["mov x2, sp", "add x2, x2, #88"]
                };
                for &instruction in pending {
                    assert!(asm.contains(instruction), "{target}: {asm}");
                    assert!(asm.find(instruction).unwrap() < cleanup, "{target}: {asm}");
                }
                assert!(!asm.contains("__rt_throw_current"), "{target}: {asm}");
            }
        }
    }

    /// Every supported target publishes global replacements before releasing the old typed owner.
    #[test]
    fn eval_global_replacement_retires_all_heap_storage_types_after_publication() {
        let cases = [
            (PhpType::Mixed, "__rt_decref_mixed"),
            (PhpType::Str, "__rt_heap_free_safe"),
            (PhpType::Array(Box::new(PhpType::Mixed)), "__rt_decref_array"),
            (PhpType::AssocArray { key: Box::new(PhpType::Str), value: Box::new(PhpType::Str) }, "__rt_decref_hash"),
        ];
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for (ty, release) in &cases {
                let mut emitter = Emitter::new(Target::parse(target).unwrap());
                replace_owned_eval_global(&mut emitter, "_eval_reload_test_global", ty, None);
                let asm = emitter.output();
                let publication = asm.rfind("_eval_reload_test_global").unwrap();
                let cleanup = asm.find(release).unwrap();
                assert!(publication < cleanup, "{target}: {ty}: {asm}");
                assert_eq!(asm.matches(release).count(), 1, "{target}: {ty}: {asm}");
                let restored = if target == "linux-x86_64" { "add rsp, 32" } else { "add sp, sp, #32" };
                assert!(asm.find(restored).unwrap() < cleanup, "{target}: cleanup must not strand temporary stack owners");
                assert!(!asm.contains("__rt_incref"), "{target}: the replacement already owns its payload");
            }
        }
    }
}
