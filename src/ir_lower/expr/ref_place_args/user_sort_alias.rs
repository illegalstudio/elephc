//! Purpose:
//! Lowers `usort()`, `uasort()` and `uksort()` on a local the comparator can reach through
//! another name, so the sort works on a private copy and the copy replaces the local at the end.
//!
//! Called from:
//! - `super::lower_builtin_ref_place_call()`, before the generic place rewrite.
//!
//! Key details:
//! - PHP sorts a duplicate of the array (`zend_array_dup` in `php_usort`) and swaps it in after
//!   the last comparator call, so a comparator that writes the array by reference cannot change
//!   the sort, and the sorted array replaces whatever the comparator left (issue #2768).
//! - The user-sort helpers permute the receiver's storage in place and write the slots back after
//!   the comparators have run. A reference-bound, global or static local is reachable from the
//!   comparator (`use (&$a)`, `global $a`, a recursive call), and when its array has a single
//!   owner the helper's copy-on-write check does not separate, so a comparator that appends,
//!   unsets or replaces the array made the helper write stale slots or into freed storage.
//! - The rewrite is `$tmp = $a; usort($tmp, ...); $a = $tmp;` with `$tmp` a synthetic slot with
//!   ordinary PHP local ownership: the store retains, so the helper's ensure-unique sees a shared
//!   array and sorts a private copy, exactly like PHP. The temporary is released right after the
//!   write-back. A comparator that throws skips the write-back, so the local keeps the array the
//!   comparator left, and the unwinder releases the temporary with the frame.
//! - The array is read where the receiver argument stands, before the comparator argument is
//!   lowered, like the ordinary lowering: a closure capturing `&$a` promotes `$a` to a reference
//!   cell when it is created, and reading the local afterwards widens it to `mixed`, which the
//!   hash sorts cannot take. PHP reads the array inside the call instead, so a comparator
//!   argument that itself writes `$a` (`usort($a, make($a))` with a by-reference `make`) has its
//!   write replaced by the sorted copy; that order is unchanged from the ordinary lowering.
//! - A plain local that nothing else can reach keeps the direct in-place lowering: the copy is
//!   only paid for when the comparator could observe or modify the array.

use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType};

use super::super::{lower_expr, lower_function_call, normalize_value_php_type};
use super::{ref_param_place, release_plan_local};

/// Lowers a user sort whose receiver is an aliased local through a private copy, or returns
/// `None` to keep the ordinary lowering.
pub(super) fn lower_aliased_user_sort_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &Name,
    canonical: &str,
    sig: &FunctionSig,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let canonical = php_symbol_key(canonical.trim_start_matches('\\'));
    let canonical = canonical.as_str();
    if !matches!(canonical, "usort" | "uasort" | "uksort") {
        return None;
    }
    let (index, original_arg, place_arg) = args
        .iter()
        .enumerate()
        .find_map(|(index, arg)| ref_param_place(sig, index, arg).map(|place| (index, arg, place)))?;
    let ExprKind::Variable(local) = &place_arg.kind else {
        return None;
    };
    let other_args_capture_receiver = args.iter().enumerate().any(|(other, arg)| {
        other != index && crate::ir_lower::expr::expr_writes_local(arg, local)
    });
    if !ctx.has_local_slot(local)
        || (!other_args_capture_receiver && !local_is_reachable_from_comparator(ctx, local))
    {
        return None;
    }
    // The copy keeps the receiver's layout: `usort` sorts a packed list, `uasort` and `uksort`
    // sort a hash. A list given to a key-preserving sort is promoted to a hash in place, and a
    // hash given to `usort` is renumbered into a list in place; both layout changes are recorded
    // by the checker on the receiver and every name sharing its cell, not on a temporary, so
    // those shapes keep the ordinary lowering.
    let layout_kept = match ctx.local_type(local).codegen_repr() {
        PhpType::Array(_) => canonical == "usort",
        PhpType::AssocArray { .. } => canonical != "usort",
        _ => false,
    };
    if !layout_kept {
        return None;
    }
    let read = lower_expr(ctx, place_arg);
    let value_type = normalize_value_php_type(ctx.builder.value_php_type(read.value));
    let temp = ctx.declare_synthetic_php_local(value_type.clone());
    ctx.store_local(&temp, read, value_type.clone(), Some(place_arg.span));
    let variable = Expr::new(ExprKind::Variable(temp.clone()), place_arg.span);
    let mut call_args = args.to_vec();
    call_args[index] = match &original_arg.kind {
        ExprKind::NamedArg { name, .. } => Expr::new(
            ExprKind::NamedArg { name: name.clone(), value: Box::new(variable.clone()) },
            original_arg.span,
        ),
        _ => variable.clone(),
    };
    let result = lower_function_call(ctx, name, &call_args, expr);
    crate::ir_lower::stmt::lower_local_assign(ctx, local, &variable, place_arg.span);
    release_plan_local(ctx, &temp, &value_type, expr.span);
    Some(result)
}

/// Returns whether a comparator can reach the local other than through the sort's own
/// argument: a reference-bound local, program-global storage, or a function-static slot.
fn local_is_reachable_from_comparator(ctx: &LoweringContext<'_, '_>, local: &str) -> bool {
    ctx.is_ref_bound_local(local)
        || ctx.local_uses_global_storage(local)
        || ctx.local_kinds.get(local) == Some(&crate::ir::LocalKind::StaticLocal)
}
