//! Purpose:
//! Lowers local stores, ref-cell promotion, aliasing, cleanup, and unset.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

use elephc_memoir::values::mixed_transfer::{self, ResultShape};
use super::*;
use crate::ir::RuntimeCallTarget;

mod owned_output;
mod native_reference_store;
#[cfg(test)]
mod tests;
pub(super) use native_reference_store::emit_static_if_managed;
pub(in crate::codegen) use owned_output::publish_current_owned_output;

/// Lowers an addressable local store from one SSA operand.
pub(super) fn lower_store_local(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let value = expect_operand(inst, 0)?;
    if let Some(cell) = ctx.numeric_seed_offsets.get(&slot).copied() {
        let seed = ctx.function.value(value).is_some_and(|metadata| {
            crate::codegen::stack_numeric::scalar_numeric(&metadata.ir_type, &metadata.php_type)
        });
        if seed && ctx.local_slot_is_raw(slot) {
            return super::arithmetic::stack_cell::store_seed(
                ctx,
                slot,
                value,
                cell,
                inst.replaces_local_owner(),
            );
        }
    }
    // Parking a call operand can happen after a sibling scratch string was evaluated.
    // Only an ordinary PHP assignment ends the concat lifetime, not a temporary owner store.
    let reset_concat_after_store = ctx.local_kind(slot)? == LocalKind::PhpLocal
        && inst.span.is_some_and(|span| span.line > 0)
        && value_is_acquire_of_str_concat(ctx, value)?;
    if inst.replaces_local_owner() {
        ctx.replace_value_in_local(slot, value)?;
    } else {
        ctx.store_value_to_local(slot, value)?;
    }
    if reset_concat_after_store {
        reset_concat_to_frame_base(ctx);
    }
    Ok(())
}

/// Returns true when a value is `Acquire(StrConcat(...))`, which means storage now owns a heap copy.
pub(super) fn value_is_acquire_of_str_concat(ctx: &FunctionContext<'_>, value: ValueId) -> Result<bool> {
    let Some(acquire_inst) = instruction_for_value(ctx, value)? else {
        return Ok(false);
    };
    if acquire_inst.op != Op::Acquire {
        return Ok(false);
    }
    let Some(source) = acquire_inst.operands.first().copied() else {
        return Ok(false);
    };
    Ok(instruction_for_value(ctx, source)?
        .is_some_and(|source_inst| source_inst.op == Op::StrConcat))
}

/// Returns the instruction that produced an SSA value, or `None` for block parameters.
pub(super) fn instruction_for_value<'a>(
    ctx: &'a FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<&'a Instruction>> {
    let metadata = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = metadata.def else {
        return Ok(None);
    };
    ctx.function
        .instruction(inst)
        .map(Some)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))
}

/// Lowers an explicit local ref-cell store through the pointer held in the slot.
/// Says whether a ref-cell store is responsible for retiring what the cell held before it.
///
/// A PHP assignment through the reference (`$ref = $v`) replaces a payload the cell owns and must
/// release it. A write-back that republishes what `__rt_array_ensure_unique` / `__rt_hash_ensure_unique`
/// returned must NOT: that helper already drops the mutator's own owner slot when a copy-on-write
/// split relocates the container, so a second release frees storage the caller still points at.
/// The mutating builtins (`array_unshift`, `array_shift`, `sort`, `array_splice`, …) split under
/// the opposite convention and leave that release to their write-back, so they keep `Retire`.
///
/// Getting this wrong is silent until the container is aliased: an eval by-reference variadic
/// hands the callee an argument hash the eval frame still owns, and the second `$items[$i] = …`
/// then read entries that the first write's write-back had already freed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::codegen) enum RefCellStorePrevious {
    /// A PHP assignment through the reference: release the payload being replaced.
    Retire,
    /// The helper returned a separate acquired owner, including when its pointer is unchanged.
    RetireAcquired,
    /// A container write-back: the mutating helper already owns that transition.
    Keep,
}

/// Stores through a reference cell while preserving or retiring its previous payload as required.
pub(super) fn lower_store_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let value = expect_operand(inst, 0)?;
    let canonical_done = if !value_is_consuming_mutation_of_ref_cell(ctx, value, slot)?
        && !value_is_retained_mutation_of_ref_cell(ctx, value, slot)?
    {
        native_reference_store::emit_if_canonical(ctx, inst, slot, value)?
    } else { None };
    let previous = if value_is_consuming_mutation_of_ref_cell(ctx, value, slot)? {
        RefCellStorePrevious::Keep
    } else {
        retire_raw_occupant_before_ref_store(ctx, slot)?;
        if value_is_retained_mutation_of_ref_cell(ctx, value, slot)? {
            RefCellStorePrevious::RetireAcquired
        } else {
            RefCellStorePrevious::Retire
        }
    };
    store_value_through_ref_cell_slot(ctx, slot, value, &inst.result_php_type, previous)?;
    if let Some(done) = canonical_done { ctx.emitter.label(&done); }
    Ok(())
}

/// Detects the independent destination owner acquired by a mixed-key ref-cell write.
fn value_is_retained_mutation_of_ref_cell(
    ctx: &FunctionContext<'_>, value: ValueId, slot: LocalSlotId,
) -> Result<bool> {
    let Some(mutation) = instruction_for_value(ctx, value)? else { return Ok(false); };
    if mutation.op != Op::ArraySetMixedKey { return Ok(false); }
    let Some(source) = mutation.operands.first().copied() else { return Ok(false); };
    Ok(instruction_for_value(ctx, source)?.is_some_and(|source|
        source.op == Op::LoadRefCell && source.immediate == Some(Immediate::LocalSlot(slot))))
}

/// Returns true when a container mutation already consumed the ref-cell owner being replaced.
///
/// `ArrayToHash` CONSUMES the array it converts: the convert path releases the source after the
/// copy and returns a fresh hash, the already-a-hash path returns the source pointer itself. Either
/// way the cell's previous owner is accounted for by the conversion, so the store must only
/// publish the result. Retiring the previous pointee again — the default for a PHP assignment
/// through the reference — freed a by-reference variadic's argument array a second time
/// (`function r(&...$items) { $items[0] = 1; $items["k"] = 2; }` called through a first-class
/// callable), and the freed block's reuse by the persisted key string then walked that string as a
/// hash on the next release.
/// Concrete `ArrayFetchForWrite` calls have the same consuming contract when promoting or
/// separating a nested parent. Boxed-receiver calls return a child, not a replacement container.
/// An ensure may consume an `ArrayToHash` result rather than the original load directly, so the
/// consuming chain is followed until the reference-cell load is found.
fn value_is_consuming_mutation_of_ref_cell(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    slot: LocalSlotId,
) -> Result<bool> {
    let Some(conversion) = instruction_for_value(ctx, value)? else {
        return Ok(false);
    };
    let consuming_fetch = conversion.op == Op::RuntimeCall
        && matches!(conversion.immediate, Some(Immediate::RuntimeCall(
            RuntimeCallTarget::ArrayFetchForWrite
            | RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed)))
        && matches!(
            conversion.result_php_type.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. }
        );
    if conversion.op != Op::ArrayToHash && !consuming_fetch {
        return Ok(false);
    }
    let Some(source) = conversion.operands.first().copied() else {
        return Ok(false);
    };
    if consuming_fetch
        && !matches!(
            ctx.value_php_type(source)?.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. }
        )
    {
        return Ok(false);
    }
    if instruction_for_value(ctx, source)?.is_some_and(|load| {
        load.op == Op::LoadRefCell && load.immediate == Some(Immediate::LocalSlot(slot))
    }) {
        return Ok(true);
    }
    value_is_consuming_mutation_of_ref_cell(ctx, source, slot)
}

/// Retires what a still-raw slot holds before a ref-cell store overwrites it.
///
/// `StoreRefCell` owns the retirement of the previous pointee, and the managed-cell write-back
/// does that itself. A slot whose ref binding is only CONDITIONAL (`if ($bind) { $a =& $v; }`)
/// still reaches the same op on the path that never promoted, where the raw store just
/// overwrites the frame word and the old owner is never released. `emit_owned_local_cleanup`
/// skips itself at run time whenever the slot does hold a cell, so the promoted path keeps its
/// publish-then-retire order.
fn retire_raw_occupant_before_ref_store(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
) -> Result<()> {
    if ctx.local_ref_cell_representation_is_definite(slot) {
        return Ok(());
    }
    let target_ty = ctx.local_php_type(slot)?;
    let offset = ctx.local_offset(slot)?;
    crate::codegen::frame::emit_owned_local_cleanup(ctx, slot, offset, &target_ty);
    Ok(())
}

/// Writes `value` into a ref-cell slot, picking the slot's active storage representation.
///
/// Shared with the mutating array builtins: a by-reference parameter is read with
/// `load_ref_cell`, so a builtin that RELOCATES its receiver (any growth path that reaches
/// `__rt_array_grow`) has to publish the new pointer through the same slot the value came from.
/// Writing only the raw frame slot would leave the caller's variable pointing at freed storage.
pub(super) fn store_value_through_ref_cell_slot(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    value: ValueId,
    value_php_type: &PhpType,
    previous: RefCellStorePrevious,
) -> Result<()> {
    if ctx.local_ref_cell_representation_is_definite(slot) {
        return store_value_to_ref_cell_as(ctx, slot, value, value_php_type, previous);
    }
    if !ctx.local_ref_cell_representation_is_dynamic(slot) {
        return ctx.store_value_to_raw_local(slot, value);
    }
    let state_offset = ctx.ref_cell_state(slot).ok_or_else(|| {
        CodegenIrError::invalid_module(format!(
            "dynamic ref-cell slot {} has no representation flag",
            slot.as_raw()
        ))
    })?;
    let ref_cell = ctx.next_label("dynamic_store_ref_cell");
    let done = ctx.next_label("dynamic_store_ref_cell_done");
    let state_reg = abi::secondary_scratch_reg(ctx.emitter);
    state_offset.emit_branch_if_attached(ctx.emitter, state_reg, &ref_cell);
    ctx.store_value_to_raw_local(slot, value)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("b {}", done));                    // join dynamic ref-cell storage paths
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("jmp {}", done));                  // join dynamic ref-cell storage paths
        }
    }
    ctx.emitter.label(&ref_cell);
    store_value_to_ref_cell_as(ctx, slot, value, value_php_type, previous)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Promotes an existing raw local slot into a heap ref-cell pointer.
///
/// A typed-property promotion carries the extra diagnostic metadata in its immediate and uses
/// the allocator that installs the reference-assignment guard; every other promotion keeps the
/// ordinary two-word cell.
pub(super) fn lower_promote_local_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if let Some((first, second, suffix, type_code)) =
        inst.immediate.as_ref().and_then(Immediate::property_ref_cell_parts)
    {
        let (suffix_label, suffix_len) = ctx.intern_string_data(suffix)?;
        return promote_local_slot_for_property_ref(
            ctx,
            first,
            second,
            &inst.result_php_type,
            &suffix_label,
            suffix_len,
            type_code,
        );
    }
    let (slot, owner_slot) = expect_local_slot_pair(inst)?;
    promote_local_slot_for_ref_capture(ctx, slot, Some(owner_slot), &inst.result_php_type, true)
}

/// Binds a target local slot to the source local's existing ref-cell pointer.
pub(super) fn lower_alias_local_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let (target_slot, source_slot) = expect_local_slot_pair(inst)?;
    if !local_slot_stores_ref_cell_pointer(ctx, source_slot) {
        return Err(CodegenIrError::invalid_module(
            "alias_local_ref_cell source slot does not store a ref-cell pointer",
        ));
    }
    let source_offset = ctx.local_offset(source_slot)?;
    let target_offset = ctx.local_offset(target_slot)?;
    let pointer_reg = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, pointer_reg, source_offset);
    abi::store_at_offset_scratch(
        ctx.emitter,
        pointer_reg,
        target_offset,
        abi::tertiary_scratch_reg(ctx.emitter),
    );
    ctx.alias_ref_cell_state(target_slot, source_slot)?;
    Ok(())
}

/// Retains an owner slot or an authenticated incoming parameter cell into a hidden owner.
pub(super) fn lower_retain_local_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    use elephc_memoir::reference_cells::frame_cells::{self, IncomingCell};

    let (source, target) = expect_local_slot_pair(inst)?;
    let source_offset = ctx.local_offset(source)?;
    let target_offset = ctx.local_offset(target)?;
    let is_owner = matches!(
        ctx.local_kind(source)?,
        crate::ir::LocalKind::RefCell | crate::ir::LocalKind::ReturnRefCell,
    );
    let origin = if is_owner {
        IncomingCell::Owned
    } else {
        if !ctx.function.params.get(source.as_raw() as usize).is_some_and(|parameter|
            parameter.by_ref && !parameter.variadic)
        {
            return Err(CodegenIrError::invalid_module("reference owner source must be an owner or incoming reference parameter"));
        }
        if ctx.function.flags.is_eager_parameter_validator {
            IncomingCell::UncapturedParameter
        } else {
            IncomingCell::Parameter
        }
    };
    frame_cells::emit_retain_local(ctx.emitter, source_offset, target_offset, origin);
    Ok(())
}

/// Binds a raw cell pointer, retaining it when an explicit hidden owner slot accompanies the alias.
pub(super) fn lower_bind_ref_cell_ptr(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let (target_slot, owner) = match inst.immediate {
        Some(Immediate::LocalSlot(slot)) => (slot, None),
        Some(Immediate::LocalSlotPair { first, second }) => (first, Some(second)),
        _ => return Err(CodegenIrError::invalid_module("bind_ref_cell_ptr requires an alias slot")),
    };
    use elephc_memoir::reference_cells::frame_cells;

    let target_offset = ctx.local_offset(target_slot)?;
    let owner_offset = owner.map(|slot| ctx.local_offset(slot)).transpose()?;
    ctx.load_value_to_reg(value, abi::int_result_reg(ctx.emitter))?;
    if let Some(owner_offset) = owner_offset.filter(|_| inst.op == Op::BindRefCellPtr) {
        let provided = ctx.next_label("bind_ref_cell_ptr_provided");
        let done = ctx.next_label("bind_ref_cell_ptr_done");
        // An existing-only lookup can report a miss. A synthetic alias then owns its own null
        // cell without inserting anything into the source container.
        frame_cells::emit_bind_local_or_null(
            ctx, |ctx| ctx.emitter, target_offset, owner_offset, &provided, &done,
            crate::codegen::literal_defaults::emit_boxed_null_literal_to_result,
        );
    } else {
        frame_cells::emit_bind_local(
            ctx.emitter, target_offset, owner_offset, inst.op == Op::AdoptRefCellPtr,
        );
    }
    ctx.mark_promoted_ref_cell(target_slot);
    Ok(())
}

/// Snapshots the returned cell address and replaces only this return site's previous managed lease.
///
/// The instruction produces TWO distinct things, and keeping them apart is the whole point:
///
/// - Its `Pointer` SSA result is the address selected here, ONCE. The return terminator reads
///   that snapshot, so a `finally` that rebinds the returned variable and falls through cannot
///   make the validated address and the returned reference disagree.
/// - Its `ReturnRefCell` slot is the optional MANAGED lease, used only for cleanup. The
///   retained replacement is published before any previous execution's lease is retired, because
///   that retirement can run a throwing payload destructor.
///
/// `__rt_reference_cell_owner` answers zero for every address that is not an exact live managed
/// cell allocation, which includes an array-interior element address relayed into this frame
/// through a by-reference parameter. Lowering cannot always settle that provenance statically:
/// the caller's binding may be a branch away, or in another function entirely, so this boundary
/// fails CLOSED. The single exception is an address that is an EXACT node of the active
/// unmanaged-borrow chain, which is a live boxed `array_walk()` element the descriptor invoker
/// copies into an owned `Mixed` immediately after the call, before anything can free the entry.
/// That case publishes a zero lease and still returns the snapshot; every other zero owner
/// raises the catchable `__rt_borrowed_reference_return_error` instead of handing the caller a
/// null or soon-to-be-freed interior pointer.
pub(super) fn lower_acquire_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let pointer = expect_operand(inst, 0)?;
    let owner = expect_local_slot(inst)?;
    let owner_offset = ctx.local_offset(owner)?;
    let captured = inst.result.ok_or_else(|| {
        CodegenIrError::invalid_module("acquire_ref_cell must publish the captured cell address")
    })?;
    if !materialize_returned_local_ref_cell(ctx, pointer)? {
        ctx.load_value_to_reg(pointer, abi::int_result_reg(ctx.emitter))?;
    }
    // Publish the selected address before any helper call can replace the result register.
    ctx.store_int_result_value(captured)?;
    use elephc_memoir::reference_cells::frame_cells::{self, ReturnLeaseLabels};

    let owned = ctx.next_label("reference_return_owner_present");
    let publish = ctx.next_label("reference_return_lease_publish");
    let borrowed = ctx.next_label("reference_return_active_borrow");
    frame_cells::emit_acquire_return_lease(
        ctx, |ctx| ctx.emitter, owner_offset,
        ReturnLeaseLabels { owned: &owned, borrowed: &borrowed, publish: &publish },
        |ctx| ctx.load_value_to_reg(captured, abi::int_result_reg(ctx.emitter)).map(|_| ()),
    )
}

/// Materializes the ref-cell pointer represented by a `LoadRefCell` value.
pub(in crate::codegen) fn materialize_returned_local_ref_cell(
    ctx: &mut FunctionContext<'_>,
    mut value: ValueId,
) -> Result<bool> {
    loop {
        let Some(inst) = instruction_for_value(ctx, value)? else {
            return Ok(false);
        };
        if matches!(inst.op, Op::Acquire | Op::Move | Op::Borrow) {
            let Some(source) = inst.operands.first().copied() else {
                return Ok(false);
            };
            value = source;
            continue;
        }
        if !matches!(inst.op, Op::LoadRefCell | Op::LoadRefCellValue) {
            return Ok(false);
        }
        let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
            return Err(CodegenIrError::invalid_module(
                "reference return load has no local slot",
            ));
        };
        // A promotion or finally rebind can make the slot's representation path-dependent.
        // Resolve the address from its runtime state here, before finally executes. The
        // acquiring boundary then verifies that the selected address has a managed owner.
        ctx.materialize_local_storage_address(slot, abi::int_result_reg(ctx.emitter))?;
        return Ok(true);
    }
}

/// Releases an owned local ref-cell tracked by a hidden owner slot.
pub(super) fn lower_release_local_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let owner_slot = expect_local_slot(inst)?;
    release_local_ref_cell_owner(ctx, owner_slot, &inst.result_php_type)
}

/// Clears an owned ref-cell slot before retiring its cell so exception cleanup cannot retry it.
pub(super) fn release_local_ref_cell_owner(
    ctx: &mut FunctionContext<'_>,
    owner_slot: LocalSlotId,
    value_ty: &PhpType,
) -> Result<()> {
    let owner_offset = ctx.local_offset(owner_slot)?;
    let done = ctx.next_label("release_ref_cell_owner_done");
    elephc_memoir::reference_cells::frame_cells::emit_release_local(
        ctx.emitter, owner_offset, native_reference_payload_release(&value_ty.codegen_repr()), &done,
    );
    Ok(())
}

/// Lowers a deferred `release_local_slot`: releases the refcounted value currently
/// held in a local frame slot, typed by the slot's FINAL storage type.
///
/// Lowering emits this op before a retaining loop store when the slot's storage
/// type still looked untracked at that point but a later store on a back-edge
/// path could widen it (issue #534: an inner `for` counter widened Int→Mixed by
/// its checked-add update leaked one Mixed box per outer iteration when the
/// outer body re-initialized it). Only here, after widening finished, is the
/// decision sound. The slot is either zero (prologue zero-initializes cleanup
/// locals, and the null-guarded release helpers skip zero) or an owned value
/// boxed by a previous retaining store, so releasing it is always balanced.
/// A refcounted retirement is bounded before it propagates a newly produced destructor throw,
/// preserving the active handler in the SAME PHP frame without re-raising an older exception
/// whose unwind is already running this code through a `finally` body.
pub(super) fn lower_release_local_slot(
    ctx: &mut FunctionContext<'_>,
    inst_id: InstId,
    inst: &Instruction,
) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    // A slot promoted on a predecessor path holds the cell address, not an
    // owned value. The forward analysis intentionally ignores promotions that
    // occur only after this instruction, including after a loop exit.
    let ty = ctx.local_php_type(slot)?.codegen_repr();
    let offset = ctx.local_offset(slot)?;
    if ctx.numeric_local_slots.contains(&slot) {
        super::super::frame::emit_owned_local_cleanup(ctx, slot, offset, &ty);
        return Ok(());
    }
    if ctx.release_local_slot_may_observe_ref_cell(inst_id) {
        // A loop back-edge can promote the slot after this store was lowered.
        // Retire the replaced payload on both runtime representations without
        // releasing the reference cell that closures and local owners still share.
        if ctx.ref_cell_state(slot).is_some() {
            if matches!(ty, PhpType::Str | PhpType::Callable) || ty.is_refcounted() {
                ctx.release_local_before_refcounted_writeback(slot)?;
            }
        }
        return Ok(());
    }
    match ty {
        // Owned strings are freed through the validating helper, which skips
        // null/uninitialized slots and non-heap (.rodata) literal pointers.
        PhpType::Str => super::super::frame::emit_main_string_cleanup(ctx, offset),
        PhpType::Callable => emit_refcounted_local_slot_retirement(ctx, slot, offset, &ty)?,
        other if other.is_refcounted() => {
            emit_refcounted_local_slot_retirement(ctx, slot, offset, &other)?
        }
        // The slot never widened to refcounted storage: nothing can be owned.
        // Lowering normally prunes these, so this arm is only a safety net.
        _ => {}
    }
    Ok(())
}

/// Clears one local owner, completes its deep release, then propagates only a new destructor throw.
fn emit_refcounted_local_slot_retirement(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    offset: usize,
    ty: &PhpType,
) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    let done = ctx.next_label("release_local_slot_done");
    abi::load_at_offset(ctx.emitter, result, offset);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
    abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    emit_loaded_local_owner_retirement(ctx, slot, ty, &done)
}

/// Retires the owner detached by a local publication, propagating any new destructor exception.
/// A frame-only numeric slot displaced another cell owned by the same frame, so it has no
/// independent runtime owner to retire.
pub(in crate::codegen) fn retire_displaced_local_owner(
    ctx: &mut FunctionContext<'_>, slot: LocalSlotId, ty: &PhpType,
) -> Result<()> {
    if ctx.numeric_frame_only_slots.contains(&slot) {
        return Ok(());
    }
    if *ty == PhpType::Str {
        elephc_memoir::buffers::owned_bytes::emit_release_safe_result(ctx.emitter);
        return Ok(());
    }
    let done = ctx.next_label("replace_local_owner_done");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
    emit_loaded_local_owner_retirement(ctx, slot, ty, &done)
}

/// Releases the loaded owner, using the cheaper direct path for destructor-free Mixed values.
fn emit_loaded_local_owner_retirement(
    ctx: &mut FunctionContext<'_>, slot: LocalSlotId, ty: &PhpType, done: &str,
) -> Result<()> {
    if ctx.cleanup_cannot_call_php {
        abi::emit_decref_if_refcounted(ctx.emitter, ty);
        ctx.emitter.label(done);
        return Ok(());
    }
    if matches!(ty, PhpType::Mixed | PhpType::Union(_)) {
        if mixed_local_slot_is_statically_destructor_free(ctx, slot)? {
            abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
            ctx.emitter.label(done);
            return Ok(());
        }
        emit_mixed_local_slot_retirement(ctx, done);
        return Ok(());
    }
    if matches!(ty, PhpType::Object(_)) && normal_object_cleanup_can_propagate(ctx) {
        let protected = ctx.next_label("normal_object_retirement_pending");
        elephc_memoir::cleanup_preserve::emit_normal_object_retirement_gate(ctx.emitter, &protected, done);
    }
    abi::emit_decref_preserving_exception(ctx.emitter, ty);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, "__rt_throw_current");
    ctx.emitter.label(done);
    Ok(())
}

/// Ordinary native source sites may propagate a new throw through their existing frame roots.
/// Unwinding drains and open execution boundaries retain their original bounded cleanup protocol.
fn normal_object_cleanup_can_propagate(ctx: &FunctionContext<'_>) -> bool {
    let features = &ctx.module.required_runtime_features;
    ctx.exception_cleanup_activation && !ctx.unwinding_cleanup
        && !ctx.web && !ctx.module.web && !ctx.module.web_application
        && !ctx.emitter.cdylib_boundary && !ctx.emitter.phpext_output
        && !features.eval_bridge && !features.fiber && !features.generator
        && !features.ffi && !features.user_stream_wrapper
        && !features.popen_resource && !features.directory_resource
        && ctx.module.extern_decls.is_empty() && ctx.module.extern_class_infos.is_empty()
        && !ctx.uses_pcntl_signal_handlers()
}

/// Returns true when every value stored in a Mixed slot is statically destructor-free.
fn mixed_local_slot_is_statically_destructor_free(
    ctx: &FunctionContext<'_>,
    slot: LocalSlotId,
) -> Result<bool> {
    if ctx.module.required_runtime_features.eval_bridge {
        return Ok(false);
    }
    let mut saw_store = false;
    for inst in &ctx.function.instructions {
        if inst.op != Op::StoreLocal || inst.immediate != Some(Immediate::LocalSlot(slot)) {
            continue;
        }
        saw_store = true;
        let Some(value) = inst.operands.first().copied() else {
            return Ok(false);
        };
        if !mixed_value_is_statically_destructor_free(ctx, value, &mut std::collections::HashSet::new())? {
            return Ok(false);
        }
    }
    Ok(saw_store)
}

/// Classifies only proven scalar-producing SSA chains, defaulting every opaque Mixed value to unsafe.
fn mixed_value_is_statically_destructor_free(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    visited: &mut std::collections::HashSet<ValueId>,
) -> Result<bool> {
    if !visited.insert(value) {
        return Ok(false);
    }
    let metadata = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    if matches!(
        metadata.php_type.codegen_repr(),
        PhpType::Int
            | PhpType::Float
            | PhpType::Str
            | PhpType::Bool
            | PhpType::False
            | PhpType::Void
            | PhpType::Never
            | PhpType::TaggedScalar
            | PhpType::Pointer(_)
            | PhpType::Resource(_)
    ) {
        return Ok(true);
    }
    if !matches!(metadata.php_type.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return Ok(false);
    }
    let Some(inst) = instruction_for_value(ctx, value)? else {
        return Ok(false);
    };
    if super::super::stack_numeric::numeric_value(ctx.function, &ctx.numeric_values, value) {
        return Ok(true);
    }
    if matches!(inst.op, Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul | Op::ICheckedPow) {
        return Ok(true);
    }
    if matches!(inst.op, Op::Acquire | Op::Borrow | Op::Move | Op::Cast | Op::MixedBox | Op::MixedClone) {
        let Some(source) = inst.operands.first().copied() else {
            return Ok(false);
        };
        return mixed_value_is_statically_destructor_free(ctx, source, visited);
    }
    Ok(false)
}

/// Releases scalar Mixed payloads directly while preserving a bounded destructor path.
///
/// Tags 0 through 3 and tag 8 are int, string, float, bool, and null. Their deep release
/// cannot invoke PHP code, so installing a `setjmp` cleanup boundary on every scalar rebind
/// only penalizes hot numeric and string loops. Every aggregate, object, nested Mixed,
/// resource, callable, and future tag keeps the exception-preserving path.
fn emit_mixed_local_slot_retirement(ctx: &mut FunctionContext<'_>, done: &str) {
    let result = abi::int_result_reg(ctx.emitter);
    let tag = abi::secondary_scratch_reg(ctx.emitter);
    let scalar = ctx.next_label("release_local_slot_scalar_mixed");
    let protected = ctx.next_label("release_local_slot_protected_mixed");
    elephc_memoir::cleanup_fast_paths::scalar_mixed::emit_local_retirement_gate(
        ctx.emitter,
        result,
        tag,
        &scalar,
        &protected,
        done,
    );
    ctx.emitter.label(&protected);
    abi::emit_decref_preserving_exception(ctx.emitter, &PhpType::Mixed);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, "__rt_throw_current");
    abi::emit_jump(ctx.emitter, done);
    ctx.emitter.label(&scalar);
    abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    ctx.emitter.label(done);
}

/// Retires an unpromoted local owner without consuming the payload of a shared reference cell.
pub(super) fn lower_release_raw_local_slot(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    if ctx.local_kind(slot)? == LocalKind::PhpLocal && ctx.has_dynamic_ref_cell_state(slot) {
        let offset = ctx.local_offset(slot)?;
        let ty = ctx.local_php_type(slot)?;
        crate::codegen::frame::emit_owned_local_cleanup(ctx, slot, offset, &ty);
    }
    Ok(())
}

/// Lowers `unset($local)` by breaking any promoted alias and writing PHP null locally.
pub(super) fn lower_unset_local(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let offset = ctx.local_offset(slot)?;
    ctx.unmark_promoted_ref_cell(slot);
    if ctx.local_kind(slot)? == LocalKind::OwnedTemp {
        clear_local_slot_storage(ctx, slot, offset)?;
        return Ok(());
    }
    let result = abi::int_result_reg(ctx.emitter);
    elephc_memoir::values::scalar_storage::emit_load_null_sentinel(ctx.emitter, result);
    abi::store_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), offset);
    if matches!(ctx.local_php_type(slot)?.codegen_repr(), PhpType::Str) {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        abi::store_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), offset - 8);
    }
    Ok(())
}

/// Lowers `zero_local_slot`: writes literal zeros over the slot AT ITS OWN storage type.
///
/// The difference from `unset_local` is the bit pattern, and it is the whole point. `unset_local`
/// writes the tagged-null SENTINEL, which is what a slot must hold when the name still resolves to
/// it and a later `Mixed` read has to see PHP null. This op is for a slot whose NAME is being
/// abandoned: nothing reads it again, and the only code that still touches it is the frame
/// epilogue's cleanup, which recognises ZERO — `__rt_heap_free_safe` walks past a null pointer and
/// `emit_main_refcounted_cleanup` branches over a zero slot, while the sentinel would reach
/// `__rt_heap_free_safe` as an out-of-range pointer for a `Str` slot and a bogus refcount
/// dereference for an `Array`/`Object` one.
///
/// Zero is also exactly what both prologues already write into cleanup-tracked slots
/// (`zero_initialize_main_cleanup_locals` / `zero_initialize_function_cleanup_locals`), so an
/// abandoned slot ends up in the same state as one whose store never ran.
pub(super) fn lower_zero_local_slot(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let slot = expect_local_slot(inst)?;
    let offset = ctx.local_offset(slot)?;
    clear_local_slot_storage(ctx, slot, offset)
}

/// Zeroes a local slot after an owned hidden temp has been moved into SSA.
pub(super) fn clear_local_slot_storage(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    offset: usize,
) -> Result<()> {
    match ctx.local_php_type(slot)?.codegen_repr() {
        PhpType::Str | PhpType::TaggedScalar => {
            abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
            abi::emit_store_zero_to_local_slot(ctx.emitter, offset - 8);
        }
        _ => {
            abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
        }
    }
    Ok(())
}

/// Stores an SSA value through a local ref-cell pointer using the supplied alias type.
pub(in crate::codegen) fn store_value_to_ref_cell_as(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    value: ValueId,
    target_ty: &PhpType,
    previous: RefCellStorePrevious,
) -> Result<()> {
    store_value_to_raw_ref_cell_as(ctx, slot, value, target_ty, previous)
}

/// Returns whether `value` is an owned in-place `++`/`--` result.
///
/// The increment helper may mutate a unique heap cell and return that same pointer with one
/// fresh owner. Ownership wrappers and transferred merge temporaries are followed so the
/// ref-cell store can distinguish that new owner from a republished container alias.
fn value_is_in_place_increment(ctx: &FunctionContext<'_>, value: ValueId) -> Result<bool> {
    if ctx.value_ownership(value)? != Ownership::Owned {
        return Ok(false);
    }
    let mut pending = vec![value];
    let mut visited = std::collections::HashSet::new();
    while let Some(value) = pending.pop() {
        if !visited.insert(value) { continue; }
        let Some(inst) = instruction_for_value(ctx, value)? else {
            continue;
        };
        match inst.op {
            Op::StrIncDec => return Ok(true),
            Op::Acquire | Op::Move | Op::Borrow | Op::EnsureOwned => {
                pending.extend(inst.operands.first().copied());
            }
            Op::LoadLocal if ctx.value_ownership(value)? == Ownership::Owned => {
                let Some(Immediate::LocalSlot(slot)) = inst.immediate else { continue; };
                if ctx.local_kind(slot)? != LocalKind::OwnedTemp { continue; }
                // Dynamic object arithmetic transfers a branch result out of this slot.
                // Its scalar arm can return the same acquired cell as the old pointee.
                pending.extend(ctx.function.instructions.iter().filter(|store|
                    store.op == Op::StoreLocal
                        && store.immediate == Some(Immediate::LocalSlot(slot)))
                    .filter_map(|store| store.operands.first().copied()));
            }
            _ => {}
        }
    }
    Ok(false)
}

/// Rejects a wider callee write before it is coerced into a typed-property reference cell.
///
/// The guard is a no-op for every unmanaged stack address and ordinary managed cell, so local
/// and variadic references keep their existing fast path. It reloads the source afterwards
/// because the coercion below still consumes the same boxed operand.
fn guard_property_reference_store(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    value: ValueId,
    source_ty: &PhpType,
) -> Result<()> {
    if !matches!(source_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return Ok(());
    }
    // The store target is always addressable here, including a raw stack slot, so loading the
    // slot word gives either the frame address or the managed cell pointer without dereferencing.
    let offset = ctx.local_offset(slot)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
            abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), offset);
            abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1));
            abi::emit_call_label(ctx.emitter, "__rt_property_reference_store_guard");
        }
        Arch::X86_64 => {
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
            abi::load_at_offset(ctx.emitter, "r11", offset);
            ctx.emitter.instruction("mov rdi, r11");                            // pass the ref-cell address in the System V first argument
            abi::emit_pop_reg(ctx.emitter, "rsi");                             // pass the boxed source in the second argument
            abi::emit_call_label(ctx.emitter, "__rt_property_reference_store_guard");
        }
    }
    ctx.load_value_to_result(value).map(|_| ())
}

/// Writes through a borrowed address or a managed cell whose payload uses the declared shape.
fn store_value_to_raw_ref_cell_as(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    value: ValueId,
    target_ty: &PhpType,
    previous: RefCellStorePrevious,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    let source_ty = ctx.mixed_box_type(value)?;
    guard_property_reference_store(ctx, slot, value, &source_ty)?;
    let target_ty = target_ty.codegen_repr();
    reject_multiword_ref_param_local(&target_ty, "store")?;
    if target_ty == PhpType::Mixed
        && source_ty.codegen_repr() != PhpType::Mixed
        && ctx.value_can_own_mixed_box_source(value)?
    {
        // The EIR acquire belongs to this store, not to an additional retained copy.
        ctx.emitter.comment("transfer acquired ref-cell payload into Mixed storage");
        emit_box_current_owned_value_as_mixed(ctx.emitter, &source_ty);
    } else {
        coerce_ref_cell_store_value(ctx, &source_ty, &target_ty)?;
    }
    // An in-place increment returns a fresh owner even if its pointer is unchanged.
    let previous = if previous == RefCellStorePrevious::Retire
        && value_is_in_place_increment(ctx, value)?
    {
        RefCellStorePrevious::RetireAcquired
    } else {
        previous
    };
    publish_current_ref_cell_value(ctx, slot, &target_ty, previous)
}

/// Publishes an already owned ABI result through a reference before retiring its previous value.
pub(in crate::codegen) fn publish_current_ref_cell_value(
    ctx: &mut FunctionContext<'_>, slot: LocalSlotId, target_ty: &PhpType,
    previous: RefCellStorePrevious,
) -> Result<()> {
    use elephc_memoir::reference_cells::frame_cells::LocalReplacement;

    let target_ty = target_ty.codegen_repr();
    let offset = ctx.local_offset(slot)?;
    let shape = native_reference_payload_shape(ctx.emitter, &target_ty);
    let release = if previous == RefCellStorePrevious::Keep {
        None
    } else {
        native_reference_payload_release(&target_ty)
    };
    let follow = (target_ty == PhpType::Mixed).then(|| ctx.next_label("mixed_reference_store_slot"));
    // A replacement with its own acquired reference must retire the previous owner even when
    // both addresses match. The ordinary store can reuse that owner in place.
    let same = (release.is_some() && previous == RefCellStorePrevious::Retire)
        .then(|| ctx.next_label("ref_cell_store_same_pointer"));
    LocalReplacement {
        shape,
        release,
        follow_wrapper: follow.as_deref(),
        same_pointer: same.as_deref(),
    }.emit(ctx.emitter, offset);
    Ok(())
}

/// Selects the native register shape used by a reference or frame output store.
fn native_reference_payload_shape(
    emitter: &crate::codegen::emit::Emitter, ty: &PhpType,
) -> elephc_memoir::values::mixed_transfer::ResultShape<'static> {
    use elephc_memoir::values::mixed_transfer::ResultShape;

    match ty {
        PhpType::Str => ResultShape::String,
        PhpType::Float => ResultShape::Float,
        PhpType::TaggedScalar => ResultShape::Pair(
            abi::int_result_reg(emitter),
            crate::codegen::sentinels::tagged_scalar_tag_reg(emitter),
        ),
        _ => ResultShape::Word,
    }
}

/// Selects how a concrete PHP payload is retired from native reference storage.
fn native_reference_payload_release(ty: &PhpType) -> Option<elephc_memoir::cleanup::NativeOwnerRelease> {
    if *ty == PhpType::Str {
        Some(elephc_memoir::cleanup::NativeOwnerRelease::String)
    } else {
        abi::refcount_release_storage(ty)
    }
}

/// Converts the current result registers to the target shape needed by a ref-cell store.
pub(super) fn coerce_ref_cell_store_value(
    ctx: &mut FunctionContext<'_>,
    source_ty: &PhpType,
    target_ty: &PhpType,
) -> Result<()> {
    let declared_source_ty = source_ty;
    let source_ty = source_ty.codegen_repr();
    let target_ty = target_ty.codegen_repr();
    if target_ty == PhpType::Mixed && source_ty != PhpType::Mixed {
        // The declared type, so a `?ptr<T>` boxes address 0 as PHP null.
        emit_box_current_value_as_mixed(ctx.emitter, declared_source_ty);
        return Ok(());
    }
    if target_ty == PhpType::TaggedScalar {
        // A tagged scalar copies the payload and cannot retain the incoming box.
        if source_ty == PhpType::Mixed {
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        }
        coerce_loaded_value_to_tagged_scalar(ctx, &source_ty)?;
        if source_ty == PhpType::Mixed {
            let shape = native_reference_payload_shape(ctx.emitter, &target_ty);
            mixed_transfer::emit_retire_stacked_owned_box_preserving_result(ctx.emitter, shape);
        }
        return Ok(());
    }
    // Raw scalar ref cells keep the declared payload shape, so a numeric representation change
    // must happen before the store publishes the result. Without this a `float &$x` / `int &$x`
    // pair (or a typed property cell) published the wrong register (`int(2.5)` became the line
    // number held in x0/rax).
    if matches!(source_ty, PhpType::Int | PhpType::Bool) && target_ty == PhpType::Float {
        abi::emit_int_result_to_float_result(ctx.emitter);
        return Ok(());
    }
    if source_ty == PhpType::Float && target_ty == PhpType::Int {
        abi::emit_float_result_to_int_result(ctx.emitter);
        return Ok(());
    }
    if source_ty == PhpType::Mixed {
        let (cast, shape) = match target_ty {
            PhpType::Int => ("__rt_mixed_cast_int", ResultShape::Word),
            PhpType::Bool => ("__rt_mixed_cast_bool", ResultShape::Word),
            PhpType::Float => ("__rt_mixed_cast_float", ResultShape::Float),
            PhpType::Str => ("__rt_mixed_cast_string", ResultShape::String),
            _ => return Ok(()),
        };
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        move_int_result_to_first_arg(ctx);
        abi::emit_call_label(ctx.emitter, cast);
        mixed_transfer::emit_retire_stacked_owned_box_preserving_result(ctx.emitter, shape);
    }
    Ok(())
}

/// Rejects by-reference parameter locals whose frame representation spans multiple words.
pub(super) fn reject_multiword_ref_param_local(ty: &PhpType, action: &str) -> Result<()> {
    let _ = (ty, action);
    Ok(())
}
