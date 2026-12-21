//! Purpose:
//! Provides the checked construction API for hand-built and lowered EIR.
//!
//! Called from:
//! - AST-to-EIR lowering and IR construction tests.
//!
//! Key details:
//! - The builder assigns value/instruction IDs, prevents emission after a
//!   terminator, and stores conservative effects at instruction creation time.

use crate::ir::block::{BasicBlock, BlockId, Terminator};
use crate::ir::effects::Effects;
use crate::ir::function::{Function, LocalKind, LocalSlotId};
use crate::ir::instr::{Immediate, InstId, Instruction, Op};
use crate::ir::types::IrType;
use crate::ir::value::{Ownership, Value, ValueDef, ValueId};
use crate::span::Span;
use crate::types::PhpType;

/// Mutator API for constructing one EIR function.
pub struct Builder<'f> {
    func: &'f mut Function,
    current: Option<BlockId>,
}

impl<'f> Builder<'f> {
    /// Creates a builder over the provided function.
    pub fn new(func: &'f mut Function) -> Self {
        Self {
            func,
            current: None,
        }
    }

    /// Borrows the function being built.
    ///
    /// Lowering reads `attribute_names` through this to recognise an
    /// `#[Export]`ed function and switch its string-return ownership contract.
    /// The scoping is exact for free: a closure is lowered into its own
    /// `Function`, which never carries the enclosing function's attributes.
    pub fn function(&self) -> &Function {
        self.func
    }

    /// Sets the function entry block.
    pub fn set_entry(&mut self, block: BlockId) {
        self.assert_block_exists(block);
        self.func.entry = block;
    }

    /// Creates a block with an auto-generated `bbN` name and typed parameters.
    pub fn create_block_with_params(&mut self, params: Vec<(IrType, PhpType)>) -> BlockId {
        let name = format!("bb{}", self.func.blocks.len());
        self.create_named_block(name, params)
    }

    /// Creates a block with the requested display name and typed parameters.
    pub fn create_named_block(
        &mut self,
        name: impl Into<String>,
        params: Vec<(IrType, PhpType)>,
    ) -> BlockId {
        let block_id = BlockId::from_raw(self.func.blocks.len() as u32);
        let mut param_values = Vec::with_capacity(params.len());
        for (index, (ir_type, php_type)) in params.into_iter().enumerate() {
            let value_id = ValueId::from_raw(self.func.values.len() as u32);
            self.func.values.push(Value {
                ir_type,
                php_type: php_type.clone(),
                def: ValueDef::BlockParam {
                    block: block_id,
                    index: index as u16,
                },
                ownership: Ownership::for_php_type(&php_type),
            });
            param_values.push(value_id);
        }
        self.func
            .blocks
            .push(BasicBlock::new(block_id, name.into(), param_values));
        block_id
    }

    /// Seeds an integer local slot with a constant at the end of the function's entry block.
    ///
    /// This is the one sanctioned way to add function-wide slot initialization after the
    /// entry block has been terminated. Ordinary `emit` refuses to append to a terminated
    /// block, but a block's terminator is stored beside its instruction list rather than
    /// inside it, so appending here still lands before the branch — and therefore
    /// dominates every later use, which is exactly what a slot seed needs.
    ///
    /// Lowering needs it because a hidden slot can be discovered arbitrarily deep in the
    /// body (the internal-array-pointer cursor is created at the first `key`/`next`/…
    /// call) while its initial value must not be re-applied on every loop iteration.
    ///
    /// Both emitted instructions are `NonHeap`, so no ownership or cleanup bookkeeping is
    /// disturbed by placing them out of lowering order.
    pub fn seed_entry_int_local(&mut self, slot: LocalSlotId, value: i64) {
        let entry = self.func.entry;
        let block_index = entry.as_raw() as usize;

        let const_inst = InstId::from_raw(self.func.instructions.len() as u32);
        let const_value = ValueId::from_raw(self.func.values.len() as u32);
        self.func.values.push(Value {
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            def: ValueDef::Instruction {
                block: entry,
                index: self.func.blocks[block_index].instructions.len() as u32,
                inst: const_inst,
            },
            ownership: Ownership::NonHeap,
        });
        self.func.instructions.push(Instruction::new(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(value)),
            Some(const_value),
            IrType::I64,
            PhpType::Int,
            Ownership::NonHeap,
            Op::ConstI64.default_effects(),
            None,
        ));
        self.func.blocks[block_index].instructions.push(const_inst);

        let store_inst = InstId::from_raw(self.func.instructions.len() as u32);
        self.func.instructions.push(Instruction::new(
            Op::StoreLocal,
            vec![const_value],
            Some(Immediate::LocalSlot(slot)),
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            Op::StoreLocal.default_effects(),
            None,
        ));
        self.func.blocks[block_index].instructions.push(store_inst);
    }

    /// Moves the insertion cursor to the end of a block.
    pub fn position_at_end(&mut self, block: BlockId) {
        self.assert_block_exists(block);
        self.current = Some(block);
    }

    /// Moves new ownership preparation and records before an already lowered operand window.
    /// Their operands precede the window or belong to the moved tail; refresh SSA positions.
    pub fn move_trailing_instructions(
        &mut self, source: BlockId, start: usize, target: BlockId, position: usize,
    ) {
        let moved = self.func.blocks[source.as_raw() as usize].instructions.split_off(start);
        self.func.blocks[target.as_raw() as usize].instructions.splice(position..position, moved);
        // Removing a tail leaves prior source positions intact; refresh the target suffix.
        for (index, id) in self.func.blocks[target.as_raw() as usize].instructions.iter().copied().enumerate().skip(position) {
            if let Some(value) = self.func.instructions[id.as_raw() as usize].result {
                self.func.values[value.as_raw() as usize].def = ValueDef::Instruction {
                    block: target, index: index as u32, inst: id,
                };
            }
        }
    }

    /// Returns one block parameter value by index.
    pub fn block_param(&self, block: BlockId, index: usize) -> ValueId {
        self.func.blocks[block.as_raw() as usize].params[index]
    }

    /// Adds a local slot to the function being built.
    pub fn add_local(
        &mut self,
        name: Option<String>,
        ir_type: IrType,
        php_type: PhpType,
        kind: LocalKind,
    ) -> LocalSlotId {
        self.func.add_local(name, ir_type, php_type, kind)
    }

    /// Widens an existing local slot so its frame storage can hold the incoming PHP type.
    pub fn widen_local_storage_type(&mut self, slot: LocalSlotId, php_type: PhpType) {
        let local = &mut self.func.locals[slot.as_raw() as usize];
        let storage_type = widened_slot_storage_type(local.kind, &local.php_type, &php_type);
        local.ir_type = local_storage_ir_type(&storage_type);
        local.php_type = storage_type;
    }

    /// Returns the storage type a slot WOULD have after widening with `php_type`, unchanged.
    ///
    /// The store lowering decides whether a slot needs a release from the widened type but
    /// emits that release before the widening lands, so the release is still analysed against
    /// what the slot currently holds.
    pub fn widened_local_php_type(&self, slot: LocalSlotId, php_type: &PhpType) -> PhpType {
        let local = &self.func.locals[slot.as_raw() as usize];
        widened_slot_storage_type(local.kind, &local.php_type, php_type)
    }

    /// Returns the current frame storage PHP type for a local slot.
    pub fn local_php_type(&self, slot: LocalSlotId) -> PhpType {
        self.func.locals[slot.as_raw() as usize].php_type.clone()
    }

    /// Associates a PHP name with its hidden reference-cell lease, independently of flow facts.
    pub(crate) fn set_local_ref_cell_owner(&mut self, slot: LocalSlotId, owner: LocalSlotId) {
        self.func.locals[slot.as_raw() as usize].ref_cell_owner = Some(owner);
    }

    /// Marks a managed cell lease as a pending argument binding that a native parameter may adopt.
    pub(crate) fn mark_reference_argument_owner(&mut self, slot: LocalSlotId) {
        self.func.locals[slot.as_raw() as usize].is_reference_argument_owner = true;
    }

    /// Neutralizes deferred `release_local_slot` ops whose slot never widened to
    /// lifetime-tracked storage.
    ///
    /// Lowering emits `release_local_slot` before overwriting initialized storage,
    /// even when it currently looks scalar. A later store or eval synchronization
    /// can widen storage for the entire frame, including earlier assignments.
    /// Once the whole body is lowered the final storage types are known, so ops
    /// guarding slots that stayed
    /// untracked are rewritten to `nop`s. This keeps scalar slots eligible for
    /// dead-store elimination and load forwarding, which conservatively exclude
    /// any slot named by an unknown op.
    pub fn prune_untracked_release_local_slot_ops(&mut self) {
        for inst in &mut self.func.instructions {
            if inst.op != Op::ReleaseLocalSlot {
                continue;
            }
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
                continue;
            };
            let storage_type = &self.func.locals[slot.as_raw() as usize].php_type;
            if Ownership::php_type_needs_lifetime_tracking(storage_type) {
                continue;
            }
            // The slot's final storage is a plain scalar: the deferred release
            // can never free anything, so erase it instead of shipping a no-op
            // that pessimizes slot analyses in later passes.
            inst.op = Op::Nop;
            inst.immediate = None;
            inst.effects = Op::Nop.default_effects();
        }
    }

    /// Aligns cleanup-only loads with the final storage type of their local slot.
    pub fn repair_owned_local_cleanup_load_types(&mut self) {
        let repairs = self.func.values.iter().enumerate().filter_map(|(raw, value)| {
            if value.ownership != Ownership::Owned { return None; }
            let ValueDef::Instruction { inst, .. } = value.def else { return None; };
            let instruction = self.func.instructions.get(inst.as_raw() as usize)?;
            if !matches!(instruction.op, Op::LoadLocal | Op::LoadStaticLocal | Op::LoadRefCell) {
                return None;
            }
            let Some(Immediate::LocalSlot(slot)) = instruction.immediate else { return None; };
            let local = self.func.locals.get(slot.as_raw() as usize)?;
            if value.ir_type == local.ir_type && value.php_type == local.php_type { return None; }
            let value_id = ValueId::from_raw(raw as u32);
            value_is_used_only_by_release(&self.func, value_id)
                .then(|| (value_id, inst, local.ir_type, local.php_type.clone()))
        }).collect::<Vec<_>>();
        for (value_id, inst_id, ir_type, php_type) in repairs {
            let value = &mut self.func.values[value_id.as_raw() as usize];
            value.ir_type = ir_type;
            value.php_type = php_type.clone();
            let instruction = &mut self.func.instructions[inst_id.as_raw() as usize];
            instruction.result_type = ir_type;
            instruction.result_php_type = php_type;
        }
    }

    /// Neutralizes deferred releases for local loads that stayed borrowed.
    ///
    /// Lowering cannot know whether a later source-order store will widen a local's
    /// final frame storage to Mixed. It therefore emits releases for concrete heap
    /// loads provisionally. Once all stores are known, keep releases for owned
    /// coercions, including concrete-to-Mixed boxing and Mixed-to-concrete unboxing.
    /// Same-storage Callable and Mixed captures only borrow their local: releasing
    /// the view would cancel the descriptor's retain and leave a dangling capture.
    pub fn prune_borrowed_local_load_release_ops(&mut self) {
        let mut prune = Vec::new();
        for (index, inst) in self.func.instructions.iter().enumerate() {
            if !matches!(inst.op, Op::Release | Op::ReleaseUnlessAliases) {
                continue;
            }
            let Some(source) = inst.operands.first().copied() else {
                continue;
            };
            let Some(value) = self.func.values.get(source.as_raw() as usize) else {
                continue;
            };
            if value.ownership == Ownership::Owned {
                continue;
            }
            let ValueDef::Instruction { inst: source_inst, .. } = value.def else {
                continue;
            };
            let Some(source_inst) = self.func.instructions.get(source_inst.as_raw() as usize) else {
                continue;
            };
            if !matches!(source_inst.op, Op::LoadLocal | Op::LoadStaticLocal | Op::LoadRefCell) {
                continue;
            }
            let Some(Immediate::LocalSlot(slot)) = source_inst.immediate else {
                continue;
            };
            let Some(local) = self.func.locals.get(slot.as_raw() as usize) else {
                continue;
            };
            if !matches!(local.kind, LocalKind::PhpLocal | LocalKind::StaticLocal) {
                continue;
            }
            if !Ownership::php_type_needs_lifetime_tracking(&value.php_type) {
                continue;
            }
            if local_load_coercion_owns_result(&local.php_type, &value.php_type) {
                continue;
            }
            prune.push(index);
        }
        for index in prune {
            let inst = &mut self.func.instructions[index];
            inst.op = Op::Nop;
            inst.operands.clear();
            inst.immediate = None;
            inst.effects = Op::Nop.default_effects();
        }
    }

    /// Neutralizes exception guards for provisional local owners that stayed borrowed.
    ///
    /// Concrete container loads are treated as possible owners until every store has fixed the
    /// slot representation. If the slot remains concrete, the frame still owns that value and an
    /// unwind guard would consume the frame's reference. Guard-chain anchors are rewired before
    /// the matching guard and unguard operations are erased.
    pub fn prune_borrowed_local_load_guard_ops(&mut self) {
        let mut prune = Vec::new();
        for (index, inst) in self.func.instructions.iter().enumerate() {
            if inst.immediate
                != Some(Immediate::RuntimeCall(
                    crate::ir::RuntimeCallTarget::ExceptionGuardOwned,
                ))
            {
                continue;
            }
            let (Some(source), Some(_anchor), Some(token)) = (
                inst.operands.first().copied(),
                inst.operands.get(1).copied(),
                inst.result,
            ) else {
                continue;
            };
            let Some(value) = self.func.values.get(source.as_raw() as usize) else {
                continue;
            };
            if value.ownership == Ownership::Owned {
                continue;
            }
            let ValueDef::Instruction { inst: source_inst, .. } = value.def else {
                continue;
            };
            let Some(source_inst) = self.func.instructions.get(source_inst.as_raw() as usize) else {
                continue;
            };
            if !matches!(source_inst.op, Op::LoadLocal | Op::LoadStaticLocal | Op::LoadRefCell) {
                continue;
            }
            let Some(Immediate::LocalSlot(slot)) = source_inst.immediate else {
                continue;
            };
            let Some(local) = self.func.locals.get(slot.as_raw() as usize) else {
                continue;
            };
            if !matches!(local.kind, LocalKind::PhpLocal | LocalKind::StaticLocal)
                || !local_load_release_is_deferred_candidate(&value.php_type)
                || local_load_requires_owned_mixed_unbox(&local.php_type, &value.php_type)
                || !guard_token_has_only_chain_uses(self.func, token)
            {
                continue;
            }
            prune.push((index, token));
        }

        for (guard_index, token) in prune {
            let Some(anchor) = self.func.instructions[guard_index].operands.get(1).copied() else {
                continue;
            };
            for inst in &mut self.func.instructions {
                if inst.immediate
                    == Some(Immediate::RuntimeCall(
                        crate::ir::RuntimeCallTarget::ExceptionGuardOwned,
                    ))
                    && inst.operands.get(1).copied() == Some(token)
                {
                    inst.operands[1] = anchor;
                }
                if inst.immediate
                    == Some(Immediate::RuntimeCall(
                        crate::ir::RuntimeCallTarget::ExceptionUnguardOwned,
                    ))
                    && inst.operands.first().copied() == Some(token)
                {
                    neutralize_instruction(inst);
                }
            }
            neutralize_instruction(&mut self.func.instructions[guard_index]);
        }
    }

    /// Returns the semantic role of a local slot.
    pub fn local_kind(&self, slot: LocalSlotId) -> LocalKind {
        self.func.locals[slot.as_raw() as usize].kind
    }

    /// Overwrites the semantic role of a local slot.
    ///
    /// Used when a by-value closure capture is reassigned: its slot transitions
    /// `ClosureCapture` -> `PhpLocal` so subsequent stores release the prior owned
    /// value and the backends treat it as an owned local (see `store_local`).
    pub fn set_local_kind(&mut self, slot: LocalSlotId, kind: LocalKind) {
        self.func.locals[slot.as_raw() as usize].kind = kind;
    }

    /// Records a by-value closure-capture slot as reassigned by the function body.
    ///
    /// Not a substitute for `slot_has_store_local`: this marks only a capture's first
    /// reassignment through `store_local`, not every `Op::StoreLocal` to the slot.
    ///
    /// The recorded slot now owns its stored value (no longer a descriptor borrow),
    /// so the native and WASM exit epilogues release it unless it is returned.
    pub fn mark_reassigned_capture_slot(&mut self, slot: LocalSlotId) {
        self.func.reassigned_capture_slots.insert(slot);
    }

    /// Returns the storage type for a value already emitted in this function.
    pub fn value_type(&self, value: ValueId) -> IrType {
        self.func.values[value.as_raw() as usize].ir_type
    }

    /// Returns the PHP type metadata for a value already emitted in this function.
    pub fn value_php_type(&self, value: ValueId) -> PhpType {
        self.func.values[value.as_raw() as usize].php_type.clone()
    }

    /// Returns the ownership state for a value already emitted in this function.
    pub fn value_ownership(&self, value: ValueId) -> Ownership {
        self.func.values[value.as_raw() as usize].ownership
    }

    /// Returns the number of SSA values currently emitted in this function.
    pub fn value_count(&self) -> usize {
        self.func.values.len()
    }

    /// Updates one result value's ownership on both value and instruction metadata.
    pub fn set_value_ownership(&mut self, value: ValueId, ownership: Ownership) {
        let value_index = value.as_raw() as usize;
        let def = self.func.values[value_index].def;
        self.func.values[value_index].ownership = ownership;
        if let ValueDef::Instruction { inst, .. } = def {
            self.func.instructions[inst.as_raw() as usize].result_ownership = ownership;
        }
    }

    /// Records the provenance of the instruction that produced `value`.
    pub(crate) fn set_value_origin(&mut self, value: ValueId, origin: crate::ir::PassOrigin) {
        if let ValueDef::Instruction { inst, .. } = self.func.values[value.as_raw() as usize].def {
            self.func.instructions[inst.as_raw() as usize].origin = Some(origin);
        }
    }

    /// Refines a fresh object receiver's class metadata without altering storage or ownership.
    pub(crate) fn set_object_value_class(&mut self, value: ValueId, class: String) {
        let entry = &mut self.func.values[value.as_raw() as usize];
        assert!(matches!(entry.php_type, PhpType::Object(_)));
        let php_type = PhpType::Object(class);
        entry.php_type = php_type.clone();
        if let ValueDef::Instruction { inst, .. } = entry.def {
            self.func.instructions[inst.as_raw() as usize].result_php_type = php_type;
        }
    }

    /// Returns the opcode that produced an instruction-defined value, if available.
    pub fn value_defining_op(&self, value: ValueId) -> Option<Op> {
        self.value_defining_instruction(value).map(|inst| inst.op)
    }

    /// Returns the instruction that produced an instruction-defined value, if available.
    pub fn value_defining_instruction(&self, value: ValueId) -> Option<&Instruction> {
        let value = self.func.values.get(value.as_raw() as usize)?;
        let ValueDef::Instruction { inst, .. } = value.def else {
            return None;
        };
        self.func.instructions.get(inst.as_raw() as usize)
    }

    /// Returns true when `slot` is a READ-ONLY trailing closure-capture parameter slot.
    ///
    /// A closure function appends its capture parameters after the visible user
    /// parameters (the last `closure_capture_count` entries of `params`). A local slot
    /// backs a capture parameter when the enclosing function is a closure and the slot's
    /// name matches one of those trailing capture-parameter names.
    ///
    /// The read-only guard is essential: a capture that is REASSIGNED inside the body
    /// (`$cap = newValue(); return $cap;`) is no longer borrowed from the descriptor —
    /// `store_local` already emitted an `acquire_if_refcounted` into the slot and the
    /// normal owned-local return-transfer path balances it. Adding Edit 1's
    /// borrow-promoting acquire on top would double-count the refcount and corrupt
    /// memory on a future `release`. Only captures whose slot is never written by
    /// `Op::StoreLocal` in the body are still descriptor-borrows that need the extra
    /// incref on return.
    pub(crate) fn slot_is_closure_capture(&self, slot: LocalSlotId) -> bool {
        if !self.func.flags.is_closure || self.func.flags.closure_capture_count == 0 {
            return false;
        }
        let Some(local) = self.func.locals.get(slot.as_raw() as usize) else {
            return false;
        };
        let Some(name) = local.name.as_deref() else {
            return false;
        };
        let start = self
            .func
            .params
            .len()
            .saturating_sub(self.func.flags.closure_capture_count);
        let is_capture_param = self.func.params[start..]
            .iter()
            .any(|param| param.name == name);
        is_capture_param && !slot_has_store_local(self.func, slot)
    }

    /// Returns the current insertion block when one is selected.
    pub fn insertion_block(&self) -> Option<BlockId> {
        self.current
    }

    /// Clones the entire function body so a speculative lowering can be undone exactly.
    ///
    /// A length-truncation rollback would be unsound: the function tables are append-only for
    /// *new* entries, but lowering also MUTATES existing ones — `widen_local_storage_type`
    /// rewrites a `LocalSlot`'s `php_type`/`ir_type` in place, and `terminate` writes a
    /// terminator into a block that already existed. Only a wholesale clone restores both the
    /// tables' lengths and the contents of the entries that survived.
    pub fn snapshot_function(&self) -> Function {
        self.func.clone()
    }

    /// Restores a function body captured by `snapshot_function`, discarding everything emitted
    /// since. The insertion cursor is restored separately by `restore_insertion_cursor`, because
    /// a caller may want to resume at a different block than the one that was current.
    pub fn restore_function(&mut self, function: Function) {
        *self.func = function;
    }

    /// Restores the insertion cursor recorded alongside a function snapshot.
    pub fn restore_insertion_cursor(&mut self, block: Option<BlockId>) {
        if let Some(block) = block {
            self.assert_block_exists(block);
        }
        self.current = block;
    }

    /// Returns true when the selected block already has a terminator.
    pub fn insertion_block_is_terminated(&self) -> bool {
        self.current
            .map(|block| self.func.blocks[block.as_raw() as usize].terminator.is_some())
            .unwrap_or(false)
    }

    /// Writes the terminator for the current block.
    pub fn terminate(&mut self, term: Terminator) {
        let block = self.current_block();
        let block = self.func.block_mut(block).expect("current block exists");
        assert!(
            block.terminator.is_none(),
            "attempted to replace an existing EIR terminator"
        );
        block.terminator = Some(term);
    }

    /// Emits an instruction using the opcode's default effect set.
    pub fn emit(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        result_type: IrType,
        result_php_type: PhpType,
        result_ownership: Ownership,
    ) -> Option<ValueId> {
        self.emit_with_effects(
            op,
            operands,
            immediate,
            result_type,
            result_php_type,
            result_ownership,
            op.default_effects(),
            None,
        )
    }

    /// Emits an instruction using explicitly supplied effects and optional source span.
    #[allow(clippy::too_many_arguments)]
    pub fn emit_with_effects(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        result_type: IrType,
        result_php_type: PhpType,
        result_ownership: Ownership,
        effects: Effects,
        span: Option<Span>,
    ) -> Option<ValueId> {
        let block_id = self.current_block();
        self.assert_can_append(block_id);
        for operand in &operands {
            self.assert_value_exists(*operand);
        }

        let inst_id = InstId::from_raw(self.func.instructions.len() as u32);
        let block_index = block_id.as_raw() as usize;
        let inst_index_in_block = self.func.blocks[block_index].instructions.len() as u32;
        let result = if result_type.is_void() {
            None
        } else {
            let value_id = ValueId::from_raw(self.func.values.len() as u32);
            self.func.values.push(Value {
                ir_type: result_type,
                php_type: result_php_type.clone(),
                def: ValueDef::Instruction {
                    block: block_id,
                    index: inst_index_in_block,
                    inst: inst_id,
                },
                ownership: result_ownership,
            });
            Some(value_id)
        };

        self.func.instructions.push(Instruction::new(
            op,
            operands,
            immediate,
            result,
            result_type,
            result_php_type,
            result_ownership,
            effects,
            span,
        ));
        self.func.blocks[block_index].instructions.push(inst_id);
        result
    }

    /// Emits an `i64` integer constant.
    pub fn emit_const_i64(&mut self, value: i64) -> ValueId {
        self.emit(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(value)),
            IrType::I64,
            PhpType::Int,
            Ownership::NonHeap,
        )
        .expect("const_i64 produces a value")
    }

    /// Emits a boolean constant as an `I64` PHP bool value.
    pub fn emit_const_bool(&mut self, value: bool) -> ValueId {
        self.emit(
            Op::ConstBool,
            Vec::new(),
            Some(Immediate::Bool(value)),
            IrType::I64,
            PhpType::Bool,
            Ownership::NonHeap,
        )
        .expect("const_bool produces a value")
    }

    /// Emits a floating-point constant.
    pub fn emit_const_f64(&mut self, value: f64) -> ValueId {
        self.emit(
            Op::ConstF64,
            Vec::new(),
            Some(Immediate::F64(value)),
            IrType::F64,
            PhpType::Float,
            Ownership::NonHeap,
        )
        .expect("const_f64 produces a value")
    }

    /// Emits a static string literal by data-pool identifier.
    pub fn emit_const_str(&mut self, data_id: crate::ir::module::DataId) -> ValueId {
        self.emit(
            Op::ConstStr,
            Vec::new(),
            Some(Immediate::Data(data_id)),
            IrType::Str,
            PhpType::Str,
            Ownership::Persistent,
        )
        .expect("const_str produces a value")
    }

    /// Emits a null sentinel as an integer storage value.
    pub fn emit_const_null(&mut self) -> ValueId {
        self.emit(
            Op::ConstNull,
            Vec::new(),
            None,
            IrType::I64,
            PhpType::Void,
            Ownership::NonHeap,
        )
        .expect("const_null produces a value")
    }

    /// Emits integer addition.
    pub fn emit_iadd(&mut self, lhs: ValueId, rhs: ValueId) -> ValueId {
        self.emit(
            Op::IAdd,
            vec![lhs, rhs],
            None,
            IrType::I64,
            PhpType::Int,
            Ownership::NonHeap,
        )
        .expect("iadd produces a value")
    }

    /// Emits a local slot load.
    pub fn emit_load_local(
        &mut self,
        slot: crate::ir::function::LocalSlotId,
        ir_type: IrType,
        php_type: PhpType,
    ) -> ValueId {
        let ownership = Ownership::for_php_type(&php_type);
        self.emit(
            Op::LoadLocal,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            ir_type,
            php_type,
            ownership,
        )
        .expect("load_local produces a value")
    }

    /// Emits a local slot store.
    pub fn emit_store_local(&mut self, slot: crate::ir::function::LocalSlotId, value: ValueId) {
        let _ = self.emit(
            Op::StoreLocal,
            vec![value],
            Some(Immediate::LocalSlot(slot)),
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
    }

    /// Returns the current block or panics if no insertion point is active.
    fn current_block(&self) -> BlockId {
        self.current.expect("no EIR block selected for insertion")
    }

    /// Panics if the block identifier does not belong to this function.
    fn assert_block_exists(&self, block: BlockId) {
        assert!(
            (block.as_raw() as usize) < self.func.blocks.len(),
            "unknown EIR block {}",
            block.as_raw()
        );
    }

    /// Panics if the value identifier does not belong to this function.
    fn assert_value_exists(&self, value: ValueId) {
        assert!(
            (value.as_raw() as usize) < self.func.values.len(),
            "unknown EIR value {}",
            value.as_raw()
        );
    }

    /// Panics if an instruction is appended after the current block terminator.
    fn assert_can_append(&self, block: BlockId) {
        let block = &self.func.blocks[block.as_raw() as usize];
        assert!(
            block.terminator.is_none(),
            "attempted to emit an EIR instruction after a terminator in {} / {} ({:?})\n{}",
            self.func.name, block.name, block.terminator,
            std::backtrace::Backtrace::force_capture(),
        );
    }
}

/// Returns true when `slot` is the target of at least one `Op::StoreLocal` instruction in `func`.
///
/// Used by `slot_is_closure_capture` as a read-only guard: a capture slot that is written
/// inside the closure body has already been rebalanced by `store_local`'s
/// `acquire_if_refcounted`; emitting an additional borrow-promoting acquire on return
/// would double-count the refcount. Mirrors `local_slot_has_store` in
/// `src/codegen_ir/frame.rs`.
///
/// This stays a scan rather than a read of `Function::reassigned_capture_slots`: that set is
/// filled only by the first reassignment of a by-value capture through `store_local`'s
/// capture demotion (`mark_reassigned_capture_slot`), while this question is about ANY
/// `Op::StoreLocal` to the slot, including the other lowering paths that emit one directly.
/// The two do not always agree, so neither can stand in for the other.
fn slot_has_store_local(func: &Function, slot: LocalSlotId) -> bool {
    func.instructions.iter().any(|inst| {
        inst.op == Op::StoreLocal
            && matches!(inst.immediate, Some(Immediate::LocalSlot(candidate)) if candidate == slot)
    })
}

/// Returns the frame storage a local slot of `kind` needs to hold both observed types.
///
/// A PHP local that holds `null`, packed record addresses and pointers at different points keeps
/// one pointer word (see `pointer_word_storage`); every other combination, and every other slot
/// role, widens through `widened_local_storage_type`.
fn widened_slot_storage_type(kind: LocalKind, current: &PhpType, incoming: &PhpType) -> PhpType {
    if kind == LocalKind::PhpLocal {
        if let Some(pointer) =
            pointer_word_storage(&current.codegen_repr(), &incoming.codegen_repr())
        {
            return pointer;
        }
    }
    widened_local_storage_type(current, incoming)
}

/// Returns the pointer word shared by a mix of `null`, packed record addresses and pointers.
///
/// A `?ptr<T>` is one raw pointer word where address 0 is PHP null (decision for task 6da89f60),
/// and a packed record address is the word a `ptr<T>` holds, so a local that receives any mix of
/// them stays one pointer word instead of widening to boxed `mixed`. Codegen writes a `null`
/// stored into such a slot as address 0, and reads the slot back as the null sentinel where
/// lowering knows the local holds `null`. Two pointer targets merge through
/// `merge_local_pointer_targets`. Returns `None` for two equal types (which keep their own
/// storage) and unless both sides are one of these shapes with at least one of them not `null`.
fn pointer_word_storage(current: &PhpType, incoming: &PhpType) -> Option<PhpType> {
    /// Splits a storage shape into its pointer word (`None` for `null`), or `None` otherwise.
    fn pointer_word(ty: &PhpType) -> Option<Option<PhpType>> {
        match ty {
            PhpType::Void | PhpType::Never => Some(None),
            PhpType::Pointer(_) => Some(Some(ty.clone())),
            PhpType::Packed(class) => Some(Some(PhpType::Pointer(Some(class.clone())))),
            _ => None,
        }
    }
    if current == incoming {
        return None;
    }
    match (pointer_word(current)?, pointer_word(incoming)?) {
        (None, None) => None,
        (Some(pointer), None) | (None, Some(pointer)) => Some(pointer),
        (Some(left), Some(right)) => {
            Some(crate::types::merge_local_pointer_targets(&left, &right))
        }
    }
}

/// Returns the local frame PHP representation that can store both observed types.
fn widened_local_storage_type(current: &PhpType, incoming: &PhpType) -> PhpType {
    let current = current.codegen_repr();
    let incoming = incoming.codegen_repr();
    if current == incoming {
        return current;
    }
    match (&current, &incoming) {
        (current, PhpType::Void | PhpType::Never) if local_storage_can_hold_null(current) => {
            current.clone()
        }
        (PhpType::Array(_), PhpType::Array(_)) => incoming,
        (PhpType::AssocArray { .. }, PhpType::AssocArray { .. }) => incoming,
        // Both PHP array layouts share one container word, and a null/void binding stores the
        // zero word. Keeping the incoming container type instead of boxing Mixed lets a loop's
        // next iteration read the container it published as a plain pointer.
        (PhpType::Void | PhpType::Never, PhpType::Array(_) | PhpType::AssocArray { .. }) => {
            incoming
        }
        (
            PhpType::Int | PhpType::Bool | PhpType::Void | PhpType::Never,
            PhpType::Int | PhpType::Bool | PhpType::Void | PhpType::Never,
        ) => incoming,
        // A nullable tagged cell (`?int`) is one `{payload, tag}` pair. A concrete int, bool or
        // null value stored into it converts to that pair, and the cell keeps its tagged layout
        // when a concrete value is stored back into it. The by-reference promotion at a
        // `?int &$v` call boundary relies on both directions: the local's earlier stores become
        // tagged stores, and later assignments keep feeding the same cell.
        (PhpType::Int | PhpType::Bool | PhpType::Void | PhpType::Never, PhpType::TaggedScalar) => {
            incoming
        }
        (PhpType::TaggedScalar, PhpType::Int | PhpType::Bool | PhpType::Void | PhpType::Never) => {
            current.clone()
        }
        _ => PhpType::Mixed,
    }
}

/// Returns whether a local load borrows the same physical storage without a coercion.
///
/// Indexed arrays and associative hashes are both one-word container pointers. A flow-local
/// `ArrayToHash` conversion can therefore keep the established frame slot while later loads use
/// the associative logical type; cleanup remains safe because array decref dispatches by heap kind.
/// Pointers and packed record addresses are one raw address word too, so a pointer-word slot
/// (see `pointer_word_storage`) reads as a record address or as another pointer type as is.
/// Object class/interface names likewise refine the checked view of the same object pointer.
///
/// Codegen consumes this predicate too, so its no-coercion path and EIR release
/// pruning cannot classify an ordinary borrowed local view differently.
pub(crate) fn local_load_types_share_storage(source_ty: &PhpType, result_ty: &PhpType) -> bool {
    if source_ty == result_ty {
        return true;
    }
    matches!(
        (source_ty, result_ty),
        (
            PhpType::Int | PhpType::Bool | PhpType::Void | PhpType::Never,
            PhpType::Int | PhpType::Bool | PhpType::Void | PhpType::Never
        ) | (PhpType::Array(_), PhpType::Array(_))
            | (PhpType::AssocArray { .. }, PhpType::AssocArray { .. })
            | (PhpType::Array(_), PhpType::AssocArray { .. })
            | (PhpType::AssocArray { .. }, PhpType::Array(_))
            | (PhpType::Object(_), PhpType::Object(_))
            | (PhpType::Pointer(_), PhpType::Pointer(_) | PhpType::Packed(_))
            | (PhpType::Packed(_), PhpType::Pointer(_))
    )
}

/// Keeps releases for owned local-load conversions, not borrowed same-storage views.
///
/// Scalar casts produce no heap owner. The remaining accepted conversions either
/// unbox and retain a Mixed payload, copy a string, or allocate a fresh Mixed box.
/// Unknown conversions conservatively keep their release and remain codegen errors.
pub(crate) fn local_load_coercion_owns_result(storage_type: &PhpType, result_type: &PhpType) -> bool {
    let storage_type = storage_type.codegen_repr();
    let result_type = result_type.codegen_repr();
    if local_load_types_share_storage(&storage_type, &result_type) {
        return false;
    }
    !matches!(
        (&storage_type, &result_type),
        (PhpType::Mixed, PhpType::Int | PhpType::Bool | PhpType::Float | PhpType::Void)
            | (_, PhpType::TaggedScalar)
    )
}

/// Identifies local payloads whose release can be deferred to frame cleanup.
fn local_load_release_is_deferred_candidate(result_type: &PhpType) -> bool {
    matches!(result_type.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_) | PhpType::Iterable)
}

/// Mixed unboxing retains an independent owner that must be released at its use site.
fn local_load_requires_owned_mixed_unbox(storage_type: &PhpType, result_type: &PhpType) -> bool {
    matches!(storage_type.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        && matches!(result_type.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Callable | PhpType::Object(_) | PhpType::Iterable)
}

/// Returns true when a guard token is used only by its unguard or as the next guard anchor.
fn guard_token_has_only_chain_uses(function: &Function, token: ValueId) -> bool {
    for instruction in &function.instructions {
        for (operand_index, operand) in instruction.operands.iter().enumerate() {
            if *operand != token {
                continue;
            }
            let allowed = match instruction.immediate {
                Some(Immediate::RuntimeCall(
                    crate::ir::RuntimeCallTarget::ExceptionUnguardOwned,
                )) => operand_index == 0,
                Some(Immediate::RuntimeCall(
                    crate::ir::RuntimeCallTarget::ExceptionGuardOwned,
                )) => operand_index == 1,
                _ => false,
            };
            if !allowed {
                return false;
            }
        }
    }
    !function.blocks.iter().any(|block| {
        block
            .terminator
            .as_ref()
            .is_some_and(|terminator| terminator_uses_value(terminator, token))
    })
}

/// Rewrites one deferred ownership operation to a side-effect-free placeholder.
fn neutralize_instruction(instruction: &mut Instruction) {
    instruction.op = Op::Nop;
    instruction.operands.clear();
    instruction.immediate = None;
    instruction.effects = Op::Nop.default_effects();
}

/// Returns true when one SSA value has exactly one use and that use is a `Release` operand.
fn value_is_used_only_by_release(function: &Function, value: ValueId) -> bool {
    let mut release_uses = 0usize;
    for instruction in &function.instructions {
        for operand in &instruction.operands {
            if *operand != value {
                continue;
            }
            if instruction.op != Op::Release {
                return false;
            }
            release_uses += 1;
            if release_uses > 1 {
                return false;
            }
        }
    }
    if function.blocks.iter().any(|block| {
        block
            .terminator
            .as_ref()
            .is_some_and(|terminator| terminator_uses_value(terminator, value))
    }) {
        return false;
    }
    release_uses == 1
}

/// Checks every SSA use carried by one control-flow terminator, including phi-like edge args.
fn terminator_uses_value(terminator: &Terminator, value: ValueId) -> bool {
    match terminator {
        Terminator::Br { args, .. } => args.contains(&value),
        Terminator::CondBr {
            cond,
            then_args,
            else_args,
            ..
        } => *cond == value || then_args.contains(&value) || else_args.contains(&value),
        Terminator::Switch {
            scrutinee,
            cases,
            default_args,
            ..
        } => {
            *scrutinee == value
                || cases.iter().any(|case| case.args.contains(&value))
                || default_args.contains(&value)
        }
        Terminator::Return { value: returned } => returned == &Some(value),
        Terminator::Throw { value: thrown } => *thrown == value,
        Terminator::GeneratorSuspend {
            key,
            value: yielded,
            resume_args,
            ..
        } => {
            *key == Some(value) || *yielded == Some(value) || resume_args.contains(&value)
        }
        Terminator::Fatal { .. } | Terminator::Unreachable => false,
    }
}

/// Returns true when a local storage shape can represent PHP null as a zero pointer.
fn local_storage_can_hold_null(php_type: &PhpType) -> bool {
    matches!(
        php_type,
        PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Object(_)
            | PhpType::Packed(_)
            | PhpType::Mixed
            | PhpType::Union(_)
            | PhpType::Iterable
            | PhpType::Buffer(_)
            | PhpType::Callable
    )
}

/// Returns the IR storage class used for a local slot's PHP representation.
fn local_storage_ir_type(php_type: &PhpType) -> IrType {
    match php_type {
        PhpType::Void | PhpType::Never => IrType::I64,
        other => IrType::from_php(other),
    }
}
