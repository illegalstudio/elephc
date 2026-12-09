//! Purpose:
//! Drops the owning copy a by-value Mixed parameter takes in its prologue when the body only
//! reads it, so an untyped closure call stops cloning every argument box.
//!
//! Called from:
//! - The EIR driver's preparation phase, before cross-function inlining.
//!
//! Key details:
//! - `privatize_container_param` rebinds a Mixed parameter to a `name#cow` shadow holding a
//!   `mixed_clone` of the incoming box, so a write in the callee cannot reach the caller's cell.
//!   A parameter that is never written needs no such copy: its loads are redirected to the
//!   incoming slot, which the caller keeps alive for the whole call.
//! - The shadow's loads may only feed non-retaining readers (casts, comparisons, predicates),
//!   so no alias of the box escapes the frame.
//! - The body must run no code that could rewrite the caller's variable while the parameter is
//!   still being read: calls, throws, global writes, output and other I/O disqualify the
//!   function, and heap writes are limited to refcount traffic on owned temporaries.
//! - Eval, reference parameters and any other use of the incoming slot keep the copy.

use crate::fast_hash::FastSet as HashSet;

use crate::ir::{
    DataPool, Effects, Function, Immediate, InstId, LocalKind, LocalSlotId, Module, Op, ValueDef,
    ValueId,
};
use crate::types::PhpType;

use super::driver::IrPass;
use super::rewrite::neutralize_to_nop;

/// Removes the prologue clone of a read-only Mixed parameter.
pub(super) struct BorrowedMixedParams {
    /// Interpreted scope access can read or write parameters without a visible local operation.
    enabled: bool,
}

impl BorrowedMixedParams {
    /// Keeps modules with interpreted scope access on the copying path.
    pub(super) fn new(module: &Module) -> Self {
        Self { enabled: !module.required_runtime_features.eval_bridge }
    }
}

impl IrPass for BorrowedMixedParams {
    /// Identifies the ownership preparation pass in validation diagnostics.
    fn name(&self) -> &'static str { "borrowed-mixed-params" }

    /// Skips functions without a Mixed clone or parameters.
    fn is_applicable(&self, function: &Function) -> bool {
        self.enabled
            && !function.params.is_empty()
            && function.instructions.iter().any(|inst| inst.op == Op::MixedClone)
    }

    /// Redirects a read-only shadow's loads to the incoming slot and neutralizes its copy.
    fn run(&self, function: &mut Function, _data: &mut DataPool) -> bool {
        if !self.enabled { return false; }
        let mut rewrites: Vec<(InstId, Vec<InstId>, LocalSlotId, LocalSlotId)> = Vec::new();
        for (index, store) in function.instructions.iter().enumerate() {
            if store.op != Op::StoreLocal { continue; }
            let Some(Immediate::LocalSlot(shadow)) = store.immediate else { continue; };
            let Some(&stored) = store.operands.first() else { continue; };
            let Some((retired, parameter)) = clone_of_parameter(function, stored) else { continue; };
            if !parameter_is_read_only(function, parameter)
                || !shadow_is_read_only(function, shadow, InstId::from_raw(index as u32))
            { continue; }
            rewrites.push((InstId::from_raw(index as u32), retired, parameter, shadow));
        }
        if rewrites.is_empty() { return false; }
        let shadows: HashSet<LocalSlotId> = rewrites.iter().map(|rewrite| rewrite.3).collect();
        if !runs_no_foreign_code(function, &shadows) { return false; }
        for (store_id, retired, parameter, shadow) in rewrites {
            for inst in function.instructions.iter_mut() {
                if inst.immediate != Some(Immediate::LocalSlot(shadow)) { continue; }
                match inst.op {
                    Op::LoadLocal => inst.immediate = Some(Immediate::LocalSlot(parameter)),
                    Op::StoreLocal | Op::ReleaseLocalSlot | Op::UnsetLocal => neutralize_to_nop(inst),
                    _ => {}
                }
            }
            neutralize_to_nop(&mut function.instructions[store_id.as_raw() as usize]);
            for id in retired { neutralize_to_nop(&mut function.instructions[id.as_raw() as usize]); }
            function.locals[shadow.as_raw() as usize].kind = LocalKind::BorrowedTemp;
        }
        true
    }
}

/// Matches the prologue copy of a parameter and returns every instruction that builds and
/// retires it, with the parameter slot.
///
/// Two shapes occur: the settled `store_local(mixed_clone(load_local p))`, and the lowering form
/// `v = mixed_clone(..); a = acquire v; store_local a; release v`, whose clone is used only by
/// that acquire and release.
fn clone_of_parameter(function: &Function, value: ValueId) -> Option<(Vec<InstId>, LocalSlotId)> {
    let mut retired = Vec::new();
    let mut clone_value = value;
    let ValueDef::Instruction { inst: first, .. } = function.value(value)?.def else { return None; };
    let first_inst = function.instruction(first)?;
    if first_inst.op == Op::Acquire && first_inst.immediate.is_none() && first_inst.operands.len() == 1 {
        retired.push(first);
        clone_value = first_inst.operands[0];
    }
    let ValueDef::Instruction { inst: clone_id, .. } = function.value(clone_value)?.def else { return None; };
    let clone = function.instruction(clone_id)?;
    if clone.op != Op::MixedClone || clone.operands.len() != 1 { return None; }
    retired.push(clone_id);
    if clone_value != value {
        for (index, inst) in function.instructions.iter().enumerate() {
            if inst.operands.contains(&clone_value) {
                let id = InstId::from_raw(index as u32);
                if id == first { continue; }
                if inst.op != Op::Release { return None; }
                retired.push(id);
            }
        }
        let released_only = function.blocks.iter().all(|block| {
            block.terminator.as_ref().is_none_or(|term| !term.used_values().contains(&clone_value))
        });
        if !released_only { return None; }
    }
    let ValueDef::Instruction { inst: load_id, .. } = function.value(clone.operands[0])?.def else {
        return None;
    };
    let load = function.instruction(load_id)?;
    let Some(Immediate::LocalSlot(parameter)) = load.immediate else { return None; };
    if load.op != Op::LoadLocal { return None; }
    let index = parameter.as_raw() as usize;
    let declared = function.params.get(index)?;
    let local = function.locals.get(index)?;
    (!declared.by_ref && !declared.variadic && local.kind == LocalKind::PhpLocal
        && local.php_type.codegen_repr() == PhpType::Mixed)
        .then_some((retired, parameter))
}

/// The incoming slot is only ever loaded, by the single prologue clone.
fn parameter_is_read_only(function: &Function, parameter: LocalSlotId) -> bool {
    let mut loads = 0;
    for inst in function.instructions.iter() {
        let touches = match &inst.immediate {
            Some(Immediate::LocalSlot(slot)) => *slot == parameter,
            Some(Immediate::LocalSlotPair { first, second }) => *first == parameter || *second == parameter,
            Some(Immediate::PropertyRefCell { first, second, .. }) => *first == parameter || *second == parameter,
            Some(Immediate::IterStart(metadata)) => metadata.local_slots().any(|slot| slot == parameter),
            _ => false,
        };
        if !touches { continue; }
        if inst.op != Op::LoadLocal { return false; }
        loads += 1;
    }
    loads == 1
}

/// The shadow has the one prologue store, and every other use is a plain non-retaining read.
fn shadow_is_read_only(function: &Function, shadow: LocalSlotId, prologue_store: InstId) -> bool {
    let mut loaded: HashSet<ValueId> = HashSet::default();
    for (index, inst) in function.instructions.iter().enumerate() {
        let touches = match &inst.immediate {
            Some(Immediate::LocalSlot(slot)) => *slot == shadow,
            Some(Immediate::LocalSlotPair { first, second }) => *first == shadow || *second == shadow,
            Some(Immediate::PropertyRefCell { first, second, .. }) => *first == shadow || *second == shadow,
            Some(Immediate::IterStart(metadata)) => metadata.local_slots().any(|slot| slot == shadow),
            _ => false,
        };
        if !touches { continue; }
        match inst.op {
            Op::StoreLocal if index == prologue_store.as_raw() as usize => {}
            Op::ReleaseLocalSlot | Op::UnsetLocal => {}
            Op::LoadLocal => {
                let Some(result) = inst.result else { return false; };
                loaded.insert(result);
            }
            _ => return false,
        }
    }
    if loaded.is_empty() { return false; }
    for inst in function.instructions.iter() {
        for &operand in &inst.operands {
            if loaded.contains(&operand) && !is_plain_reader(inst.op) { return false; }
        }
    }
    function.blocks.iter().all(|block| {
        block.terminator.as_ref().is_none_or(|term| {
            term.used_values().iter().all(|used| !loaded.contains(used))
        })
    })
}

/// Operations that read a boxed Mixed without retaining or aliasing it.
fn is_plain_reader(op: Op) -> bool {
    matches!(
        op,
        Op::Cast | Op::PhpRelCmp | Op::Spaceship | Op::IsNull | Op::IsTruthy | Op::TypePredicate
            | Op::IsEmpty | Op::LooseEq | Op::LooseNotEq | Op::StrictEq | Op::StrictNotEq
            | Op::MixedTagOf | Op::MixedCastBool | Op::MixedCastInt | Op::MixedCastFloat
            | Op::MixedCastString
    )
}

/// True when no instruction can run PHP code or touch state another frame observes.
///
/// Call-operand owner bookkeeping, scratch resets and frame-local unsets are internal to this
/// frame, and a slot release is harmless when it retires a scalar temporary or a shadow this pass
/// removes; every other instruction must stay within local, allocation, refcount and
/// warning-free effects.
fn runs_no_foreign_code(function: &Function, shadows: &HashSet<LocalSlotId>) -> bool {
    let allowed = Effects::READS_LOCAL | Effects::WRITES_LOCAL | Effects::READS_HEAP
        | Effects::ALLOC_HEAP | Effects::ALLOC_CONCAT | Effects::REFCOUNT_OP | Effects::MAY_FATAL
        | Effects::MAY_WARN | Effects::MAY_DEOPT;
    function.instructions.iter().all(|inst| match inst.op {
        Op::PushCallOperandOwner | Op::PopCallOperandOwner | Op::UnsetLocal | Op::ConcatReset => true,
        Op::Release | Op::Acquire => (inst.effects - Effects::WRITES_HEAP - allowed).is_empty(),
        Op::ReleaseLocalSlot => match inst.immediate {
            Some(Immediate::LocalSlot(slot)) => {
                shadows.contains(&slot)
                    || function.locals.get(slot.as_raw() as usize).is_some_and(|local| {
                        matches!(
                            local.php_type,
                            PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool
                        )
                    })
            }
            _ => false,
        },
        _ => (inst.effects - allowed).is_empty(),
    })
}
