//! Purpose:
//! Emits promotion, alias binding and return-lease publication for reference cells in native frames.
//!
//! Called from:
//! - EIR lowering for closure capture, reference binding and reference returns.
//!
//! Key details:
//! - The compiler supplies local offsets, native value shapes and labels.
//! - A returned address and its managed lease are independent values.

use crate::{
    Emitter, ValueTag, cleanup::NativeOwnerRelease, symbol_owners,
    values::mixed_transfer::{self, ResultShape},
};

/// Typed-property metadata copied into a promoted frame cell.
pub struct PropertyGuard<'a> {
    /// Symbol naming the diagnostic suffix.
    pub suffix: &'a str,
    /// Length of the static diagnostic suffix.
    pub suffix_len: usize,
    /// Native type selector for subsequent writes.
    pub type_code: crate::PropertyReferenceType,
}

/// Local and hidden owner slots updated by reference promotion.
pub struct PromotionSlots {
    /// Local that will hold the promoted cell address.
    pub local: usize,
    /// Optional hidden slot responsible for retiring that cell.
    pub owner: Option<usize>,
}

/// Promotes the current result into an owned reference cell and publishes the local alias.
pub fn emit_promote_local(
    emitter: &mut impl Emitter,
    slots: PromotionSlots,
    payload: Option<ResultShape<'_>>,
    tag: ValueTag,
    release: Option<NativeOwnerRelease>,
    release_replaced: bool,
    guard: Option<PropertyGuard<'_>>,
) {
    match release {
        Some(NativeOwnerRelease::String) => emitter.emit_call_label("__rt_str_persist"),
        Some(_) => crate::incref::emit_retain_result(emitter),
        None => {}
    }
    if let Some(payload) = payload {
        mixed_transfer::emit_push_result(emitter, payload);
    }
    if let Some(guard) = guard {
        crate::emit_load_value_tag(emitter, emitter.int_arg_reg_name(0), tag);
        emitter.emit_symbol_address(emitter.int_arg_reg_name(1), guard.suffix);
        emitter.emit_load_int_immediate(emitter.int_arg_reg_name(2), guard.suffix_len as i64);
        emitter.emit_load_int_immediate(emitter.int_arg_reg_name(3), guard.type_code.abi_i64());
        emitter.emit_call_label("__rt_property_reference_cell_new");
    } else {
        super::emit_allocate_managed(emitter, tag);
    }
    let cell = emitter.symbol_scratch_reg();
    emitter.emit_reg_move(cell, emitter.int_result_reg());
    emit_initialize_payload(emitter, cell, payload);
    if let Some(release) = release.filter(|_| release_replaced) {
        emitter.emit_push_reg(cell);
        emitter.load_at_offset_scratch(emitter.int_result_reg(), slots.local, emitter.secondary_scratch_reg());
        emitter.emit_call_label(release.entry());
        emitter.emit_pop_reg(cell);
    }
    emitter.store_at_offset_scratch(cell, slots.local, emitter.tertiary_scratch_reg());
    if let Some(owner_slot) = slots.owner {
        emitter.store_at_offset_scratch(cell, owner_slot, emitter.tertiary_scratch_reg());
    }
}

/// Restores the staged value and initializes both words of the promoted cell.
fn emit_initialize_payload(emitter: &mut impl Emitter, cell: &str, payload: Option<ResultShape<'_>>) {
    let Some(payload) = payload else {
        emitter.emit_store_zero_to_address(cell, 0);
        super::emit_clear_high(emitter, cell);
        return;
    };
    mixed_transfer::emit_restore_result(emitter, payload);
    let (low, high) = match payload {
        ResultShape::Word | ResultShape::OwnedWord => (emitter.int_result_reg(), None),
        ResultShape::Float => (emitter.float_result_reg(), None),
        ResultShape::String => {
            let (pointer, length) = emitter.string_result_regs();
            (pointer, Some(length))
        }
        ResultShape::Pair(low, high) => (low, Some(high)),
    };
    super::emit_store_low(emitter, low, cell);
    if let Some(high) = high {
        super::emit_store_high(emitter, high, cell);
    } else {
        super::emit_clear_high(emitter, cell);
    }
}

/// Publishes a cell address and takes or adopts the optional hidden local owner.
pub fn emit_bind_local(
    emitter: &mut impl Emitter, target: usize, owner: Option<usize>, adopt: bool,
) {
    let cell = emitter.int_result_reg();
    emitter.store_at_offset_scratch(cell, target, emitter.tertiary_scratch_reg());
    if let Some(owner) = owner {
        let acquire = if adopt { "__rt_reference_cell_owner" } else { "__rt_incref" };
        emitter.emit_call_label(acquire);
        emitter.store_at_offset(cell, owner);
    }
}

/// Creates a managed null fallback when a lookup reports no existing reference cell.
pub fn emit_bind_local_or_null<E: Emitter, S>(
    state: &mut S,
    emitter: fn(&mut S) -> &mut E,
    target: usize,
    owner: usize,
    provided: &str,
    done: &str,
    box_null: impl FnOnce(&mut S),
) {
    emitter(state).emit_branch_if_int_result_nonzero(provided);
    box_null(state);
    let emitter = emitter(state);
    let cell = emitter.int_result_reg();
    emitter.emit_push_reg(cell);
    super::emit_allocate_managed(emitter, ValueTag::MIXED);
    let boxed = emitter.secondary_scratch_reg();
    emitter.emit_pop_reg(boxed);
    super::emit_store_low(emitter, boxed, cell);
    super::emit_clear_high(emitter, cell);
    emitter.store_at_offset_scratch(cell, target, emitter.tertiary_scratch_reg());
    emitter.store_at_offset(cell, owner);
    emitter.emit_jump(done);
    emitter.label(provided);
    emit_bind_local(emitter, target, Some(owner), false);
    emitter.label(done);
}

/// Branch labels for distinguishing an owned returned cell from a live raw borrow.
pub struct ReturnLeaseLabels<'a> {
    /// Exact managed cell with a lease available to acquire.
    pub owned: &'a str,
    /// Exact address within a live unmanaged borrow.
    pub borrowed: &'a str,
    /// Join before publishing the replacement lease.
    pub publish: &'a str,
}

/// Acquires and replaces a returned cell lease, permitting a live unmanaged borrow without a lease.
pub fn emit_acquire_return_lease<E: Emitter, S, Err>(
    state: &mut S,
    emitter: fn(&mut S) -> &mut E,
    owner_slot: usize,
    labels: ReturnLeaseLabels<'_>,
    reload_address: impl FnOnce(&mut S) -> Result<(), Err>,
) -> Result<(), Err> {
    emitter(state).emit_call_label("__rt_reference_cell_owner");
    emitter(state).emit_branch_if_int_result_nonzero(labels.owned);
    reload_address(state)?;
    let emitter = emitter(state);
    let result = emitter.int_result_reg();
    emitter.emit_call_label("__rt_reference_cell_is_unmanaged_borrow");
    emitter.emit_branch_if_int_result_nonzero(labels.borrowed);
    emitter.emit_call_label("__rt_borrowed_reference_return_error");
    emitter.label(labels.borrowed);
    emitter.emit_load_int_immediate(result, 0);
    emitter.emit_jump(labels.publish);
    emitter.label(labels.owned);
    emitter.emit_call_label("__rt_incref");
    emitter.label(labels.publish);
    symbol_owners::emit_publish_owner(
        emitter,
        |emitter, previous| emitter.load_at_offset(previous, owner_slot),
        |emitter| emitter.store_at_offset(result, owner_slot),
    );
    emitter.emit_call_label("__rt_reference_cell_release");
    Ok(())
}
