//! Purpose:
//! Proves that a by-value string argument read from a local can be lent to its call without a copy.
//!
//! Called from:
//! - Positional and named argument lowering, before the source-evaluation owner ledger.
//! - `call_operand_owners` and builtin result stabilization, which read the recorded proofs.
//!
//! Key details:
//! - A lifetime pin of a `Str` duplicates the bytes, so a scan loop over one string was quadratic.
//! - Only an ordinary frame slot qualifies: a reference, global, static or eval-visible local can
//!   be written by code that never names it.
//! - Nothing evaluated after the argument may write the local, including a later by-reference
//!   binding of the same variable.
//! - A builtin whose result may view its argument keeps the pin, unless the result is detached.
//! - Proofs are checked again against the finished frame by `lower_with_final_string_storage`.

use super::*;
use crate::ir::{LocalKind, RuntimeFnId};

/// Returns whether a builtin's result can never be left pointing into a lent string argument.
pub(super) fn builtin_accepts_borrowed_strings(def: &crate::builtins::registry::BuiltinDef) -> bool {
    use crate::builtins::semantics::BuiltinResultOwnership;
    matches!(
        def.spec.semantics.result_ownership,
        BuiltinResultOwnership::NonHeap
            | BuiltinResultOwnership::Fresh
            | BuiltinResultOwnership::Independent
    ) || builtin_result_is_detached_from_borrowed_subject(def)
}

/// Returns whether a builtin returns a view of its subject that lowering persists after the call.
pub(super) fn builtin_result_is_detached_from_borrowed_subject(
    def: &crate::builtins::registry::BuiltinDef,
) -> bool {
    use crate::builtins::semantics::BuiltinLowering;
    use crate::ir::RuntimeCallTarget;
    matches!(
        def.spec.semantics.lowering,
        BuiltinLowering::Runtime(RuntimeCallTarget::Function(target)
            | RuntimeCallTarget::ProfiledFunction { target, .. })
            if matches!(target, RuntimeFnId::Substr | RuntimeFnId::Trim | RuntimeFnId::Ltrim
                | RuntimeFnId::Rtrim | RuntimeFnId::Chop)
    )
}

/// Records `value` as a local string that needs no copy, when the call cannot write the local.
///
/// `args` lists every argument of the call in source order, each with the by-reference flag of
/// the parameter it binds; `index` is the one that produced `value`. No argument may bind the
/// same local by reference (the callee would write under the borrow) and no later argument may
/// write it. Returns false, recording nothing, when the ordinary copy must stay.
pub(super) fn try_borrow_local_string<'e>(
    ctx: &mut LoweringContext<'_, '_>,
    value: crate::ir::ValueId,
    args: impl Iterator<Item = (&'e Expr, bool)>,
    index: usize,
) -> bool {
    if !ctx.borrowed_string_calls_enabled
        || ctx.builtin_result_may_view_arguments
        || ctx.has_eval_barrier()
        || ctx.eval_executed()
    {
        return false;
    }
    let Some(name) = stable_string_load_name(ctx, value) else {
        return false;
    };
    let mut follows = false;
    for (position, (expr, by_ref)) in args.enumerate() {
        if by_ref && mentions_as_place(expr, &name) {
            return false;
        }
        if position > index {
            follows = true;
            if crate::ir_lower::stmt::expr_may_write_local(expr, &name) {
                return false;
            }
        }
    }
    ctx.borrowed_argument_loads.insert(value, follows);
    true
}

/// Lends the positional by-value string local at `index` of a call with signature `sig`.
pub(super) fn lend_positional_local_string(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
    index: usize,
    value: crate::ir::ValueId,
) -> bool {
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        return false;
    }
    let by_ref = |position: usize| {
        let last = sig.params.len().saturating_sub(1);
        sig.ref_params.get(position.min(last)).copied().unwrap_or(false)
    };
    try_borrow_local_string(
        ctx,
        value,
        args.iter().enumerate().map(|(position, arg)| (arg, by_ref(position))),
        index,
    )
}

/// Returns the variable name when `value` is a direct read of an ordinary string frame slot.
fn stable_string_load_name(
    ctx: &LoweringContext<'_, '_>,
    value: crate::ir::ValueId,
) -> Option<String> {
    let inst = ctx.builder.value_defining_instruction(value)?;
    let (Op::LoadLocal, Some(Immediate::LocalSlot(slot))) = (inst.op, inst.immediate.as_ref()) else {
        return None;
    };
    let slot = *slot;
    if ctx.builder.value_php_type(value).codegen_repr() != PhpType::Str
        || ctx.builder.local_kind(slot) != LocalKind::PhpLocal
        || ctx.builder.local_php_type(slot).codegen_repr() != PhpType::Str
    {
        return None;
    }
    let name = ctx.builder.function().locals.get(slot.as_raw() as usize)?.name.clone()?;
    (ctx.local_slots.get(&name) == Some(&slot)
        && !ctx.local_uses_global_storage(&name)
        && !ctx.extern_globals.contains_key(&name)
        && !ctx.is_ref_bound_local(&name))
    .then_some(name)
}

/// Returns whether a by-reference argument expression names storage rooted at the local `name`.
fn mentions_as_place(expr: &Expr, name: &str) -> bool {
    match &expr.kind {
        ExprKind::Variable(variable) => variable == name,
        ExprKind::NamedArg { value, .. } | ExprKind::Spread(value) => mentions_as_place(value, name),
        ExprKind::ArrayAccess { array, .. } => mentions_as_place(array, name),
        _ => false,
    }
}
