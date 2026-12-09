//! Purpose:
//! Copies scalar branch arguments into their target block parameters with direct moves,
//! ordered as a parallel move, instead of round-tripping every value through the stack.
//!
//! Called from:
//! - `crate::codegen::lower_term` before an edge jumps to a block with parameters.
//!
//! Key details:
//! - Only `int` / `bool` / `float` edges qualify: their copies need no ownership normalization.
//! - A move is emitted once no other pending move still reads its destination; a cycle is broken
//!   by parking one register in the result register (integer edges), else the caller's general stack-based copy handles it.
//! - Moves only use the result and scratch registers, which are never allocation homes.

use crate::ir::ValueId;
use crate::types::PhpType;

use crate::codegen::abi;

use super::context::FunctionContext;
use super::Result;

/// Where an SSA value lives at a block edge.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Home {
    Register(&'static str),
    Slot(usize),
    Constant,
}

/// Emits direct moves for an all-scalar edge and returns false when it does not qualify.
///
/// On `false` nothing has been emitted, so the caller can fall back to its general copy.
pub(super) fn try_emit_scalar_block_moves(
    ctx: &mut FunctionContext<'_>,
    params: &[ValueId],
    args: &[ValueId],
) -> Result<bool> {
    let mut pending = Vec::with_capacity(args.len());
    for (&param, &arg) in params.iter().zip(args) {
        if !is_plain_scalar(&ctx.value_php_type(param)?) || !is_plain_scalar(&ctx.value_php_type(arg)?) {
            return Ok(false);
        }
        let destination = home(ctx, param);
        if destination == Home::Constant {
            return Ok(false);
        }
        if destination != home(ctx, arg) {
            pending.push((param, arg));
        }
    }
    let Some(steps) = plan_moves(ctx, &pending) else {
        return Ok(false);
    };
    let result = abi::int_result_reg(ctx.emitter);
    for step in steps {
        match step {
            Step::Save(reg) => ctx.emitter.instruction(&format!("mov {result}, {reg}")),
            Step::FromSaved(index) => {
                if let Home::Register(reg) = home(ctx, pending[index].0) {
                    ctx.emitter.instruction(&format!("mov {reg}, {result}"));
                }
            }
            Step::Move(index) => {
                let (param, arg) = pending[index];
                match home(ctx, param) {
                    Home::Register(reg) => {
                        ctx.load_value_to_reg(arg, reg)?;
                    }
                    _ => {
                        ctx.load_value_to_result(arg)?;
                        ctx.store_result_value(param)?;
                    }
                }
            }
        }
    }
    Ok(true)
}

/// One emitted step of a parallel move.
enum Step {
    /// Copy the move's own source into its destination.
    Move(usize),
    /// Park the current value of a register in the result register (breaks a cycle).
    Save(&'static str),
    /// Copy the parked value into the move's destination.
    FromSaved(usize),
}

/// Orders the moves so that no destination is overwritten while still read. A cycle is broken by
/// parking one register in the result register, which is never an allocation home; only one
/// cycle can be broken that way per edge, and only when every pending destination is a register
/// (a slot destination is stored through the result register).
fn plan_moves(ctx: &FunctionContext<'_>, pending: &[(ValueId, ValueId)]) -> Option<Vec<Step>> {
    let dests: Vec<Home> = pending.iter().map(|&(param, _)| home(ctx, param)).collect();
    // `None` as a source means the parked value.
    let mut sources: Vec<Option<Home>> = pending.iter().map(|&(_, arg)| Some(home(ctx, arg))).collect();
    let mut done = vec![false; pending.len()];
    let mut steps = Vec::with_capacity(pending.len() + 1);
    let mut parked = false;
    while steps.iter().filter(|step| !matches!(step, Step::Save(_))).count() < pending.len() {
        let ready = (0..pending.len()).find(|&candidate| {
            !done[candidate]
                && (0..pending.len()).all(|other| {
                    other == candidate || done[other] || sources[other] != Some(dests[candidate])
                })
        });
        if let Some(index) = ready {
            done[index] = true;
            steps.push(if sources[index].is_none() { Step::FromSaved(index) } else { Step::Move(index) });
            continue;
        }
        let first = (0..pending.len()).find(|&candidate| !done[candidate])?;
        let register_only = (0..pending.len()).filter(|&i| !done[i]).all(|i| {
            matches!(dests[i], Home::Register(_))
                && ctx.value_php_type(pending[i].0).map_or(false, |ty| is_int_like(&ty))
        });
        let Home::Register(reg) = dests[first] else { return None };
        if parked || !register_only {
            return None;
        }
        parked = true;
        steps.push(Step::Save(reg));
        for other in 0..pending.len() {
            if !done[other] && sources[other] == Some(dests[first]) {
                sources[other] = None;
            }
        }
    }
    Some(steps)
}

/// Returns true for the types that live in an integer register.
fn is_int_like(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Int | PhpType::Bool)
}

/// Returns true for a scalar whose block-edge copy is a plain one-register move.
fn is_plain_scalar(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Int | PhpType::Bool | PhpType::Float)
}

/// Returns the home of `value`: a constant recipe, an allocated register, or a stack slot.
fn home(ctx: &FunctionContext<'_>, value: ValueId) -> Home {
    if ctx.allocation.rematerialized(value).is_some() {
        Home::Constant
    } else if let Some(reg) = ctx.allocation.register_of(value) {
        Home::Register(reg)
    } else {
        ctx.placement.slot(value).map_or(Home::Constant, Home::Slot)
    }
}
