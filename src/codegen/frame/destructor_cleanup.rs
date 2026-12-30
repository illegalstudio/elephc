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

/// One frame-owned storage entry selected by the compiler's ownership semantics.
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
    let owners = collect_owners(ctx);
    let steps = cleanup_steps(ctx, &owners);
    if steps.iter().all(|step| matches!(step,
        elephc_memoir::frame_owners::CleanupStep::Clear(_)
            | elephc_memoir::frame_owners::CleanupStep::Direct))
    {
        super::emit_instr_exit(ctx);
        for owner in &owners {
            let Owner::Local(slot, ty, offset) = owner else {
                unreachable!("only nonthrowing local owners use inline destructor cleanup");
            };
            super::emit_owned_local_cleanup(ctx, *slot, *offset, ty);
        }
        return;
    }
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
        abi::emit_unary_cleanup_preserving_exception(ctx.emitter, elephc_memoir::buffers::owned_bytes::SAFE_RELEASE_SYMBOL, ptr);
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
    let owners = collect_owners(ctx);
    let steps = cleanup_steps(ctx, &owners);
    emit_callback_body(ctx, &callback, &owners, &steps);
}

/// Lists every owner in the same order for ordinary return and abandoned-frame cleanup.
fn collect_owners(ctx: &FunctionContext<'_>) -> Vec<Owner> {
    let mut owners = super::ref_cell_owner_locals(ctx).into_iter()
        .map(|(_, _, ty, offset)| Owner::Reference(ty, offset)).collect::<Vec<_>>();
    owners.extend(super::function_cleanup_locals(ctx, None).into_iter()
        .map(|(_, slot, ty, offset)| Owner::Local(slot, ty, offset)));
    owners.extend(super::eval_scope_locals(ctx).into_iter().map(|(_, offset)| Owner::EvalScope(offset)));
    owners.extend(super::eval_context_locals(ctx).into_iter().map(|(_, offset)| Owner::EvalContext(offset)));
    owners
}

/// Emits the borrowed-frame walker independently of normal-return specialization.
fn emit_callback_body(
    ctx: &mut FunctionContext<'_>, callback: &str, owners: &[Owner],
    steps: &[elephc_memoir::frame_owners::CleanupStep],
) {
    ctx.emitter.label_global(callback);
    enter_borrowed_frame(ctx.emitter);
    super::emit_instr_exit(ctx);
    elephc_memoir::frame_owners::emit_cleanup_steps(ctx.emitter, callback, steps);
    leave_borrowed_frame(ctx.emitter);
    for (index, owner) in owners.iter().enumerate() {
        if matches!(steps[index], elephc_memoir::frame_owners::CleanupStep::Clear(_)) {
            continue;
        }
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

/// Proves private temporary writers once before choosing each owner's physical cleanup path.
fn cleanup_steps(
    ctx: &FunctionContext<'_>, owners: &[Owner],
) -> Vec<elephc_memoir::frame_owners::CleanupStep> {
    let candidates = owners.iter().filter_map(|owner| {
        let Owner::Local(slot, PhpType::Mixed, _) = owner else { return None; };
        (is_private_cleanup_temporary(&ctx.function.locals[slot.as_raw() as usize])
            && ctx.ref_cell_state(*slot).is_none()
            && !ctx.local_slot_ever_stores_ref_cell_pointer(*slot)).then_some(*slot)
    }).collect();
    let numeric = numeric_temporary_slots(ctx.function, candidates);
    owners.iter().map(|owner| cleanup_step(ctx, owner, &numeric)).collect()
}

/// Excludes externally writable PHP locals while admitting compiler-generated place temporaries.
fn is_private_cleanup_temporary(local: &crate::ir::LocalSlot) -> bool {
    matches!(local.kind, LocalKind::HiddenTemp | LocalKind::OwnedTemp | LocalKind::NamedArgTemp)
        || (local.kind == LocalKind::PhpLocal
            && local.name.as_deref().is_some_and(crate::names::is_generated_local_name))
}

/// Accepts only numeric temporary writers with no reference, iterator or escaping-slot access.
fn numeric_temporary_slots(
    function: &Function, mut candidates: std::collections::HashSet<LocalSlotId>,
) -> std::collections::HashSet<LocalSlotId> {
    if candidates.is_empty() { return candidates; }
    let escaping = crate::ir_passes::address_escaping_slots(function);
    candidates.retain(|slot| (slot.as_raw() as usize) >= function.params.len()
        && !escaping.contains(slot));
    let mut writers = std::collections::HashMap::<LocalSlotId, Vec<ValueId>>::new();
    for inst in &function.instructions {
        match inst.immediate {
            Some(Immediate::LocalSlot(slot)) if candidates.contains(&slot) => match inst.op {
                Op::StoreLocal if inst.operands.len() == 1 => {
                    writers.entry(slot).or_default().push(inst.operands[0]);
                }
                Op::LoadLocal | Op::ReleaseLocalSlot => {},
                _ => { candidates.remove(&slot); }
            },
            Some(Immediate::LocalSlotPair { first, second })
            | Some(Immediate::PropertyRefCell { first, second, .. }) => {
                candidates.remove(&first);
                candidates.remove(&second);
            }
            Some(Immediate::IterStart(metadata)) => {
                for slot in metadata.local_slots() { candidates.remove(&slot); }
            }
            _ => {},
        }
    }
    let mut numeric = crate::ir_passes::numeric_domain::NumericInputs::new(function);
    candidates.retain(|slot| writers.get(slot).is_some_and(|values|
        !values.is_empty() && numeric.prove(values)));
    candidates
}

/// Supplies only semantic owner proofs; Memoir owns the physical cleanup dispatch.
fn cleanup_step(
    ctx: &FunctionContext<'_>, owner: &Owner,
    numeric: &std::collections::HashSet<LocalSlotId>,
) -> elephc_memoir::frame_owners::CleanupStep {
    use elephc_memoir::frame_owners::CleanupStep;
    let Owner::Local(slot, ty, offset) = owner else { return CleanupStep::Protected; };
    if ctx.numeric_local_slots.contains(slot) {
        return if ctx.numeric_frame_only_slots.contains(slot) {
            CleanupStep::Clear(FrameOffset::new(*offset))
        } else { CleanupStep::Direct };
    }
    // Reference owners retire before mirrored locals, so never inspect a possibly stale cell here.
    if ctx.ref_cell_state(*slot).is_some() || ctx.local_slot_ever_stores_ref_cell_pointer(*slot) {
        return CleanupStep::Protected;
    }
    if numeric.contains(slot) { return CleanupStep::Direct; }
    match ty {
        PhpType::Str => CleanupStep::Direct,
        PhpType::Mixed => CleanupStep::ScalarMixed(FrameOffset::new(*offset)),
        _ => CleanupStep::Protected,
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
        PhpType::Str => elephc_memoir::buffers::owned_bytes::emit_release_safe_result(emitter),
        other => abi::emit_decref_if_refcounted(emitter, &other),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Builder, DataId, IrHeapKind, IrType, IterStartMetadata, Ownership, Terminator};

    /// Constructs numeric writers plus one independently selectable nonnumeric or hidden access.
    fn numeric_temporary_fixture(control: usize) -> (Function, LocalSlotId) {
        let mut function = Function::new("numeric_cleanup".into(), IrType::Void, PhpType::Void);
        let mixed = IrType::Heap(IrHeapKind::Mixed);
        let slot = function.add_local(None, mixed, PhpType::Mixed, LocalKind::OwnedTemp);
        let state = function.add_local(None, IrType::I64, PhpType::Int, LocalKind::IteratorState);
        let mut builder = Builder::new(&mut function);
        let block = builder.create_named_block("entry", Vec::new());
        builder.set_entry(block);
        builder.position_at_end(block);
        let one = builder.emit_const_i64(1);
        let boxed = builder.emit(Op::MixedBox, vec![one], None, mixed, PhpType::Mixed,
            Ownership::Owned).unwrap();
        builder.emit_store_local(slot, boxed);
        match control {
            1 => {
                let unknown = builder.emit(Op::LoadGlobal, Vec::new(),
                    Some(Immediate::GlobalName(DataId::from_raw(0))), mixed, PhpType::Mixed,
                    Ownership::Borrowed).unwrap();
                builder.emit_store_local(slot, unknown);
            }
            2 => {
                builder.emit(Op::LoadLocalRefCellPtr, Vec::new(), Some(Immediate::LocalSlot(slot)),
                    IrType::I64, PhpType::Pointer(None), Ownership::NonHeap);
            }
            3 => {
                builder.emit(Op::IterStart, vec![boxed],
                    Some(Immediate::IterStart(IterStartMetadata::new(state, false, Some(slot), None))),
                    IrType::Void, PhpType::Void, Ownership::NonHeap);
            }
            4 => {
                let fraction = builder.emit_const_f64(1.5);
                let boxed = builder.emit(Op::MixedBox, vec![fraction], None, mixed, PhpType::Mixed,
                    Ownership::Owned).unwrap();
                builder.emit_store_local(slot, boxed);
            }
            _ => {},
        }
        builder.terminate(Terminator::Return { value: None });
        if control == 5 {
            function.params.push(crate::ir::FunctionParam {
                name: "input".into(), ir_type: mixed, php_type: PhpType::Mixed,
                by_ref: false, variadic: false,
            });
        }
        (function, slot)
    }

    /// A later nonnumeric writer, reference pointer or iterator owner defeats the numeric proof.
    #[test]
    fn numeric_cleanup_temporaries_reject_hidden_writers_and_aliases() {
        for control in 0..6 {
            let (function, slot) = numeric_temporary_fixture(control);
            let numeric = numeric_temporary_slots(&function, std::collections::HashSet::from([slot]));
            assert_eq!(numeric.contains(&slot), matches!(control, 0 | 4), "control {control}");
        }
    }

    /// Generated PHP place slots are private, but user spellings and alias roles are not.
    #[test]
    fn numeric_cleanup_temporaries_require_private_local_identity() {
        let (mut function, slot) = numeric_temporary_fixture(0);
        let local = &mut function.locals[slot.as_raw() as usize];
        for kind in [LocalKind::HiddenTemp, LocalKind::OwnedTemp, LocalKind::NamedArgTemp] {
            local.kind = kind;
            assert!(is_private_cleanup_temporary(local));
        }
        local.kind = LocalKind::PhpLocal;
        for name in [None, Some("counter".into()), Some("__eir_place0".into())] {
            local.name = name;
            assert!(!is_private_cleanup_temporary(local));
        }
        local.name = Some(crate::names::synthetic_place_local_name(0));
        assert!(is_private_cleanup_temporary(local));
        for kind in [LocalKind::GlobalAlias, LocalKind::StaticLocal, LocalKind::ClosureCapture] {
            local.kind = kind;
            assert!(!is_private_cleanup_temporary(local));
        }
    }
}
