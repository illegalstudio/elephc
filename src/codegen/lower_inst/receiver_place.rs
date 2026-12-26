//! Purpose:
//! Resolves where a mutating array/hash builtin's by-reference receiver has to be written back,
//! and republishes a possibly-relocated container pointer into that place.
//!
//! Called from:
//! - `crate::codegen::lower_inst::arrays` (managed associative element references).
//! - `crate::codegen::lower_inst::builtins::arrays` (`array_pop`, `array_shift`, `array_unshift`,
//!   `array_splice`, the sort/shuffle family, `array_multisort`, the hash link sorters).
//! - `crate::codegen::lower_inst::hashes` (`hash_set`).
//!
//! Key details:
//! - Every mutating container builtin copy-on-write splits its receiver first, and a split
//!   RELOCATES the storage. So does any growth path that reaches `__rt_array_grow`. The new
//!   pointer has to reach the place the value was READ from, or the caller keeps pointing at
//!   storage that was already freed.
//! - A plain local is its own frame slot. A by-reference parameter is read with `load_ref_cell`
//!   and must be republished through that slot's ref-cell representation
//!   (`store_value_through_ref_cell_slot`), which is exactly what a bare `store_value_to_local`
//!   on a raw frame slot would skip. A direct declared-property receiver preserves the object SSA
//!   value through ownership and packed-to-hash transitions and republishes into its fixed slot.

use crate::codegen::context::FunctionContext;
use crate::codegen::{CodegenIrError, Result};
use crate::codegen_support::abi;
use crate::ir::{Immediate, LocalSlotId, Op, ValueDef, ValueId};
use crate::types::PhpType;

/// Where a mutating container builtin's receiver has to be written back.
#[derive(Clone)]
pub(super) enum ReceiverPlace {
    /// The receiver was not loaded from a slot this lowering can write back to.
    Opaque,
    /// A plain local frame slot.
    Local(LocalSlotId),
    /// A slot whose value is reached through its ref-cell representation.
    RefCell(LocalSlotId),
    /// A declared object property whose runtime container owner may be replaced by COW.
    Property {
        object: ValueId,
        slot: super::objects::PropertySlot,
    },
    /// Program-global storage a `global $x` somewhere gave this name: the `_eir_global_*` symbol.
    ///
    /// The symbol's word holds the container pointer itself, at `php_type`, and owns that
    /// container (element writes reject a Mixed receiver before reaching this place). A mutating
    /// builtin works on the container in place, so the write-back only has to republish when a
    /// helper handed back a DIFFERENT pointer — a growth or a copy-on-write split — and whether
    /// the previous pointer is then retired depends on the helper's convention
    /// (`RefCellStorePrevious`).
    Global {
        symbol: String,
        php_type: PhpType,
    },
}

impl ReceiverPlace {
    /// Resolves the writable place a receiver value was loaded from, if any.
    ///
    /// Local loads resolve directly. A declared-property read also resolves through the explicit
    /// retain and optional packed-to-hash conversion emitted by the direct `krsort` write context.
    /// Calls, globals, dynamic properties, and arbitrary expressions remain opaque.
    pub(super) fn resolve(ctx: &FunctionContext<'_>, value: ValueId) -> Result<Self> {
        let Some(value_ref) = ctx.function.value(value) else {
            return Err(CodegenIrError::missing_entry("value", value.as_raw()));
        };
        let ValueDef::Instruction { inst, .. } = value_ref.def else {
            return Ok(Self::Opaque);
        };
        let Some(inst_ref) = ctx.function.instruction(inst) else {
            return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
        };
        if let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate {
            return match inst_ref.op {
                Op::LoadLocal => Ok(Self::Local(slot)),
                Op::LoadRefCell | Op::LoadRefCellValue if !ctx.local_ref_cell_representation_is_definite(slot)
                    && !ctx.local_ref_cell_representation_is_dynamic(slot) => Ok(Self::Local(slot)),
                Op::LoadRefCell | Op::LoadRefCellValue => Ok(Self::RefCell(slot)),
                _ => Ok(Self::Opaque),
            };
        }
        if inst_ref.op == Op::LoadGlobal {
            if let Some(Immediate::GlobalName(data)) = inst_ref.immediate {
                let name = ctx.global_name_data(data)?.to_string();
                return Ok(Self::Global {
                    symbol: crate::names::ir_global_symbol(&name),
                    php_type: ctx.value_php_type(value)?,
                });
            }
        }
        match direct_property_receiver(ctx, value)? {
            Some((object, slot)) => Ok(Self::Property { object, slot }),
            None => Ok(Self::Opaque),
        }
    }

    /// Returns the resolved slot, whichever representation it is reached through.
    ///
    /// Used by the pre-mutation bookkeeping (`prepare_mutated_source_local_owner`) that only
    /// needs to name the slot; the representation choice belongs to the write-back.
    pub(super) fn slot(&self) -> Option<LocalSlotId> {
        match self {
            Self::Opaque => None,
            Self::Local(slot) | Self::RefCell(slot) => Some(*slot),
            Self::Property { .. } | Self::Global { .. } => None,
        }
    }

    /// Rejects a receiver this lowering could not resolve to a writable slot.
    ///
    /// Only calls that RELOCATE the receiver need this: a mutation that stays inside the existing
    /// payload is correct even for a receiver whose place is opaque. A growth reallocates, and a
    /// grown container lives somewhere else, so a receiver with nowhere to publish the new pointer
    /// must be refused instead of silently dropping the mutation.
    pub(super) fn require_writable(&self, what: &str) -> Result<()> {
        match self {
            Self::Opaque => Err(CodegenIrError::unsupported(format!(
                "{} for a by-reference receiver that is not a local variable slot",
                what
            ))),
            _ => Ok(()),
        }
    }

    /// Gives a consuming COW helper the owner it is allowed to retire.
    ///
    /// A raw local transfers its existing slot owner into the helper. A ref-cell load is only a
    /// borrowed view of storage whose previous owner is retired during write-back, so it needs a
    /// separate helper owner before the call. Acquiring that owner also forces the helper to split
    /// a sole stored value, avoiding same-pointer publication followed by retirement. A direct
    /// property receiver already reaches this layer through an owning `Acquire`; its normal EIR
    /// cleanup retires the replacement transient after the property store retains it. Concrete
    /// containers unboxed from a Mixed raw local already carry a detached owner; releasing the
    /// superseded box transfers that owner into the helper. An unpromoted reference load instead
    /// borrows the payload, so the raw-local prepare acquires its lease before dropping the box.
    /// A dynamic ref-cell slot whose reference binding was skipped is still raw at runtime: its
    /// store-back overwrites without retiring, so that path transfers the slot's own owner like
    /// a raw local and the extra owner is only taken once the slot holds a ref cell.
    pub(super) fn prepare_consuming_storeback(
        &self,
        ctx: &mut FunctionContext<'_>,
        value: ValueId,
    ) -> Result<()> {
        match self {
            Self::Local(slot) => ctx.prepare_mutated_source_local_owner(*slot, value),
            Self::RefCell(slot) => {
                let value_ty = ctx.load_value_to_result(value)?;
                let raw_path = if ctx.local_ref_cell_representation_is_dynamic(*slot) {
                    Some(branch_if_raw_at_runtime(ctx, *slot)?)
                } else {
                    None
                };
                abi::emit_incref_if_refcounted(ctx.emitter, &value_ty);
                if let Some(label) = raw_path {
                    ctx.emitter.label(&label);
                }
                Ok(())
            }
            // The symbol keeps its own owner of the cell and the helpers mutate the cell in
            // place, so there is no separate owner to hand over here.
            Self::Opaque | Self::Property { .. } | Self::Global { .. } => Ok(()),
        }
    }

    /// Gives a consuming COW split an extra owner when the receiver is reached through a ref cell.
    ///
    /// `array_pop`, `array_shift` and `array_splice` split a ref-cell receiver and publish it with
    /// `Retire`, so the split and the store-back each need an owner to release. Every other
    /// receiver kind needs nothing here; `prepare_consuming_storeback` skips the extra owner while
    /// a dynamic slot is still raw at runtime.
    ///
    /// An array the cell already owns alone needs no split: `__rt_array_ensure_unique` would hand
    /// back the same pointer, and the cell already holds it. Taking the extra owner there would
    /// force a full copy on every call, so a loop draining an array through a reference would be
    /// quadratic. For such an array this branches past the split and the store-back; the caller
    /// places the returned label right after its store-back. The fast path is only taken when the
    /// load is the stored container itself, not a converted copy that must be published.
    pub(super) fn prepare_ref_cell_consuming_split(
        &self,
        ctx: &mut FunctionContext<'_>,
        value: ValueId,
    ) -> Result<Option<String>> {
        let Self::RefCell(slot) = self else {
            return Ok(None);
        };
        let unique = if ref_cell_load_is_stored_container(ctx, *slot, value)? {
            Some(branch_if_array_unique(ctx, value)?)
        } else {
            None
        };
        self.prepare_consuming_storeback(ctx, value)?;
        Ok(unique)
    }

    /// Re-prepares a receiver for a second consuming helper after a publish.
    ///
    /// A raw Mixed-widened local's publish moved the load's owner into the slot's new box, so a
    /// plain second `prepare_consuming_storeback` would drop the container with the box; see
    /// `FunctionContext::retake_mutated_source_local_owner`. Every other receiver kind's prepare
    /// is balanced per publish and repeats unchanged.
    pub(super) fn reprepare_consuming_storeback(
        &self,
        ctx: &mut FunctionContext<'_>,
        value: ValueId,
    ) -> Result<()> {
        if let Self::Local(slot) = self {
            return ctx.retake_mutated_source_local_owner(*slot, value);
        }
        self.prepare_consuming_storeback(ctx, value)
    }

    /// Publishes a receiver a helper will hand to user code, deferring a raw local's retain.
    ///
    /// Same as `store_back_value`, except that a raw Mixed-widened local takes the value's owner
    /// instead of retaining, and the retain is owed after the helper returns — see
    /// `FunctionContext::store_receiver_value_to_local_before_callback`. Returns whether the
    /// caller must emit `retain_receiver_after_callback` once the helper is back.
    pub(super) fn store_back_value_before_callback(
        &self,
        ctx: &mut FunctionContext<'_>,
        value: ValueId,
    ) -> Result<bool> {
        if let Self::Local(slot) = self {
            return ctx.store_receiver_value_to_local_before_callback(*slot, value);
        }
        self.store_back_value(ctx, value)?;
        Ok(false)
    }

    /// Reloads a local-backed receiver from the place that owns its current value.
    ///
    /// EIR values preserve source evaluation order, so a receiver load may precede an earlier
    /// mutation that copy-on-write splits and republishes the same local. A later mutating use
    /// must not keep using that stale SSA snapshot. Re-materializing the ordinary local load,
    /// including its storage coercion, makes the published slot authoritative before another
    /// consuming helper probes or mutates the container.
    pub(super) fn reload_local_value(
        &self,
        ctx: &mut FunctionContext<'_>,
        value: ValueId,
    ) -> Result<()> {
        if let Self::RefCell(slot) = self {
            // A borrowed `load_ref_cell` read goes through the canonical-reference-aware reader,
            // so a property cell holding a Mixed reference reloads the same payload it first
            // produced. The raw slot loader below would read the cell's first word instead.
            if value_is_borrowed_ref_cell_load(ctx, value) {
                let result_ty = ctx.value_php_type(value)?;
                super::local_loads::emit_reference_read(ctx, *slot, &result_ty, false)?;
                return ctx.store_result_value(value);
            }
        }
        let slot = match self {
            Self::Local(slot) | Self::RefCell(slot) => *slot,
            Self::Global { symbol, php_type } => {
                abi::emit_load_symbol_to_result(ctx.emitter, symbol, php_type);
                return ctx.store_result_value(value);
            }
            Self::Opaque | Self::Property { .. } => return Ok(()),
        };
        let result_ty = ctx.value_php_type(value)?;
        if ctx.needs_borrowed_container_lease(slot, value)? {
            let source_ty = ctx.load_local_to_result(slot)?;
            super::local_loads::coerce_borrowed_ref_cell_local(ctx, &source_ty, &result_ty)?;
        } else if reload_coercion_swaps_owned_ref(ctx, value, slot, &result_ty)? {
            // The value already owns a container ref from its first load. Re-loading
            // must SWAP that owner — retain the fresh pointer, then release the
            // stale one — instead of stacking a second untracked owner. A stacked
            // owner made the receiver look shared, forced a copy-on-write split
            // inside __rt_hash_set, and orphaned the pre-split table; combined
            // with the owned box write-back and the trailing EIR release, that
            // freed the published array under its own box (array_push on a
            // Mixed-widened local — the issue #1494 repro shape). The fresh
            // pointer stays on the stack across the release so no scratch
            // register survival is assumed.
            let result_reg = abi::int_result_reg(ctx.emitter);
            let scratch = abi::secondary_scratch_reg(ctx.emitter);
            ctx.load_value_to_reg(value, result_reg)?;
            abi::emit_push_reg(ctx.emitter, result_reg);
            let source_ty = ctx.load_local_to_result(slot)?;
            super::coerce_loaded_local_to_result_type(ctx, &source_ty, &result_ty)?;
            abi::emit_reg_move(ctx.emitter, scratch, result_reg);
            abi::emit_pop_reg(ctx.emitter, result_reg);
            abi::emit_push_reg(ctx.emitter, scratch);
            abi::emit_decref_if_refcounted(ctx.emitter, &result_ty);
            abi::emit_pop_reg(ctx.emitter, result_reg);
        } else {
            let source_ty = ctx.load_local_to_result(slot)?;
            super::coerce_loaded_local_to_result_type(ctx, &source_ty, &result_ty)?;
        }
        ctx.store_result_value(value)
    }

    /// Publishes the receiver's current pointer back into the place it was read from.
    pub(super) fn store_back(
        &self,
        ctx: &mut FunctionContext<'_>,
        value: ValueId,
        value_php_type: &PhpType,
    ) -> Result<()> {
        match self {
            Self::Opaque => Ok(()),
            Self::Local(slot) => ctx.store_receiver_value_to_local(*slot, value),
            Self::RefCell(slot) => super::store_value_through_ref_cell_slot(
                ctx,
                *slot,
                value,
                value_php_type,
                crate::codegen::lower_inst::local_stores::RefCellStorePrevious::Retire,
            ),
            Self::Property { object, slot } => {
                super::objects::store_mutated_container_property_owner(ctx, *object, slot, value)
            }
            Self::Global { symbol, php_type } => emit_global_receiver_store_back(
                ctx,
                symbol,
                php_type,
                value,
                crate::codegen::lower_inst::local_stores::RefCellStorePrevious::Retire,
            ),
        }
    }

    /// Publishes the pointer `array_splice()`'s replacement insert handed back.
    ///
    /// The insert reaches `__rt_array_grow`, which consumes the owner it was handed: a relocation
    /// frees the block the receiver's place still points at. A ref-cell receiver gave that helper
    /// no separate owner (the split's extra owner was spent by the split, and a sole-owned array
    /// skipped the split without taking one), so the consumed owner is the cell's own and the new
    /// pointer is published with `Keep`. Retiring the previous occupant there released the freed
    /// block a second time. An insert that did not relocate hands back the cell's own pointer, so
    /// `Keep` leaves the cell untouched. Every other receiver kind keeps `store_back`.
    pub(super) fn store_back_after_growth(
        &self,
        ctx: &mut FunctionContext<'_>,
        value: ValueId,
        value_php_type: &PhpType,
    ) -> Result<()> {
        match self {
            Self::RefCell(slot) => super::store_value_through_ref_cell_slot(
                ctx,
                *slot,
                value,
                value_php_type,
                crate::codegen::lower_inst::local_stores::RefCellStorePrevious::Keep,
            ),
            _ => self.store_back(ctx, value, value_php_type),
        }
    }

    /// Republishes a container an element-write helper may have relocated.
    ///
    /// `__rt_hash_set`, `__rt_hash_unset`, `__rt_hash_append`, `__rt_hash_spread` and the
    /// element-cell helpers split under the `ensure_unique` convention: a copy-on-write split drops
    /// the mutator's own owner and a growth frees the block it replaced. A raw or global-backed
    /// receiver therefore only PUBLISHES the pointer handed back — retiring the previous occupant
    /// as `store_back_value` does for the mutating builtins released the pre-growth table a second
    /// time. That is how `$_GET` with more than sixteen parameters crashed the web handler: its
    /// population loop grew the table through this write-back, the decref of the old block freed
    /// storage the allocator had already handed to a key string, and the request-end reset then
    /// walked that string as a hash. A ref-cell receiver keeps its retirement because
    /// `prepare_consuming_storeback` gave the helper a separate owner for exactly that release.
    pub(super) fn store_back_container_writeback(
        &self,
        ctx: &mut FunctionContext<'_>,
        value: ValueId,
    ) -> Result<()> {
        match self {
            Self::Opaque => Ok(()),
            Self::Local(slot) => ctx.store_mutated_container_writeback_to_local(*slot, value),
            Self::RefCell(_) | Self::Property { .. } => self.store_back_value(ctx, value),
            Self::Global { symbol, php_type } => emit_global_receiver_store_back(
                ctx,
                symbol,
                php_type,
                value,
                crate::codegen::lower_inst::local_stores::RefCellStorePrevious::Keep,
            ),
        }
    }

    /// Publishes the container a CONSUMING copy-on-write split handed back for this receiver.
    ///
    /// `__rt_array_cell_ensure_unique`, `__rt_hash_ensure_unique` and `__rt_array_ensure_unique`
    /// all consume the receiver's owner when they split: the shared container loses one count
    /// and the returned one is a fresh sole owner. A store-back that also retires the previous
    /// occupant therefore drops the old container twice, which is how `array_push($g, 9)` and
    /// `$r = &$g[0]` on a `global $g` still aliased by a local freed the cell under that alias,
    /// and how `ksort($_GET)` or `array_pop($_GET)` under `--web` freed the hash under
    /// `$copy = $_GET`. The right publication depends on who held the consumed owner:
    ///
    /// - A raw local's store overwrites the slot without retiring it, so the consumed owner is
    ///   the slot's and the new container simply replaces it.
    /// - A ref-cell receiver had an extra owner added by `prepare_consuming_storeback`; the
    ///   consumed owner is that one, and `Retire` on the store drops the cell's own. A dynamic
    ///   slot still raw at runtime took no extra owner and its store overwrites like a raw local.
    /// - A global symbol has no such extra owner: the helper consumed the symbol's, so the new
    ///   container is published with `Keep`, exactly as a container write-back publishes a
    ///   grown table. When nothing was shared the helper hands back the same pointer and the
    ///   symbol keeps its owner untouched.
    /// - A declared property arrives through an owning `PropGet` acquire, so the consumed owner
    ///   is that acquire's and the property store keeps retaining the new container and
    ///   releasing the old slot value; EIR's later release of the acquired value balances it.
    pub(super) fn store_back_after_consuming_split(
        &self,
        ctx: &mut FunctionContext<'_>,
        value: ValueId,
    ) -> Result<()> {
        match self {
            Self::Global { symbol, php_type } => emit_global_receiver_store_back(
                ctx,
                symbol,
                php_type,
                value,
                crate::codegen::lower_inst::local_stores::RefCellStorePrevious::Keep,
            ),
            _ => self.store_back_value(ctx, value),
        }
    }

    /// Publishes the receiver back using the PHP type EIR recorded for the receiver value.
    ///
    /// The convenience form for the mutating builtins whose receiver keeps its declared container
    /// type across the call, which is all of them: a copy-on-write split or a growth changes the
    /// address, never the element representation.
    pub(super) fn store_back_value(
        &self,
        ctx: &mut FunctionContext<'_>,
        value: ValueId,
    ) -> Result<()> {
        if matches!(self, Self::Opaque) {
            return Ok(());
        }
        let value_ty = ctx.value_php_type(value)?;
        self.store_back(ctx, value, &value_ty)
    }
}

/// Returns whether a receiver value is a plain borrowed `load_ref_cell` of its slot.
fn value_is_borrowed_ref_cell_load(ctx: &FunctionContext<'_>, value: ValueId) -> bool {
    ctx.function
        .value(value)
        .and_then(|value| match value.def {
            ValueDef::Instruction { inst, .. } => ctx.function.instruction(inst),
            _ => None,
        })
        .is_some_and(|inst| inst.op == Op::LoadRefCell)
}

/// Returns true when re-loading this receiver would stack a second owned container
/// ref on a value that already owns one, so the reload must swap owners instead.
///
/// Mirrors the arms of `coerce_loaded_local_to_result_type` that retain an owned
/// refcounted result: reading a Mixed slot as a container unboxes with an incref.
/// Any other coercion either keeps the storage shared or materializes a scalar,
/// so the ordinary reload path stays correct for it.
fn reload_coercion_swaps_owned_ref(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    slot: LocalSlotId,
    result_ty: &PhpType,
) -> Result<bool> {
    // The swap releases the value's current owner, so it is only sound when the IR
    // will release this value too: `release_value_if_owned` decrements MaybeOwned
    // values unconditionally, so an existing release proves the value physically
    // holds a ref on every path that reaches it. Without that evidence the swap
    // could drop a ref the first load never took.
    if !ctx.value_ownership(value)?.may_require_release() {
        return Ok(false);
    }
    if !ctx.function.instructions.iter().any(|inst| {
        inst.op == Op::Release && inst.operands.first().copied() == Some(value)
    }) {
        return Ok(false);
    }
    let source_ty = ctx.local_php_type(slot)?.codegen_repr();
    let result_ty = result_ty.codegen_repr();
    // Mirror the arms of coerce_loaded_local_to_result_type that retain an owned
    // refcounted result: reading a Mixed slot as a container unboxes with an incref.
    Ok(matches!(source_ty, PhpType::Mixed)
        && matches!(
            result_ty,
            PhpType::Array(_)
                | PhpType::AssocArray { .. }
                | PhpType::Callable
                | PhpType::Object(_)
                | PhpType::Iterable
        ))
}

/// Returns whether a ref-cell receiver load is the container its slot stores, unconverted.
///
/// Both the cell payload and a dynamic slot's raw storage must already have the receiver's
/// representation; otherwise the load may be a converted copy that only a store-back publishes.
fn ref_cell_load_is_stored_container(
    ctx: &FunctionContext<'_>,
    slot: LocalSlotId,
    value: ValueId,
) -> Result<bool> {
    let value_ty = ctx.value_php_type(value)?.codegen_repr();
    if !matches!(value_ty, PhpType::Array(_)) {
        return Ok(false);
    }
    Ok(ctx.ref_cell_payload_type(slot)?.codegen_repr() == value_ty
        && ctx.local_php_type(slot)?.codegen_repr() == value_ty)
}

/// Branches past a consuming split when the receiver array is already unique.
///
/// Mirrors the early exits of `__rt_array_ensure_unique`: a null pointer, the null-container
/// sentinel and a refcount of at most one all come back unchanged, so neither the split nor the
/// store-back has anything to do. Returns the label to place after the store-back.
fn branch_if_array_unique(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<String> {
    let unique = ctx.next_label("consuming_split_unique");
    let array_reg = abi::int_result_reg(ctx.emitter);
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(value, array_reg)?;
    // -- skip the split and its store-back when the array has no other owner --
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(                                            // a null array is already unique
                &format!("cbz {}, {}", array_reg, unique)
            );
            abi::emit_load_int_immediate(
                ctx.emitter,
                scratch,
                crate::codegen_support::sentinels::NULL_SENTINEL,
            );
            ctx.emitter.instruction(                                            // is this the null-container sentinel?
                &format!("cmp {}, {}", array_reg, scratch)
            );
            ctx.emitter.instruction(&format!("b.eq {}", unique));               // the sentinel has no header to split
            ctx.emitter.instruction(                                            // load the array refcount from its header
                &format!("ldr w10, [{}, #-12]", array_reg)
            );
            ctx.emitter.instruction("cmp w10, #1");                             // does anything besides the cell own it?
            ctx.emitter.instruction(&format!("b.ls {}", unique));               // a sole owner is mutated in place
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction(                                            // a null array is already unique
                &format!("test {}, {}", array_reg, array_reg)
            );
            ctx.emitter.instruction(&format!("je {}", unique));                 // skip the split for a null array
            abi::emit_load_int_immediate(
                ctx.emitter,
                scratch,
                crate::codegen_support::sentinels::NULL_SENTINEL,
            );
            ctx.emitter.instruction(                                            // is this the null-container sentinel?
                &format!("cmp {}, {}", array_reg, scratch)
            );
            ctx.emitter.instruction(&format!("je {}", unique));                 // the sentinel has no header to split
            ctx.emitter.instruction(                                            // load the array refcount from its header
                &format!("mov r10d, DWORD PTR [{} - 12]", array_reg)
            );
            ctx.emitter.instruction("cmp r10d, 1");                             // does anything besides the cell own it?
            ctx.emitter.instruction(&format!("jbe {}", unique));                // a sole owner is mutated in place
        }
    }
    Ok(unique)
}

/// Branches past the code that follows when a dynamic ref-cell slot is still raw at runtime.
///
/// Returns the label to place after the ref-cell-only code. The slot's representation flag is
/// non-zero once a reference binding promoted it, as `store_value_through_ref_cell_slot` reads it.
fn branch_if_raw_at_runtime(ctx: &mut FunctionContext<'_>, slot: LocalSlotId) -> Result<String> {
    let state_offset = ctx.ref_cell_state_offset(slot).ok_or_else(|| {
        CodegenIrError::invalid_module(format!(
            "dynamic ref-cell slot {} has no representation flag",
            slot.as_raw()
        ))
    })?;
    let raw = ctx.next_label("consuming_storeback_raw_slot");
    let state_reg = abi::secondary_scratch_reg(ctx.emitter);
    // -- skip the helper's extra owner while the slot is still raw at runtime --
    abi::load_at_offset(ctx.emitter, state_reg, state_offset);
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(                                            // a raw slot keeps its own owner
                &format!("cbz {}, {}", state_reg, raw)
            );
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction(                                            // test the slot's runtime representation flag
                &format!("test {}, {}", state_reg, state_reg)
            );
            ctx.emitter.instruction(&format!("je {}", raw));                    // a raw slot keeps its own owner
        }
    }
    Ok(raw)
}

/// Republishes a global-backed receiver only when a helper handed back a different cell.
///
/// The symbol already owns the cell the builtin mutated in place; storing the same pointer again
/// would change nothing, and retiring the "previous" occupant would free the very cell being
/// published. A replacement cell takes the symbol's owner slot; whether the old cell is released
/// here (`Retire`, the mutating builtins' convention) or was already dropped by the helper
/// (`Keep`, the element-write helpers' convention) is the caller's call — see
/// [`ReceiverPlace::store_back_container_writeback`].
fn emit_global_receiver_store_back(
    ctx: &mut FunctionContext<'_>,
    symbol: &str,
    php_type: &PhpType,
    value: ValueId,
    previous: crate::codegen::lower_inst::local_stores::RefCellStorePrevious,
) -> Result<()> {
    let unchanged = ctx.next_label("global_receiver_unchanged");
    let result_reg = abi::int_result_reg(ctx.emitter);
    let old_reg = abi::secondary_scratch_reg(ctx.emitter);
    let new_reg = abi::tertiary_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(value, new_reg)?;
    abi::emit_load_symbol_to_reg(ctx.emitter, old_reg, symbol, 0);
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {new_reg}, {old_reg}"));      // did the helper hand back the cell the symbol already owns?
            ctx.emitter.instruction(&format!("b.eq {unchanged}"));              // same cell: nothing to republish or retire
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {new_reg}, {old_reg}"));      // did the helper hand back the cell the symbol already owns?
            ctx.emitter.instruction(&format!("je {unchanged}"));                // same cell: nothing to republish or retire
        }
    }
    abi::emit_store_reg_to_symbol(ctx.emitter, new_reg, symbol, 0);
    if previous == crate::codegen::lower_inst::local_stores::RefCellStorePrevious::Retire {
        abi::emit_reg_move(ctx.emitter, result_reg, old_reg);
        abi::emit_decref_if_refcounted(ctx.emitter, &php_type.codegen_repr());
    }
    ctx.emitter.label(&unchanged);
    Ok(())
}

/// Finds a declared property behind the direct sort path's transparent value transitions.
///
/// `Acquire` owns the borrowed property payload during conversion, `Borrow` and `Move` preserve
/// the same value identity, and `ArrayToHash` changes only its physical representation. None
/// changes the PHP lvalue that must receive the final COW pointer, so they are peeled until the
/// originating `PropGet` is reached.
fn direct_property_receiver(
    ctx: &FunctionContext<'_>,
    mut value: ValueId,
) -> Result<Option<(ValueId, super::objects::PropertySlot)>> {
    loop {
        let Some(value_ref) = ctx.function.value(value) else {
            return Err(CodegenIrError::missing_entry("value", value.as_raw()));
        };
        let ValueDef::Instruction { inst, .. } = value_ref.def else {
            return Ok(None);
        };
        let Some(inst_ref) = ctx.function.instruction(inst) else {
            return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
        };
        match inst_ref.op {
            Op::Acquire | Op::Borrow | Op::Move | Op::ArrayToHash => {
                let Some(source) = inst_ref.operands.first().copied() else {
                    return Ok(None);
                };
                value = source;
            }
            Op::PropGet => {
                let Some(object) = inst_ref.operands.first().copied() else {
                    return Ok(None);
                };
                let Ok(slot) =
                    super::objects::resolve_mutated_container_property(ctx, object, inst_ref)
                else {
                    return Ok(None);
                };
                return Ok(Some((object, slot)));
            }
            _ => return Ok(None),
        }
    }
}
