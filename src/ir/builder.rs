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
use crate::ir::instr::{Immediate, InstId, Instruction, Op, PassOrigin};
use crate::ir::types::IrType;
use crate::ir::value::{Ownership, Value, ValueDef, ValueId};
use crate::span::Span;
use crate::types::PhpType;

/// Mutator API for constructing one EIR function.
pub struct Builder<'f> {
    func: &'f mut Function,
    current: Option<BlockId>,
    /// Run-time "is defined" flag slot of each PHP local whose definedness lowering tracks.
    ///
    /// Set by `crate::ir_lower::local_definedness` for the few locals a read may find
    /// unassigned; every other function keeps the map empty and pays nothing. Lives on the
    /// builder rather than the function so a snapshot restore keeps it.
    definedness_flags: crate::fast_hash::FastMap<String, LocalSlotId>,
}

impl<'f> Builder<'f> {
    /// Creates a builder over the provided function.
    pub fn new(func: &'f mut Function) -> Self {
        Self {
            func,
            current: None,
            definedness_flags: crate::fast_hash::FastMap::default(),
        }
    }

    /// Installs the run-time definedness flags: every later instruction that writes a slot of
    /// one of these PHP locals is followed by a store of 1 into its flag.
    pub fn set_definedness_flags(&mut self, flags: crate::fast_hash::FastMap<String, LocalSlotId>) {
        self.definedness_flags = flags;
    }

    /// Returns the definedness flag an instruction that writes a tracked local must set.
    ///
    /// Every op that names the local's slot DEFINES the PHP variable, except the ones that only
    /// read it, release it or pin it for a call: a store, a reference promotion or alias, a
    /// by-reference argument. A consuming string append is followed by the store that defines. Over-approximating here can only hide an
    /// `Undefined variable` warning, never invent one. `UnsetLocal` is handled by its caller.
    ///
    /// A store of the slot's own value, converted (`array_to_mixed`, a box, a retain), changes
    /// the representation of whatever the slot holds and defines nothing: a loop's storage
    /// contract rewrites the entry seed of a local `$a[] = …` creates before php's variable
    /// exists.
    fn definedness_flag_written_by(
        &self,
        op: Op,
        operands: &[ValueId],
        immediate: Option<&Immediate>,
    ) -> Option<LocalSlotId> {
        if matches!(
            op,
            Op::LoadLocal
                | Op::LoadRefCell
                | Op::ReleaseLocalSlot
                | Op::ReleaseLocalRefCell
                | Op::RetainLocalRefCell
                | Op::AcquireRefCell
                | Op::PushCallOperandOwner
                | Op::PopCallOperandOwner
                | Op::IterEnd
                | Op::StrAppend
                | Op::UnsetLocal
                | Op::ZeroLocalSlot
        ) {
            return None;
        }
        let slot = match immediate? {
            Immediate::LocalSlot(slot) => *slot,
            Immediate::LocalSlotPair { first, .. } => *first,
            _ => return None,
        };
        let name = self.local_php_name(slot)?;
        let flag = self.definedness_flags.get(name).copied()?;
        if op == Op::StoreLocal && self.value_reloads_local(operands.first().copied(), name) {
            return None;
        }
        Some(flag)
    }

    /// Returns the PHP variable a slot stores, seeing through a parameter's copy-on-write shadow.
    fn local_php_name(&self, slot: LocalSlotId) -> Option<&str> {
        let name = self.func.locals.get(slot.as_raw() as usize)?.name.as_deref()?;
        Some(name.strip_suffix("#cow").unwrap_or(name))
    }

    /// Whether `value` is a load of the PHP variable `name`, possibly through single-operand
    /// conversions.
    fn value_reloads_local(&self, value: Option<ValueId>, name: &str) -> bool {
        let Some(mut value) = value else {
            return false;
        };
        for _ in 0..8 {
            let Some(inst) = self.value_defining_instruction(value) else {
                return false;
            };
            match (inst.op, &inst.immediate) {
                (Op::LoadLocal | Op::LoadRefCell, Some(Immediate::LocalSlot(slot))) => {
                    return self.local_php_name(*slot) == Some(name);
                }
                _ if inst.operands.len() == 1 => value = inst.operands[0],
                _ => return false,
            }
        }
        false
    }

    /// Stores a constant into a definedness flag slot at the insertion point.
    pub fn emit_definedness_flag_store(&mut self, flag: LocalSlotId, defined: bool) {
        let value = self.emit_const_i64(i64::from(defined));
        self.emit_store_local(flag, value);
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

    /// Returns how many instructions the function holds, the start of the next emitted window.
    pub fn instruction_count(&self) -> usize {
        self.func.instructions.len()
    }

    /// Re-attributes the string conversions emitted since `start` to source line `line`.
    ///
    /// php converts a scalar argument inside the callee's receive opcode, so the warning a
    /// conversion raises (`NAN` to a `string` parameter) names the callee's declaration line.
    pub fn attribute_string_conversions_to_line(&mut self, start: usize, line: u32) {
        for inst in self.func.instructions.iter_mut().skip(start) {
            let converts = matches!(inst.op, Op::FToStr)
                || (inst.op == Op::Cast && matches!(inst.immediate, Some(Immediate::CastTarget(IrType::Str))));
            if !converts {
                continue;
            }
            if let Some(span) = inst.span.as_mut() {
                span.line = line;
            }
        }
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

    /// Replaces a slot's storage type outright, for a slot no store has yet given a real payload.
    pub fn set_local_storage_type(&mut self, slot: LocalSlotId, php_type: PhpType) {
        let local = &mut self.func.locals[slot.as_raw() as usize];
        local.ir_type = local_storage_ir_type(&php_type);
        local.php_type = php_type;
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

    /// Returns whether a local slot was created for one of the function's incoming parameters.
    pub fn local_is_parameter(&self, slot: LocalSlotId) -> bool {
        self.func.params.get(slot.as_raw() as usize).is_some()
    }

    /// Records that a by-value parameter slot is passed to a by-reference parameter.
    pub fn note_by_ref_argument_param_slot(&mut self, slot: LocalSlotId) {
        if self
            .func
            .params
            .get(slot.as_raw() as usize)
            .is_some_and(|param| !param.by_ref)
        {
            self.func.by_ref_argument_param_slots.insert(slot);
        }
    }

    /// Returns whether a local slot holds one of the function's by-reference parameters.
    pub fn local_is_by_ref_parameter(&self, slot: LocalSlotId) -> bool {
        self.func
            .params
            .get(slot.as_raw() as usize)
            .is_some_and(|param| param.by_ref)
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
            // A consuming store over a slot that looked raw when it was lowered releases the
            // previous occupant only if the slot's final storage is a boxed cell: a raw slot's
            // owner already moved into the consuming operation.
            let boxed_only = inst.origin == Some(PassOrigin::MixedStorageRelease)
                && !matches!(storage_type.codegen_repr(), PhpType::Mixed | PhpType::Union(_));
            if !boxed_only && Ownership::php_type_needs_lifetime_tracking(storage_type) {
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
            instruction.result_php_type = (php_type).into();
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

    /// Retypes a slot-occupant release whose load was lowered at a now-stale representation.
    ///
    /// `release_stored_local_value` names the value a store is about to overwrite by loading it
    /// and releasing the load. It types that load with the slot's storage type AS KNOWN THEN, and
    /// a store lowered LATER can still widen the slot to boxed Mixed — `$a = new C(); $a = new C();
    /// $a = null;` is the shape, where only the trailing null store widens the slot.
    ///
    /// Codegen lays the frame out with the FINAL storage type, so the stale narrow load becomes an
    /// unbox PLUS a retain (`local_load_requires_owned_mixed_unbox`), and the paired release then
    /// only gives that retain back: the Mixed box that actually owns the occupant is overwritten
    /// without ever being released, so the object's refcount never reaches zero and `__destruct`
    /// never runs (php prints `destruct A1` at the second store; elephc printed nothing).
    ///
    /// A load whose ONLY use is that release exists solely to name the occupant — nothing else can
    /// observe the narrow payload — so retyping it to the slot's final storage type is what the
    /// release always meant. That is the same rule `lower_release_local_slot` states for the
    /// deferred form: a slot release is typed by the slot, not by what lowering guessed.
    ///
    /// Loads with further uses are left alone: there the release balances a retain codegen really
    /// does need, which is exactly what `prune_borrowed_local_load_release_ops` keeps it for.
    pub fn retype_stale_local_load_release_ops(&mut self) {
        let mut uses = vec![0usize; self.func.values.len()];
        for inst in &self.func.instructions {
            for operand in &inst.operands {
                if let Some(count) = uses.get_mut(operand.as_raw() as usize) {
                    *count += 1;
                }
            }
        }
        let count_use = |uses: &mut Vec<usize>, value: ValueId| {
            if let Some(count) = uses.get_mut(value.as_raw() as usize) {
                *count += 1;
            }
        };
        for block in &self.func.blocks {
            match &block.terminator {
                Some(Terminator::Br { args, .. }) => {
                    for value in args {
                        count_use(&mut uses, *value);
                    }
                }
                Some(Terminator::CondBr {
                    cond,
                    then_args,
                    else_args,
                    ..
                }) => {
                    count_use(&mut uses, *cond);
                    for value in then_args.iter().chain(else_args) {
                        count_use(&mut uses, *value);
                    }
                }
                Some(Terminator::Switch {
                    scrutinee,
                    cases,
                    default_args,
                    ..
                }) => {
                    count_use(&mut uses, *scrutinee);
                    for value in default_args {
                        count_use(&mut uses, *value);
                    }
                    for case in cases {
                        for value in &case.args {
                            count_use(&mut uses, *value);
                        }
                    }
                }
                Some(Terminator::Return { value: Some(value) }) => count_use(&mut uses, *value),
                Some(Terminator::Throw { value }) => count_use(&mut uses, *value),
                Some(Terminator::GeneratorSuspend {
                    key,
                    value,
                    resume_args,
                    ..
                }) => {
                    for operand in key.iter().chain(value.iter()) {
                        count_use(&mut uses, *operand);
                    }
                    for operand in resume_args {
                        count_use(&mut uses, *operand);
                    }
                }
                Some(Terminator::Return { value: None })
                | Some(Terminator::Fatal { .. })
                | Some(Terminator::Unreachable)
                | None => {}
            }
        }
        // Where each instruction sits, so a release can be checked against what follows it.
        let mut position = vec![None; self.func.instructions.len()];
        for (block_index, block) in self.func.blocks.iter().enumerate() {
            for (offset, inst) in block.instructions.iter().enumerate() {
                if let Some(slot) = position.get_mut(inst.as_raw() as usize) {
                    *slot = Some((block_index, offset));
                }
            }
        }
        let mut retype = Vec::new();
        for (release_index, inst) in self.func.instructions.iter().enumerate() {
            if inst.op != Op::Release {
                continue;
            }
            let Some(source) = inst.operands.first().copied() else {
                continue;
            };
            if inst.operands.len() != 1 {
                continue;
            }
            if uses.get(source.as_raw() as usize).copied() != Some(1) {
                continue;
            }
            let Some(value) = self.func.values.get(source.as_raw() as usize) else {
                continue;
            };
            let ValueDef::Instruction { inst: source_inst, .. } = value.def else {
                continue;
            };
            let Some(load) = self.func.instructions.get(source_inst.as_raw() as usize) else {
                continue;
            };
            if !matches!(load.op, Op::LoadLocal | Op::LoadStaticLocal) {
                continue;
            }
            let Some(Immediate::LocalSlot(slot)) = load.immediate else {
                continue;
            };
            let Some(local) = self.func.locals.get(slot.as_raw() as usize) else {
                continue;
            };
            if !matches!(local.kind, LocalKind::PhpLocal | LocalKind::StaticLocal) {
                continue;
            }
            if !local_load_requires_owned_mixed_unbox(&local.php_type, &value.php_type) {
                continue;
            }
            // Only an OCCUPANT release is retyped: one that names the value a store to the same
            // slot is about to overwrite. A load released for any other reason -- an expression
            // statement discarding `$this->{$name} = $temp`'s result -- was lowered as an owned
            // unbox, and retyping it to the borrowed storage read left its release unbalanced:
            // the slot's own box was freed while the slot still held it.
            if !self.slot_store_follows(&position, release_index, slot) {
                continue;
            }
            retype.push((source, source_inst, local.php_type.clone()));
        }
        for (value, load_inst, storage_type) in retype {
            let ir_type = local_storage_ir_type(&storage_type);
            let value_index = value.as_raw() as usize;
            self.func.values[value_index].php_type = storage_type.clone();
            self.func.values[value_index].ir_type = ir_type;
            let load = &mut self.func.instructions[load_inst.as_raw() as usize];
            load.result_php_type = (storage_type).into();
            load.result_type = ir_type;
        }
    }

    /// Returns whether a store to `slot` follows instruction `inst_index` in its own block.
    fn slot_store_follows(
        &self,
        position: &[Option<(usize, usize)>],
        inst_index: usize,
        slot: LocalSlotId,
    ) -> bool {
        let Some(Some((block_index, offset))) = position.get(inst_index).copied() else {
            return false;
        };
        self.func.blocks[block_index].instructions[offset + 1..]
            .iter()
            .filter_map(|inst| self.func.instructions.get(inst.as_raw() as usize))
            .any(|inst| {
                matches!(
                    inst.op,
                    Op::StoreLocal | Op::StoreStaticLocal | Op::StoreRefCell
                ) && inst.immediate == Some(Immediate::LocalSlot(slot))
            })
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

    /// Refines a fresh object receiver's class metadata without altering storage or ownership.
    pub(crate) fn set_object_value_class(&mut self, value: ValueId, class: String) {
        let entry = &mut self.func.values[value.as_raw() as usize];
        assert!(matches!(entry.php_type, PhpType::Object(_)));
        let php_type = PhpType::Object(class);
        entry.php_type = php_type.clone();
        if let ValueDef::Instruction { inst, .. } = entry.def {
            self.func.instructions[inst.as_raw() as usize].result_php_type = (php_type).into();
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
        self.leave_terminated_block();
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

    /// Records pass provenance on the instruction emitted last.
    pub fn tag_last_instruction(&mut self, origin: crate::ir::PassOrigin) {
        if let Some(inst) = self.func.instructions.last_mut() {
            inst.origin = Some(origin);
        }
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
        // Set AFTER the write, so the writes whose neighbours the validator pins (a consuming
        // string append's load, append and store) stay adjacent.
        let defines = if self.definedness_flags.is_empty() {
            None
        } else {
            self.definedness_flag_written_by(op, &operands, immediate.as_ref())
        };
        self.leave_terminated_block();
        let block_id = self.current_block();
        self.assert_can_append(block_id);
        for operand in &operands {
            self.assert_value_exists(*operand);
        }
        // An unbox's effects follow its result: a refcounted payload is retained and published
        // (`Op::mixed_unbox_effects`), which the validator requires exactly. Deriving them here
        // keeps every producer in step instead of each one restating the rule.
        let effects = if op == Op::MixedUnbox {
            Op::mixed_unbox_effects(&result_php_type)
        } else {
            effects
        };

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
        if let Some(flag) = defines {
            self.emit_definedness_flag_store(flag, true);
        }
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

    /// Moves insertion to a fresh unreachable block when the current one already ended.
    ///
    /// An operand that always diverges (a call on a receiver known to be null, a `throw`) ends
    /// its block, yet the expression around it is still lowered: the cast, the unary operator,
    /// the argument list or the interpolation that consumed it emits its own instructions. They
    /// can never run, so they land in a block no edge reaches, which the unreachable-block
    /// cleanup drops, instead of every enclosing lowering having to test for the divergence.
    fn leave_terminated_block(&mut self) {
        let Some(current) = self.current else {
            return;
        };
        if self.func.blocks[current.as_raw() as usize].terminator.is_some() {
            let dead = self.create_named_block(super::dead_blocks::DEAD_BLOCK, Vec::new());
            self.current = Some(dead);
        }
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
    // `bool` and `int` share the I64 representation but are different PHP values, so a slot that
    // has held both must keep the tag: widening one into the other made
    // `$p = false; if (…) { $p = 3; }` read back `int(0)` below the branch, `$p === false` answer
    // false, and `$x = require_once F;` turn php's `true` for a repeat inclusion into `int(1)`.
    // `TaggedScalar` is `int|null` only (its tag has no bool), so a bool meeting it is boxed too.
    match (&current, &incoming) {
        (current, PhpType::Void | PhpType::Never) => current.clone(),
        (PhpType::TaggedScalar, PhpType::Int | PhpType::TaggedScalar)
        | (
            PhpType::Int | PhpType::Void | PhpType::Never,
            PhpType::TaggedScalar,
        ) => PhpType::TaggedScalar,
        (PhpType::Array(_), PhpType::Array(_)) => incoming,
        (PhpType::AssocArray { .. }, PhpType::AssocArray { .. }) => incoming,
        (PhpType::Void | PhpType::Never, PhpType::Int | PhpType::Bool) => incoming,
        // Two objects of different classes are one pointer word: the slot keeps raw object
        // storage under the generic `object` class (every load names its own class as a view of
        // the same pointer, see `local_load_types_share_storage`). Boxing the slot here instead
        // disagreed with the checker's storage scan, which only boxes locals of different
        // REPRESENTATIONS: `$t = $wrap; while ($t instanceof Wrap) { $t = $t->inner(); }`
        // stored raw object pointers on both sides of a store that widened the slot to boxed
        // `Mixed` afterwards, and the read after the loop took the pointer for a box.
        //
        // Only when one side is already the generic `object`: two NAMED classes (`$r = $f ? new
        // ReflectionMethod(..) : new ReflectionFunction(..)`, then `$r->getParameters()`) are a
        // union whose method calls dispatch on the runtime class, and collapsing them to the
        // generic class left `__ElephcReflectionParameter::make` calling through a null entry.
        (PhpType::Object(left), PhpType::Object(right)) if left.is_empty() || right.is_empty() => {
            PhpType::Object(String::new())
        }
        // Both PHP array layouts share one container word, and a null/void binding stores the
        // zero word. Keeping the incoming container type instead of boxing Mixed lets a loop's
        // next iteration read the container it published as a plain pointer.
        (PhpType::Void | PhpType::Never, PhpType::Array(_) | PhpType::AssocArray { .. }) => {
            incoming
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
            // Every object is one pointer, whatever its class: an `instanceof` narrowing is a move.
            | (PhpType::Object(_), PhpType::Object(_))
            // An `iterable` slot holds the UNBOXED payload (coercing a gradual value to
            // `iterable` emits `Op::MixedUnbox`), so once `instanceof` has proven the value is
            // the Traversable half, the pointer already IS the object pointer.
            | (PhpType::Iterable, PhpType::Object(_))
            | (PhpType::Object(_), PhpType::Iterable)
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

/// Returns the IR storage class used for a local slot's PHP representation.
fn local_storage_ir_type(php_type: &PhpType) -> IrType {
    match php_type {
        PhpType::Void | PhpType::Never => IrType::I64,
        other => IrType::from_php(other),
    }
}
