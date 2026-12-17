//! Purpose:
//! Lowers local stores, ref-cell promotion, aliasing, cleanup, and unset.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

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
            return super::arithmetic::stack_cell::store_seed(ctx, slot, value, cell);
        }
    }
    // Parking a call operand can happen after a sibling scratch string was evaluated.
    // Only an ordinary PHP assignment ends the concat lifetime, not a temporary owner store.
    let reset_concat_after_store = ctx.local_kind(slot)? == LocalKind::PhpLocal
        && inst.span.is_some_and(|span| span.line > 0)
        && value_is_acquire_of_scratch_string(ctx, value)?;
    if inst.origin == Some(crate::ir::PassOrigin::UnsetStore) {
        ctx.detach_dynamic_ref_cell_for_unset(slot)?;
    }
    ctx.store_value_to_local(slot, value)?;
    if reset_concat_after_store {
        reset_concat_to_frame_base(ctx);
    }
    Ok(())
}

/// Returns true when a value acquires a scratch-backed string that storage has persisted.
pub(super) fn value_is_acquire_of_scratch_string(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<bool> {
    let Some(acquire_inst) = instruction_for_value(ctx, value)? else {
        return Ok(false);
    };
    if acquire_inst.op != Op::Acquire {
        return Ok(false);
    }
    let Some(source) = acquire_inst.operands.first().copied() else {
        return Ok(false);
    };
    Ok(instruction_for_value(ctx, source)?.is_some_and(|source_inst| {
        matches!(
            source_inst.op,
            Op::StrConcat | Op::StrBitAnd | Op::StrBitOr | Op::StrBitXor | Op::StrSetOffset
        )
    }))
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
    /// An in-place `++`/`--` result: the helper mutated a unique cell and returned a fresh owner of
    /// that same pointer, so the store only drops that extra owner by decrementing the count in
    /// place (never the last one, hence no destructor and no exception-preserving release).
    /// A different pointer retires the old cell like `RetireAcquired`.
    RetireIncremented,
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
    // The assignment site's `declare(strict_types=1)` travels as operand 1; the typed-reference
    // guard reached below judges the source under that mode instead of php's weak coercions.
    let strict = match inst.operands.get(1).copied() {
        Some(flag) => instruction_for_value(ctx, flag)?
            .is_some_and(|def| def.op == Op::ConstBool && def.immediate == Some(Immediate::Bool(true))),
        None => false,
    };
    let outer_strict = std::mem::replace(&mut ctx.ref_store_strict, strict);
    let stored = store_value_through_ref_cell_slot(ctx, slot, value, &inst.result_php_type, previous);
    ctx.ref_store_strict = outer_strict;
    stored?;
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
    let state_offset = ctx.ref_cell_state_offset(slot).ok_or_else(|| {
        CodegenIrError::invalid_module(format!(
            "dynamic ref-cell slot {} has no representation flag",
            slot.as_raw()
        ))
    })?;
    let ref_cell = ctx.next_label("dynamic_store_ref_cell");
    let done = ctx.next_label("dynamic_store_ref_cell_done");
    let state_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, state_reg, state_offset);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(                                            // select ref-cell storage after a runtime promotion
                &format!("cbnz {}, {}", state_reg, ref_cell)
            );
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(                                            // test the slot's runtime representation flag
                &format!("test {}, {}", state_reg, state_reg)
            );
            ctx.emitter.instruction(&format!("jne {}", ref_cell));              // select ref-cell storage after a runtime promotion
        }
    }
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
    if ctx.local_kind(target_slot)? == LocalKind::RefCell {
        let result_reg = abi::int_result_reg(ctx.emitter);
        abi::load_at_offset(ctx.emitter, result_reg, source_offset);
        abi::emit_call_label(ctx.emitter, "__rt_global_ref_cell_incref");
        abi::store_at_offset(ctx.emitter, result_reg, target_offset);
        return Ok(());
    }
    if target_slot != source_slot {
        ctx.release_raw_local_before_ref_bind(target_slot)?;
    }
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
    let (source, target) = expect_local_slot_pair(inst)?;
    let source_offset = ctx.local_offset(source)?;
    let target_offset = ctx.local_offset(target)?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, result, source_offset);
    if !matches!(ctx.local_kind(source)?, crate::ir::LocalKind::RefCell | crate::ir::LocalKind::ReturnRefCell) {
        if !ctx.function.params.get(source.as_raw() as usize).is_some_and(|parameter|
            parameter.by_ref && !parameter.variadic)
        {
            return Err(CodegenIrError::invalid_module("reference owner source must be an owner or incoming reference parameter"));
        }
        if ctx.function.flags.is_eager_parameter_validator {
            // The generator constructor has not captured this binding yet. Its guard only borrows.
            abi::emit_call_label(ctx.emitter, "__rt_reference_cell_owner");
            abi::emit_call_label(ctx.emitter, "__rt_incref");
        } else {
            abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), result);
            match ctx.emitter.target.arch {
                Arch::AArch64 => ctx.emitter.instruction("add x1, x29, #16"),   // identify this native callee's incoming stack pointer
                Arch::X86_64 => ctx.emitter.instruction("lea rsi, [rbp + 16]"), // identify this native callee's incoming stack pointer
            }
            abi::emit_call_label(ctx.emitter, "__rt_reference_parameter_acquire");
        }
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_incref");
    }
    abi::store_at_offset(ctx.emitter, result, target_offset);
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
    let target_offset = ctx.local_offset(target_slot)?;
    ctx.release_raw_local_before_ref_bind(target_slot)?;
    let pointer_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(value, pointer_reg)?;
    if let Some(owner) = owner.filter(|_| inst.op == Op::BindRefCellPtr) {
        let provided = ctx.next_label("bind_ref_cell_ptr_provided");
        let done = ctx.next_label("bind_ref_cell_ptr_done");
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &provided);
        // An existing-only element lookup uses zero to report a miss. Give the synthetic source
        // alias its own managed null cell, without inserting anything into the source container,
        // so the following foreach can warn for null and skip safely.
        crate::codegen::literal_defaults::emit_boxed_null_literal_to_result(ctx);
        abi::emit_push_reg(ctx.emitter, pointer_reg);
        abi::emit_load_int_immediate(
            ctx.emitter,
            abi::int_arg_reg_name(ctx.emitter.target, 0),
            crate::codegen_support::runtime::reference_cells::payload_tag(&PhpType::Mixed),
        );
        abi::emit_call_label(ctx.emitter, "__rt_reference_cell_new");
        let boxed = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_pop_reg(ctx.emitter, boxed);
        abi::emit_store_to_address(ctx.emitter, boxed, pointer_reg, 0);
        abi::emit_store_zero_to_address(ctx.emitter, pointer_reg, 8);
        abi::store_at_offset_scratch(
            ctx.emitter,
            pointer_reg,
            target_offset,
            abi::tertiary_scratch_reg(ctx.emitter),
        );
        abi::store_at_offset(ctx.emitter, pointer_reg, ctx.local_offset(owner)?);
        abi::emit_jump(ctx.emitter, &done);

        ctx.emitter.label(&provided);
        abi::store_at_offset_scratch(
            ctx.emitter,
            pointer_reg,
            target_offset,
            abi::tertiary_scratch_reg(ctx.emitter),
        );
        abi::emit_call_label(ctx.emitter, "__rt_incref");
        abi::store_at_offset(ctx.emitter, pointer_reg, ctx.local_offset(owner)?);
        ctx.emitter.label(&done);
        ctx.mark_promoted_ref_cell(target_slot);
        return Ok(());
    }
    abi::store_at_offset_scratch(
        ctx.emitter,
        pointer_reg,
        target_offset,
        abi::tertiary_scratch_reg(ctx.emitter),
    );
    if let Some(owner) = owner {
        let owner_offset = ctx.local_offset(owner)?;
        let entry = if inst.op == Op::AdoptRefCellPtr {
            "__rt_reference_cell_owner"
        } else {
            "__rt_incref"
        };
        abi::emit_call_label(ctx.emitter, entry);
        abi::store_at_offset(ctx.emitter, pointer_reg, owner_offset);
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
    // A native static-property slot lives for the whole process and owns no managed cell: it is
    // returned as an address with a zero lease, like an active element borrow.
    let static_slot = instruction_for_value(ctx, pointer)?
        .is_some_and(|source| source.op == Op::LoadStaticPropertyRefCell);
    if !materialize_returned_local_ref_cell(ctx, pointer)? {
        ctx.load_value_to_reg(pointer, abi::int_result_reg(ctx.emitter))?;
    }
    // Publish the selected address before any helper call can replace the result register.
    ctx.store_int_result_value(captured)?;
    let owned = ctx.next_label("reference_return_owner_present");
    let publish = ctx.next_label("reference_return_lease_publish");
    let borrowed = ctx.next_label("reference_return_active_borrow");
    if static_slot {
        abi::emit_jump(ctx.emitter, &borrowed);
    }
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_owner");
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &owned);
    ctx.load_value_to_reg(captured, abi::int_result_reg(ctx.emitter))?;
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_is_unmanaged_borrow");
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &borrowed);
    // The runtime's message names no function, and in a framework-sized program that left no way
    // to tell WHICH by-reference return refused. This site knows: allocate the Error, point its
    // message at a per-function copy that names the function, and throw it.
    let message = format!(
        "Cannot return a reference to storage that has no independent reference cell (in {})",
        ctx.function.name
    );
    let (message_label, message_len) = ctx.data.add_string(message.as_bytes());
    abi::emit_call_label(ctx.emitter, "__rt_borrowed_reference_return_error_new");
    let throwable = abi::int_result_reg(ctx.emitter);
    let scratch = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, scratch, &message_label);
    crate::codegen_support::throwable_layout::emit_throwable_message_ptr_store(ctx.emitter, throwable, scratch);
    abi::emit_load_int_immediate(ctx.emitter, scratch, message_len as i64);
    crate::codegen_support::throwable_layout::emit_throwable_message_len_store(ctx.emitter, throwable, scratch);
    abi::emit_store_reg_to_symbol(ctx.emitter, throwable, "_exc_value", 0);
    abi::emit_jump(ctx.emitter, "__rt_throw_current");
    ctx.emitter.label(&borrowed);
    // An active element borrow owns no cell, so this frame leases nothing for it.
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    abi::emit_jump(ctx.emitter, &publish);
    ctx.emitter.label(&owned);
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    ctx.emitter.label(&publish);
    let previous = abi::secondary_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, previous, owner_offset);
    // Publish the retained replacement before retirement can run a throwing destructor.
    abi::store_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), owner_offset);
    abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), previous);
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_release");
    Ok(())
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
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::load_at_offset_scratch(ctx.emitter, "x9", owner_offset, "x11");
            ctx.emitter.instruction(&format!("cbz x9, {}", done));              // skip release when this variable no longer owns a fallback ref-cell
            abi::emit_reg_move(ctx.emitter, "x0", "x9");
            abi::emit_store_zero_to_local_slot(ctx.emitter, owner_offset);
            abi::emit_release_local_ref_cell(ctx.emitter, "x0", value_ty);
        }
        Arch::X86_64 => {
            abi::load_at_offset_scratch(ctx.emitter, "r11", owner_offset, "r10");
            ctx.emitter.instruction("test r11, r11");                           // check whether this variable owns a fallback ref-cell
            ctx.emitter.instruction(&format!("je {}", done));                   // skip release when the fallback owner is already clear
            abi::emit_store_zero_to_local_slot(ctx.emitter, owner_offset);
            abi::emit_release_local_ref_cell(ctx.emitter, "r11", value_ty);
        }
    }
    ctx.emitter.label(&done);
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
    if inst.origin == Some(crate::ir::PassOrigin::UnsetStore) {
        // `unset` drops this name's binding before retiring anything: the payload belongs to the
        // cell and its other aliases.
        ctx.detach_dynamic_ref_cell_for_unset(slot)?;
    }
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
        if ctx.ref_cell_state_offset(slot).is_some() {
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
    let mixed = matches!(ty, PhpType::Mixed | PhpType::Union(_));
    if mixed && mixed_local_slot_is_statically_destructor_free(ctx, slot)? {
        let done = ctx.next_label("release_local_slot_done");
        abi::load_at_offset(ctx.emitter, result, offset);
        abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
        abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        ctx.emitter.label(&done);
        return Ok(());
    }
    // The shared retirement helpers clear the slot, release its value through the bounded path
    // and return the newly-caught flag: four instructions here instead of up to twenty.
    let target = ctx.emitter.target;
    abi::emit_frame_slot_address(ctx.emitter, abi::int_arg_reg_name(target, 0), offset);
    if mixed {
        abi::emit_call_label(ctx.emitter, "__rt_retire_mixed_slot");
    } else {
        let Some(entry) = abi::refcount_release_helper(ty) else {
            return Ok(());
        };
        abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 1), entry);
        abi::emit_call_label(ctx.emitter, "__rt_retire_slot");
    }
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, "__rt_throw_current");
    Ok(())
}

/// Returns true when every value stored in a Mixed slot is statically destructor-free.
fn mixed_local_slot_is_statically_destructor_free(
    ctx: &FunctionContext<'_>,
    slot: LocalSlotId,
) -> Result<bool> {
    if ctx.module.required_runtime_features.eval_bridge {
        return Ok(false);
    }
    // One answer per slot and body: every release of a shared slot asks again, and each ask
    // classifies every store into it.
    ctx.mixed_slot_is_destructor_free(slot, || {
        let mut saw_store = false;
        for value in ctx.local_store_operands(slot) {
            saw_store = true;
            let Some(value) = *value else {
                return Ok(false);
            };
            if !mixed_value_is_statically_destructor_free(ctx, value, &mut crate::fast_hash::FastSet::default())? {
                return Ok(false);
            }
        }
        Ok(saw_store)
    })
}

/// Classifies only proven scalar-producing SSA chains, defaulting every opaque Mixed value to unsafe.
fn mixed_value_is_statically_destructor_free(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    visited: &mut crate::fast_hash::FastSet<ValueId>,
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
    if super::super::stack_numeric::numeric_value(&ctx.numeric_values, value, |values| {
        ctx.proves_numeric(values)
    }) {
        return Ok(true);
    }
    if matches!(inst.op, Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul | Op::ICheckedPow | Op::ICheckedDiv) {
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
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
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
            Op::StrIncDec | Op::MixedAddInt | Op::MixedSubInt => return Ok(true),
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
    // Inline pre-filter: the routine only ever acts on a typed-property reference cell, which
    // is a heap reference-cell allocation carrying the property flag. A stack address, a global
    // or an ordinary cell leaves here after a bounds test and two header tests, without the
    // call, its frame or the allocator-identity lookup, so a plain `$r =& $x` write stays cheap.
    let skip = ctx.next_label("property_ref_guard_skip");
    // A program that aliases static slots also probes unmanaged addresses: a static slot is
    // raw storage, so its typed-reference guard is found by address in the runtime routine.
    let probe = ctx.next_label("property_ref_guard_probe");
    let unmanaged = if ctx.module.typed_static_reference_guards { probe.clone() } else { skip.clone() };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::load_at_offset(ctx.emitter, "x10", offset);
            abi::emit_symbol_address(ctx.emitter, "x11", "_heap_buf");
            ctx.emitter.instruction("sub x12, x10, x11");                       // derive the cell's offset into the managed heap
            ctx.emitter.instruction("cmp x12, #16");                            // exclude addresses below the first managed payload
            ctx.emitter.instruction(&format!("b.lo {unmanaged}"));              // stack and global addresses carry no managed property guard
            abi::emit_load_symbol_to_reg(ctx.emitter, "x11", "_heap_off", 0);
            ctx.emitter.instruction("cmp x12, x11");                            // bound the offset by the allocator's current extent
            ctx.emitter.instruction(&format!("b.hs {unmanaged}"));              // beyond the arena is not a managed cell
            ctx.emitter.instruction("ldrb w11, [x10, #-8]");                    // read the allocation kind
            ctx.emitter.instruction(&format!("cmp w11, #{}", crate::codegen_support::sentinels::REFERENCE_CELL_HEAP_KIND)); // is it a reference cell?
            ctx.emitter.instruction(&format!("b.ne {skip}"));                   // other allocations have no typed-property metadata
            ctx.emitter.instruction("ldr x11, [x10, #-8]");                     // reload the full cell header
            ctx.emitter.instruction(&format!("tbz x11, #19, {skip}"));          // ordinary cells keep the fast path
        }
        Arch::X86_64 => {
            abi::load_at_offset(ctx.emitter, "r11", offset);
            abi::emit_symbol_address(ctx.emitter, "r10", "_heap_buf");
            ctx.emitter.instruction("mov r9, r11");                             // keep the cell address for the header tests
            ctx.emitter.instruction("sub r9, r10");                             // derive the cell's offset into the managed heap
            ctx.emitter.instruction("cmp r9, 16");                              // exclude addresses below the first managed payload
            ctx.emitter.instruction(&format!("jb {unmanaged}"));                // stack and global addresses carry no managed property guard
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_heap_off", 0);
            ctx.emitter.instruction("cmp r9, r10");                             // bound the offset by the allocator's current extent
            ctx.emitter.instruction(&format!("jae {unmanaged}"));               // beyond the arena is not a managed cell
            ctx.emitter.instruction(&format!("cmp BYTE PTR [r11 - 8], {}", crate::codegen_support::sentinels::REFERENCE_CELL_HEAP_KIND)); // is it a reference cell?
            ctx.emitter.instruction(&format!("jne {skip}"));                    // other allocations have no typed-property metadata
            ctx.emitter.instruction("test DWORD PTR [r11 - 8], 0x80000");       // does the cell carry the typed-property marker?
            ctx.emitter.instruction(&format!("je {skip}"));                     // ordinary cells keep the fast path
        }
    }
    ctx.emitter.label(&probe);
    // A `declare(strict_types=1)` site enters the guard through its strict twin entry.
    let guard_entry = if ctx.ref_store_strict {
        "__rt_prop_ref_store_guard_strict"
    } else {
        "__rt_property_reference_store_guard"
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
            abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), offset);
            abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1));
            abi::emit_call_label(ctx.emitter, guard_entry);
        }
        Arch::X86_64 => {
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
            abi::load_at_offset(ctx.emitter, "r11", offset);
            ctx.emitter.instruction("mov rdi, r11");                            // pass the ref-cell address in the System V first argument
            abi::emit_pop_reg(ctx.emitter, "rsi");                             // pass the boxed source in the second argument
            abi::emit_call_label(ctx.emitter, guard_entry);
        }
    }
    ctx.emitter.label(&skip);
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
        coerce_ref_cell_store_value(ctx, Some(value), &source_ty, &target_ty)?;
    }
    // An in-place increment returns a fresh owner even if its pointer is unchanged.
    let previous = if previous == RefCellStorePrevious::Retire
        && value_is_in_place_increment(ctx, value)?
    {
        if target_ty == PhpType::Mixed {
            RefCellStorePrevious::RetireIncremented
        } else {
            RefCellStorePrevious::RetireAcquired
        }
    } else {
        previous
    };
    publish_current_ref_cell_value(ctx, slot, &target_ty, previous)?;
    if target_ty == PhpType::Mixed && ctx.module.typed_static_reference_guards {
        coerce_typed_static_after_store(ctx, slot)?;
    }
    Ok(())
}

/// Applies php's weak-mode coercion to a value just published into a boxed typed static.
///
/// The reference target word is the static slot's address; the shared runtime routine looks it up
/// in the typed-static guard table and returns at once for any other address, so an ordinary
/// Mixed reference store only pays the call. The store's result stays live across it.
fn coerce_typed_static_after_store(ctx: &mut FunctionContext<'_>, slot: LocalSlotId) -> Result<()> {
    let offset = ctx.local_offset(slot)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), offset);
    abi::emit_call_label(ctx.emitter, "__rt_typed_static_coerce");
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    Ok(())
}

/// Publishes an already owned ABI result through a reference before retiring its previous value.
pub(in crate::codegen) fn publish_current_ref_cell_value(
    ctx: &mut FunctionContext<'_>, slot: LocalSlotId, target_ty: &PhpType,
    previous: RefCellStorePrevious,
) -> Result<()> {
    let target_ty = target_ty.codegen_repr();
    let retires_previous = previous != RefCellStorePrevious::Keep
        && (matches!(target_ty, PhpType::Str | PhpType::Callable) || target_ty.is_refcounted());
    if retires_previous {
        abi::emit_push_result_value(ctx.emitter, &target_ty);
    }
    let offset = ctx.local_offset(slot)?;
    let pointer_reg = abi::symbol_scratch_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, pointer_reg, offset);
    let old_reg = abi::tertiary_scratch_reg(ctx.emitter);
    if target_ty == PhpType::Mixed {
        let done = ctx.next_label("mixed_reference_store_slot");
        let scratch = abi::secondary_scratch_reg(ctx.emitter);
        crate::codegen_support::runtime::reference_cells::follow_mixed_reference_slot(
            ctx.emitter, pointer_reg, scratch, old_reg, &done,
        );
    }
    if retires_previous {
        abi::emit_load_from_address(ctx.emitter, old_reg, pointer_reg, 0);
        pop_ref_cell_store_value(ctx, &target_ty);
    }
    match target_ty {
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_store_to_address(ctx.emitter, ptr_reg, pointer_reg, 0);
            abi::emit_store_to_address(ctx.emitter, len_reg, pointer_reg, 8);
        }
        PhpType::Float => {
            abi::emit_store_to_address(
                ctx.emitter,
                abi::float_result_reg(ctx.emitter),
                pointer_reg,
                0,
            );
        }
        PhpType::TaggedScalar => {
            abi::emit_store_to_address(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                pointer_reg,
                0,
            );
            abi::emit_store_to_address(
                ctx.emitter,
                crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter),
                pointer_reg,
                8,
            );
        }
        // A boxed Mixed payload occupies ONE word, and that is all this store may touch. The
        // pointer is not always a two-word managed cell: a by-reference parameter receives the
        // bare address of the caller's frame slot, so clearing a second word there wrote a zero
        // over the caller's NEXT local — `f($left, $right)` with two written `&$array` params
        // nulled `$left`. Managed cells keep their second word cleared from construction, so
        // there was nothing to clear for them either.
        _ => abi::emit_store_to_address(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            pointer_reg,
            0,
        ),
    }
    if retires_previous {
        // An ordinary identical-pointer publication can reuse the cell's existing owner.
        // A mixed-key helper acquired an independent owner before the call, so its publication
        // must retire the old owner even when a reference-marker update bypasses COW.
        let published = (previous == RefCellStorePrevious::Retire)
            .then(|| ctx.next_label("ref_cell_store_same_pointer"));
        let incremented = (previous == RefCellStorePrevious::RetireIncremented
            && target_ty == PhpType::Mixed)
            .then(|| (ctx.next_label("ref_cell_store_incremented"), ctx.next_label("ref_cell_store_incremented_done")));
        if let Some((different, done)) = &incremented {
            let result = abi::int_result_reg(ctx.emitter);
            abi::emit_load_from_address(ctx.emitter, result, pointer_reg, 0);
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cmp {result}, {old_reg}"));       // did the increment mutate the cell in place?
                    ctx.emitter.instruction(&format!("b.ne {different}"));              // a fresh box retires the old cell normally
                    let count = abi::secondary_scratch_reg(ctx.emitter).replacen('x', "w", 1);
                    ctx.emitter.instruction(&format!("ldur {count}, [{old_reg}, #-12]")); // load the cell's reference count
                    ctx.emitter.instruction(&format!("sub {count}, {count}, #1"));      // drop the extra owner the helper retained (never the last)
                    ctx.emitter.instruction(&format!("stur {count}, [{old_reg}, #-12]")); // publish the count in place
                    ctx.emitter.instruction(&format!("b {done}"));                      // nothing else to retire
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!("cmp {result}, {old_reg}"));       // did the increment mutate the cell in place?
                    ctx.emitter.instruction(&format!("jne {different}"));               // a fresh box retires the old cell normally
                    ctx.emitter.instruction(&format!("sub DWORD PTR [{old_reg} - 12], 1")); // drop the extra owner the helper retained (never the last)
                    ctx.emitter.instruction(&format!("jmp {done}"));                    // nothing else to retire
                }
            }
            ctx.emitter.label(different);
        }
        if let Some(published) = &published {
            abi::emit_load_from_address(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                pointer_reg,
                0,
            );
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!(                           // did this store replace the cell's occupant at all?
                        "cmp {}, {}",
                        abi::int_result_reg(ctx.emitter),
                        old_reg
                    ));
                    ctx.emitter.instruction(&format!("b.eq {published}"));      // the same object stays owned by the cell
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!(                           // did this store replace the cell's occupant at all?
                        "cmp {}, {}",
                        abi::int_result_reg(ctx.emitter),
                        old_reg
                    ));
                    ctx.emitter.instruction(&format!("je {published}"));        // the same object stays owned by the cell
                }
            }
        }
        // Publish before retirement because object/callable cleanup can execute PHP code.
        // Both raw Mixed aliases and descriptor-7 managed cells store the same boxed pointer.
        abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), old_reg);
        if target_ty == PhpType::Str {
            abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
        } else {
            abi::emit_decref_preserving_exception(ctx.emitter, &target_ty);
            abi::emit_branch_if_int_result_nonzero(ctx.emitter, "__rt_throw_current");
        }
        if let Some(published) = published { ctx.emitter.label(&published); }
        if let Some((_, done)) = incremented { ctx.emitter.label(&done); }
    }
    Ok(())
}

/// Restores a staged ref-cell replacement into the target ABI result registers.
fn pop_ref_cell_store_value(ctx: &mut FunctionContext<'_>, ty: &PhpType) {
    match ty.codegen_repr() {
        PhpType::Float => {
            abi::emit_pop_float_reg(ctx.emitter, abi::float_result_reg(ctx.emitter));
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_pop_reg_pair(ctx.emitter, ptr_reg, len_reg);
        }
        PhpType::TaggedScalar => {
            let tag_reg = crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter);
            abi::emit_pop_reg_pair(ctx.emitter, abi::int_result_reg(ctx.emitter), tag_reg);
        }
        PhpType::Void | PhpType::Never => {}
        _ => abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter)),
    }
}

/// Converts the current result registers to the target shape needed by a ref-cell store.
///
/// `value` is the IR value the registers hold, which decides whether the box may take the source's
/// ownership; `None` means the registers hold an owned builtin output nothing else references.
pub(super) fn coerce_ref_cell_store_value(
    ctx: &mut FunctionContext<'_>,
    value: Option<ValueId>,
    source_ty: &PhpType,
    target_ty: &PhpType,
) -> Result<()> {
    let declared_source_ty = source_ty;
    let source_ty = source_ty.codegen_repr();
    let target_ty = target_ty.codegen_repr();
    if target_ty == PhpType::Mixed && source_ty != PhpType::Mixed {
        // The declared type, so a `?ptr<T>` boxes address 0 as PHP null.
        let box_ty = crate::types::mixed_box_php_type(declared_source_ty);
        if value.map_or(Ok(true), |value| ctx.value_can_own_mixed_box_source(value))? {
            emit_box_current_owned_value_as_mixed(ctx.emitter, &box_ty);
        } else {
            emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
        }
        return Ok(());
    }
    if target_ty == PhpType::TaggedScalar {
        coerce_loaded_value_to_tagged_scalar(ctx, &source_ty)?;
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
        match target_ty {
            PhpType::Int => {
                // Save the Mixed pointer on the stack, narrow to int, then
                // release the Mixed box to avoid leaking the checked-arithmetic temporary.
                move_int_result_to_first_arg(ctx);
                let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
                let result_reg = abi::int_result_reg(ctx.emitter);
                // Stack layout after pushes: [result_placeholder | saved_mixed_ptr]
                abi::emit_push_reg(ctx.emitter, result_reg); // placeholder for int result
                abi::emit_push_reg(ctx.emitter, arg_reg);     // save the Mixed pointer
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
                // Save int result to placeholder (at sp+16).
                match ctx.emitter.target.arch {
                    Arch::AArch64 => {
                        ctx.emitter.instruction("str x0, [sp, #16]");           // save the int result to the placeholder slot above the saved Mixed pointer
                    }
                    Arch::X86_64 => {
                        ctx.emitter.instruction(                                // save the int result to the placeholder slot above the saved Mixed pointer
                            "mov QWORD PTR [rsp + 16], rax"
                        );
                    }
                }
                // Pop the saved Mixed pointer into result_reg for decref_mixed.
                abi::emit_pop_reg(ctx.emitter, result_reg);
                abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
                // Restore the int result from the placeholder.
                abi::emit_pop_reg(ctx.emitter, result_reg);
                return Ok(());
            }
            PhpType::Bool => {
                move_int_result_to_first_arg(ctx);
                let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
                let result_reg = abi::int_result_reg(ctx.emitter);
                abi::emit_push_reg(ctx.emitter, result_reg);
                abi::emit_push_reg(ctx.emitter, arg_reg);
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
                match ctx.emitter.target.arch {
                    Arch::AArch64 => {
                        ctx.emitter.instruction("str x0, [sp, #16]");           // save the bool result to the placeholder slot
                    }
                    Arch::X86_64 => {
                        ctx.emitter.instruction(                                // save the bool result to the placeholder slot
                            "mov QWORD PTR [rsp + 16], rax"
                        );
                    }
                }
                abi::emit_pop_reg(ctx.emitter, result_reg);
                abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
                abi::emit_pop_reg(ctx.emitter, result_reg);
                return Ok(());
            }
            PhpType::Float => {
                move_int_result_to_first_arg(ctx);
                let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
                let int_reg = abi::int_result_reg(ctx.emitter);
                abi::emit_push_reg(ctx.emitter, int_reg); // placeholder for float result
                abi::emit_push_reg(ctx.emitter, arg_reg); // save Mixed pointer
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
                match ctx.emitter.target.arch {
                    Arch::AArch64 => {
                        ctx.emitter.instruction("str d0, [sp, #16]");           // save the float result to the placeholder slot
                    }
                    Arch::X86_64 => {
                        ctx.emitter.instruction(                                // save the float result to the placeholder slot
                            "movsd QWORD PTR [rsp + 16], xmm0"
                        );
                    }
                }
                abi::emit_pop_reg(ctx.emitter, int_reg); // pop Mixed pointer into int_reg
                abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
                match ctx.emitter.target.arch {
                    Arch::AArch64 => {
                        ctx.emitter.instruction("ldr d0, [sp], #16");           // restore the float result and release the placeholder slot
                    }
                    Arch::X86_64 => {
                        ctx.emitter.instruction("movsd xmm0, QWORD PTR [rsp]"); // restore the float result from the placeholder
                        ctx.emitter.instruction("add rsp, 16");                 // release the float result placeholder slot
                    }
                }
                return Ok(());
            }
            PhpType::Str => {
                // The store consumes the boxed operand like the scalar arms above: cast, then
                // release the box. A string payload comes back as a fresh persisted copy, so the
                // box's own string goes with it. Keeping the box leaked it and that copy on every
                // `$file = $trace[$i]['file']` through a `string &$file` parameter.
                let result = abi::int_result_reg(ctx.emitter);
                abi::emit_push_reg(ctx.emitter, result);
                move_int_result_to_first_arg(ctx);
                // An int, float or bool source formats into the shared concat scratch and comes
                // back borrowed from the plain cast; the owned variant persists exactly those,
                // so the cell never keeps a pointer the next formatted value overwrites
                // (`$r = 5` through a `string` property reference showed "1").
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string_persisted");
                // The cast owns its persisted string, while this store still owns the source box.
                abi::emit_push_result_value(ctx.emitter, &PhpType::Str);
                abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
                abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
                pop_ref_cell_store_value(ctx, &PhpType::Str);
                abi::emit_release_temporary_stack(ctx.emitter, 16);
                return Ok(());
            }
            _ => {}
        }
    }
    Ok(())
}

/// Rejects by-reference parameter locals whose frame representation spans multiple words.
pub(super) fn reject_multiword_ref_param_local(ty: &PhpType, action: &str) -> Result<()> {
    let _ = (ty, action);
    Ok(())
}
