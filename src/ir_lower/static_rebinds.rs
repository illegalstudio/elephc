//! Purpose:
//! Refuses the `=&` bindings that would let a boxed static's name read a raw cell as a box.
//!
//! Called from:
//! - `numeric_storage::lower_body` once the storage of the body is final.
//!
//! Key details:
//! - A property, a typed by-reference parameter or an earlier alias owns a raw cell that cannot
//!   be boxed for the static, while the static's own cell holds `mixed`.
//! - Each load and store carries the payload type it was lowered with, so such a binding is
//!   sound as long as only raw accesses reach it and none of them can also see the boxed cell.

use std::collections::BTreeSet;

use crate::ir::{Function, Immediate, InstId, Instruction, LocalSlotId, Op, ValueDef};
use crate::types::PhpType;

use super::context::LoweringContext;

/// The cells a static's name may address: its own or another boxed one, and raw bindings.
#[derive(Clone, Default, PartialEq)]
struct Bindings {
    boxed: bool,
    raw: BTreeSet<InstId>,
}

impl Bindings {
    /// Adds the cells of `other` and returns whether there was a new one.
    fn merge(&mut self, other: &Bindings) -> bool {
        let before = (self.boxed, self.raw.len());
        self.boxed |= other.boxed;
        self.raw.extend(&other.raw);
        before != (self.boxed, self.raw.len())
    }
}

/// Returns whether `ty` is stored as a boxed `Mixed` payload.
fn is_boxed(ty: &PhpType) -> bool {
    ty.codegen_repr() == PhpType::Mixed
}

/// Reports every raw cell bound to a static's name that some access would read or write as a
/// box, or that shares an access with the static's boxed cell.
pub(super) fn refuse_unsound(ctx: &LoweringContext<'_, '_>) {
    let function = ctx.builder.function();
    for local in &function.locals {
        let Some(name) = local.name.as_deref() else { continue; };
        if !is_boxed(&local.php_type) || !ctx.declares_static_ref_cell(name) {
            continue;
        }
        for id in unsound_bindings(ctx, function, local.id) {
            let inst = &function.instructions[id.as_raw() as usize];
            super::diagnostics::refuse(
                inst.span.unwrap_or_else(crate::span::Span::dummy),
                &format!(
                    "Static ${name} cannot be bound by reference to this storage: the static holds \
                     `mixed` values in this body, while the storage holds a raw `{}`. Declare the \
                     property or parameter `mixed`, or bind a separate variable",
                    inst.result_php_type,
                ),
            );
        }
    }
}

/// Follows the bindings of `slot` through the body and returns the unsound raw ones.
fn unsound_bindings(
    ctx: &LoweringContext<'_, '_>, function: &Function, slot: LocalSlotId,
) -> BTreeSet<InstId> {
    let block_index = |id: crate::ir::BlockId| function.blocks.iter().position(|b| b.id == id);
    let has_handlers = function.instructions.iter().any(|inst| inst.op == Op::TryPushHandler);
    let mut entry = vec![Bindings::default(); function.blocks.len()];
    let mut unsound = BTreeSet::new();
    // CFG edges omit throws, so any binding of the body can reach a handler.
    let mut thrown = Bindings::default();
    let mut changed = true;
    while changed {
        changed = false;
        for (index, block) in function.blocks.iter().enumerate() {
            let instructions = || block.instructions.iter()
                .map(|id| (*id, &function.instructions[id.as_raw() as usize]));
            if has_handlers
                && instructions().any(|(_, inst)| matches!(inst.op, Op::CatchBind | Op::FinallyEnter))
            {
                entry[index].merge(&thrown);
            }
            let mut state = entry[index].clone();
            for (id, inst) in instructions() {
                if let Some(boxed) = boxed_access(function, inst, slot) {
                    if !state.raw.is_empty() && (state.boxed || boxed) {
                        unsound.extend(&state.raw);
                    }
                }
                if let Some(next) = rebound(ctx, function, id, inst, slot) {
                    state = next;
                    changed |= has_handlers && thrown.merge(&state);
                }
            }
            for next in block.terminator.iter().flat_map(crate::ir_passes::successors) {
                if let Some(next) = block_index(next) {
                    changed |= entry[next].merge(&state);
                }
            }
        }
    }
    unsound
}

/// Returns whether `inst` uses the cell `slot` addresses as a boxed one, or `None` when it does
/// not use it.
fn boxed_access(function: &Function, inst: &Instruction, slot: LocalSlotId) -> Option<bool> {
    match (inst.op, &inst.immediate) {
        (Op::LoadRefCell | Op::LoadRefCellValue | Op::StoreRefCell, Some(Immediate::LocalSlot(used)))
            if *used == slot => Some(is_boxed(&inst.result_php_type)),
        (Op::AliasLocalRefCell, Some(Immediate::LocalSlotPair { second, .. }))
            if *second == slot => Some(is_boxed(&inst.result_php_type)),
        // The marker describes the cell to an opaque callee with the type of the slot, boxed here.
        (Op::InvokerRefArg, Some(Immediate::LocalSlot(used))) if *used == slot => Some(true),
        // A by-reference capture shares the cell under the type of the slot, which is boxed here.
        (Op::ClosureCapture, Some(Immediate::I64(1))) => {
            let ValueDef::Instruction { inst: load, .. } = function.value(*inst.operands.first()?)?.def
            else { return None; };
            let load = &function.instructions[load.as_raw() as usize];
            (load.immediate == Some(Immediate::LocalSlot(slot))).then_some(true)
        }
        _ => None,
    }
}

/// Returns the cells `slot` addresses after `inst`, or `None` when `inst` leaves them alone.
fn rebound(
    ctx: &LoweringContext<'_, '_>, function: &Function, id: InstId, inst: &Instruction,
    slot: LocalSlotId,
) -> Option<Bindings> {
    let target = match inst.immediate {
        Some(Immediate::LocalSlot(target) | Immediate::LocalSlotPair { first: target, .. }) => target,
        _ => return None,
    };
    if target != slot {
        return None;
    }
    let boxed = match (inst.op, &inst.immediate) {
        (Op::UnsetLocal | Op::ZeroLocalSlot, _) => return Some(Bindings::default()),
        // The declaration publishes its cell as an operand; without one this keeps the binding.
        (Op::PromoteLocalRefCell, _) if !inst.operands.is_empty() => true,
        (Op::AliasLocalRefCell, Some(Immediate::LocalSlotPair { second, .. })) => {
            // An ordinary source's cell has the final type of its slot. The slot of another
            // static can itself be rebound, so only the binding's own type describes it.
            let source = &function.locals[second.as_raw() as usize];
            is_boxed(&inst.result_php_type) || (is_boxed(&source.php_type)
                && !source.name.as_deref().is_some_and(|name| ctx.declares_static_ref_cell(name)))
        }
        (Op::BindRefCellPtr | Op::AdoptRefCellPtr, _) => is_boxed(&inst.result_php_type),
        _ => return None,
    };
    let raw = if boxed { BTreeSet::new() } else { BTreeSet::from([id]) };
    Some(Bindings { boxed, raw })
}
