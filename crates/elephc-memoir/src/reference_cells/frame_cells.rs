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
    if !emit_payload_words(emitter, cell, payload) {
        super::emit_clear_high(emitter, cell);
    }
}

/// Publishes the ABI payload words and reports whether the high word was supplied.
fn emit_payload_words(emitter: &mut impl Emitter, cell: &str, payload: ResultShape<'_>) -> bool {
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
        true
    } else {
        false
    }
}

/// Native origin of the lease needed by a closure or another hidden owner slot.
pub enum IncomingCell {
    /// An existing managed frame owner.
    Owned,
    /// An incoming reference checked before a generator captures its own lease.
    UncapturedParameter,
    /// An incoming reference associated with this native activation.
    Parameter,
}

/// Acquires or transfers the correct lease and publishes it in the hidden owner slot.
pub fn emit_retain_local(
    emitter: &mut impl Emitter, source: usize, target: usize, origin: IncomingCell,
) {
    let result = emitter.int_result_reg();
    emitter.load_at_offset(result, source);
    match origin {
        IncomingCell::Owned => emitter.emit_call_label("__rt_incref"),
        IncomingCell::UncapturedParameter => {
            emitter.emit_call_label("__rt_reference_cell_owner");
            emitter.emit_call_label("__rt_incref");
        }
        IncomingCell::Parameter => {
            emitter.emit_reg_move(emitter.int_arg_reg_name(0), result);
            match emitter.arch() {
                crate::Arch::AArch64 => emitter.instruction("add x1, x29, #16"),// locate this activation's incoming native stack pointer
                crate::Arch::X86_64 => emitter.instruction("lea rsi, [rbp + 16]"),// locate this activation's incoming native stack pointer
            }
            emitter.emit_call_label("__rt_reference_parameter_acquire");
        }
    }
    emitter.store_at_offset(result, target);
}

/// A repeated property promotion must not reinterpret the previous cell pointer as a payload.
pub fn emit_reset_property_temporary(
    emitter: &mut impl Emitter, slots: PromotionSlots, release: Option<NativeOwnerRelease>, done: &str,
) {
    let owner = slots.owner.expect("property promotion requires an owner slot");
    let result = emitter.int_result_reg();
    emitter.load_at_offset_scratch(result, owner, emitter.secondary_scratch_reg());
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("cbz x0, {done}"));                    // preserve the first raw value
        }
        crate::Arch::X86_64 => {
            emitter.instruction("test rax, rax");                               // was this slot already promoted?
            emitter.instruction(&format!("je {done}"));                         // preserve the first raw value
        }
    }
    emitter.emit_store_zero_to_local_slot(slots.local);
    emitter.emit_store_zero_to_local_slot(owner);
    super::local_release::emit_call(emitter, result, release.map(NativeOwnerRelease::entry), false);
    emitter.label(done);
}

/// Clears the hidden frame slot before retiring the reference cell and its payload.
pub fn emit_release_local(
    emitter: &mut impl Emitter, owner_slot: usize, release: Option<NativeOwnerRelease>, done: &str,
) {
    let cell = match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.load_at_offset_scratch("x9", owner_slot, "x11");
            emitter.instruction(&format!("cbz x9, {done}"));                    // leave already detached frame owners alone
            emitter.emit_reg_move("x0", "x9");
            "x0"
        }
        crate::Arch::X86_64 => {
            emitter.load_at_offset_scratch("r11", owner_slot, "r10");
            emitter.instruction("test r11, r11");                               // check whether the frame still has a cell lease
            emitter.instruction(&format!("je {done}"));                         // leave already detached frame owners alone
            "r11"
        }
    };
    emitter.emit_store_zero_to_local_slot(owner_slot);
    super::local_release::emit_call(emitter, cell, release.map(NativeOwnerRelease::entry), false);
    emitter.label(done);
}

/// A native payload publication through a managed cell or a borrowed frame address.
pub struct LocalReplacement<'a> {
    /// Register representation of the prepared value.
    pub shape: ResultShape<'a>,
    /// End of the optional traversal through a persistent Mixed reference wrapper.
    pub follow_wrapper: Option<&'a str>,
    /// Displaced ownership discipline, when the caller must retire the previous value.
    pub release: Option<NativeOwnerRelease>,
    /// Skip retirement when publication reused the same owner.
    pub same_pointer: Option<&'a str>,
}

impl LocalReplacement<'_> {
    /// Publishes an acquired value before cleanup can run reentrant code.
    pub fn emit(self, emitter: &mut impl Emitter, slot: usize) {
        if self.release.is_some() {
            mixed_transfer::emit_push_result(emitter, self.shape);
        }
        let address = emitter.symbol_scratch_reg();
        let previous = emitter.tertiary_scratch_reg();
        emitter.load_at_offset(address, slot);
        if let Some(done) = self.follow_wrapper {
            super::mixed_payload::follow_mixed_reference_slot(
                emitter, address, emitter.secondary_scratch_reg(), previous, done,
            );
        }
        let publish = |emitter: &mut _| {
            // A borrowed argument can be a single caller slot. Only write the second word
            // when the ABI payload actually uses it.
            emit_payload_words(emitter, address, self.shape);
        };
        let Some(release) = self.release else {
            publish(emitter);
            return;
        };
        mixed_transfer::emit_restore_result(emitter, self.shape);
        symbol_owners::emit_publish_address_owner(emitter, address, 0, publish);
        let result = emitter.int_result_reg();
        if let Some(same) = self.same_pointer {
            emitter.emit_load_from_address(previous, address, 0);
            emitter.instruction(&format!("cmp {result}, {previous}"));          // test whether the original owner still occupies the cell
            let equal = match emitter.arch() {
                crate::Arch::AArch64 => "b.eq",
                crate::Arch::X86_64 => "je",
            };
            emitter.instruction(&format!("{equal} {same}"));                    // keep the existing owner for a same-pointer store
        }
        match release {
            NativeOwnerRelease::String => emitter.emit_call_label(release.entry()),
            _ => {
                crate::cleanup_preserve::emit_unary_cleanup_preserving_exception(emitter, release.entry(), result);
                emitter.emit_branch_if_int_result_nonzero("__rt_throw_current");
            }
        }
        if let Some(same) = self.same_pointer {
            emitter.label(same);
        }
    }
}

/// Publishes a raw local output and retires its displaced owner through the exception boundary.
pub fn emit_publish_raw_output<E: Emitter, S, Err>(
    state: &mut S,
    emitter: fn(&mut S) -> &mut E,
    slot: usize,
    shape: ResultShape<'_>,
    release: NativeOwnerRelease,
    publish: impl FnOnce(&mut S) -> Result<(), Err>,
) -> Result<(), Err> {
    let target = emitter(state);
    mixed_transfer::emit_push_result(target, shape);
    let previous = target.tertiary_scratch_reg();
    target.load_at_offset(previous, slot);
    mixed_transfer::emit_restore_result(target, shape);
    target.emit_push_reg(previous);
    publish(state)?;
    let target = emitter(state);
    let result = target.int_result_reg();
    target.emit_pop_reg(result);
    crate::cleanup_preserve::emit_unary_cleanup_preserving_exception(target, release.entry(), result);
    Ok(())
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
