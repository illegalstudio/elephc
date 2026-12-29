//! Purpose:
//! Lowers the builtin arguments that change, or must adapt to, a local array's layout between a
//! packed list and an int-keyed hash.
//!
//! Called from:
//! - `crate::ir_lower::expr::array_builtin_args`, for key-preserving sorts, renumbering
//!   mutators (`usort`, `array_unshift`, `array_splice`), `array_walk`, and the builtins that
//!   read an int-keyed hash as its value list.
//! - `crate::ir_lower::expr::array_splice` and `ref_place_args::key_sort`.
//!
//! Key details:
//! - The checker records every call that changes a local's layout
//!   (`CheckResult::array_layout_change_sites`). A key-preserving sort promotes the packed
//!   receiver with `ArrayToHash` there, and a renumbering mutator copies an int-keyed hash to a
//!   list there. Every name the checker listed for the call is retyped.
//! - A renumbering mutator the checker did not record still runs its packed runtime on a copy,
//!   and the receiver becomes the hash again after the call.
//! - `krsort` has no packed form, so an unrecorded plain local still promotes, as it always has.

use super::*;

/// Passes a Mixed box of an int-keyed hash without changing the caller's local.
///
/// `array_reverse` does not write its argument. The local keeps the hash so a later
/// key-preserving sort still accepts it. The box retains the hash, and the extra load
/// is released.
pub(super) fn box_int_keyed_hash_operand(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    operands: &mut [crate::ir::ValueId],
) {
    let Some((name, _, span)) = int_keyed_hash_local(ctx, sig, args) else {
        return;
    };
    let Some(stale_value) = operands.first().copied() else {
        return;
    };
    let fresh = ctx.load_local(&name, Some(span));
    let boxed = ctx.emit_owned_value(
        Op::MixedBox,
        vec![fresh.value],
        None,
        PhpType::Mixed,
        Op::MixedBox.default_effects(),
        Some(span),
    );
    crate::ir_lower::ownership::release_if_owned(ctx, fresh, Some(span));
    let stale = crate::ir_lower::context::LoweredValue {
        value: stale_value,
        ir_type: ctx.builder.value_type(stale_value),
    };
    crate::ir_lower::ownership::release_if_owned(ctx, stale, Some(span));
    operands[0] = boxed.value;
}

/// Returns the locals the checker retyped at this call when `name` is among them.
///
/// The checker records every call that changes a local array's layout. Lowering converts the
/// storage at exactly those calls, and gives every name that shares the cell the new type.
pub(super) fn recorded_layout_change(ctx: &LoweringContext<'_, '_>, name: &str) -> Option<Vec<String>> {
    ctx.call_site_span
        .and_then(|span| ctx.array_layout_change_members(span))
        .filter(|members| members.iter().any(|member| member == name))
}

/// Schedules the packed receiver of a renumbering builtin to become a hash again after the call.
///
/// The checker kept `name` a hash unless it recorded this call, so lowering restores that
/// layout. PHP renumbers the keys of every entry, so the hash keyed `0..n-1` is the result.
pub(super) fn defer_rehash_unless_recorded(ctx: &mut LoweringContext<'_, '_>, name: &str, hash: &PhpType) {
    if recorded_layout_change(ctx, name).is_none() {
        ctx.pending_receiver_layout = Some(crate::ir_lower::context::PendingReceiverLayout {
            local: name.to_string(),
            staged: None,
            layout: hash.clone(),
        });
    }
}

/// Gives the other names that share `name`'s cell the type the conversion just stored.
pub(super) fn retype_recorded_aliases(ctx: &mut LoweringContext<'_, '_>, name: &str, ty: &PhpType) {
    for member in recorded_layout_change(ctx, name).unwrap_or_default() {
        if member != name {
            ctx.set_local_logical_type(&member, ty.clone());
        }
    }
}

/// Returns the receiver type when the checker turns this splice's int-keyed hash into a list.
///
/// Captured before the other arguments run. A by-reference argument can replace that
/// hash, and only this starting shape should be copied back to a packed list.
pub(in crate::ir_lower::expr) fn int_keyed_hash_receiver_type(
    ctx: &LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Option<PhpType> {
    let receiver = visible_array_receiver(sig, args)?;
    let ExprKind::Variable(name) = &receiver.kind else {
        return None;
    };
    let ty = ctx.local_type(name);
    match ty.codegen_repr() {
        PhpType::AssocArray { key, .. } if key.codegen_repr() == PhpType::Int => Some(ty),
        _ => None,
    }
}

/// Reindexes an int-keyed hash after the other splice arguments have been lowered.
///
/// Offset, length, and replacement must observe the sorted keys. A throw or a read in
/// those arguments happens in the IR emitted before this copy. The packed list is what
/// `array_splice` then renumbers, because the mixed splice helper only accepts a packed payload.
pub(in crate::ir_lower::expr) fn reindex_lowered_splice_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    operands: &mut [crate::ir::ValueId],
) {
    let Some(receiver) = visible_array_receiver(sig, args) else {
        return;
    };
    let ExprKind::Variable(name) = &receiver.kind else {
        return;
    };
    let Some(stale_value) = operands.first().copied() else {
        return;
    };
    let stale = crate::ir_lower::context::LoweredValue {
        value: stale_value,
        ir_type: ctx.builder.value_type(stale_value),
    };
    // A by-reference argument may already have replaced the hash. Splice then has to
    // see that storage, not the load taken before the argument ran. A Mixed cell can
    // still hold the sorted hash, and the mixed splice helper ignores hash payloads.
    let logical = ctx.local_type(name);
    let current = logical.codegen_repr();
    let packed = match current {
        PhpType::AssocArray { key, value } if key.codegen_repr() == PhpType::Int => {
            defer_rehash_unless_recorded(ctx, name, &logical);
            PhpType::Array(value)
        }
        PhpType::Mixed => PhpType::Array(Box::new(PhpType::Mixed)),
        _ => {
            crate::ir_lower::ownership::release_if_owned(ctx, stale, Some(receiver.span));
            operands[0] = ctx.load_local(name, Some(receiver.span)).value;
            return;
        }
    };
    let fresh = ctx.load_local(name, Some(receiver.span));
    let values = ctx.emit_owned_value(
        Op::RuntimeCall,
        vec![fresh.value],
        Some(crate::ir::Immediate::RuntimeCall(
            crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::ArrayValues),
        )),
        packed.clone(),
        crate::ir_lower::effects_lookup::runtime_effects(),
        Some(receiver.span),
    );
    crate::ir_lower::ownership::release_if_owned(ctx, fresh, Some(receiver.span));
    crate::ir_lower::ownership::release_if_owned(ctx, stale, Some(receiver.span));
    if let Some(slot) = ctx.local_slots.get(name).copied() {
        ctx.release_stored_local_value_before_overwrite(name, slot, Some(receiver.span));
    }
    ctx.store_retyped_container_local(name, values, packed.clone(), Some(receiver.span));
    retype_recorded_aliases(ctx, name, &packed);
    operands[0] = ctx.load_local(name, Some(receiver.span)).value;
}

/// Copies an int-keyed hash receiver to a packed list after `usort`'s comparator argument ran.
///
/// Where the checker recorded the call, the local becomes the list before the builtin runs,
/// which is the type the checker gives it afterwards, including in a `catch` the comparator
/// throws to. Elsewhere the checker keeps the hash: the builtin runs on the copy in a hidden
/// temporary and the hash rebuilt under keys `0..n-1` replaces the local only after the call
/// returns, so a comparator that reads the local through a reference, or throws, never sees a
/// list in hash-typed storage.
pub(super) fn reindex_usort_receiver_after_arguments(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    operands: &mut [crate::ir::ValueId],
) {
    let Some((name, packed, span)) = int_keyed_hash_local(ctx, sig, args) else {
        return;
    };
    let Some(stale_value) = operands.first().copied() else {
        return;
    };
    let recorded = recorded_layout_change(ctx, &name).is_some();
    let hash = ctx.local_type(&name);
    let fresh = ctx.load_local(&name, Some(span));
    let values = emit_array_values(ctx, fresh.value, packed.clone(), span);
    crate::ir_lower::ownership::release_if_owned(ctx, fresh, Some(span));
    let stale = crate::ir_lower::context::LoweredValue {
        value: stale_value,
        ir_type: ctx.builder.value_type(stale_value),
    };
    crate::ir_lower::ownership::release_if_owned(ctx, stale, Some(span));
    if recorded {
        if let Some(slot) = ctx.local_slots.get(&name).copied() {
            ctx.release_stored_local_value_before_overwrite(&name, slot, Some(span));
        }
        ctx.store_retyped_container_local(&name, values, packed.clone(), Some(span));
        retype_recorded_aliases(ctx, &name, &packed);
        operands[0] = ctx.load_local(&name, Some(span)).value;
        return;
    }
    let staged = ctx.declare_hidden_temp(packed.clone());
    ctx.store_local(&staged, values, packed, Some(span));
    operands[0] = ctx.load_local(&staged, Some(span)).value;
    ctx.pending_receiver_layout = Some(crate::ir_lower::context::PendingReceiverLayout {
        local: name,
        staged: Some(staged),
        layout: hash,
    });
}

/// Returns the checker result for the call currently being lowered.
///
/// Direct calls are filed in `builtin_call_types`. A first-class call such as
/// `$slice($a, 1)` is filed in `first_class_builtin_call_types` under the same span.
pub(super) fn checked_call_result(ctx: &LoweringContext<'_, '_>) -> Option<PhpType> {
    let span = ctx.call_site_span?;
    ctx.builtin_call_types
        .get(&span)
        .or_else(|| ctx.first_class_builtin_call_types.get(&span))
        .cloned()
}

/// Reports whether `array_slice` was checked as a packed list, including a list of hashes.
///
/// The outer layout is what the packed slice helper returns. An associative result stays
/// on the hash helper.
pub(super) fn checked_slice_result_is_packed(ctx: &LoweringContext<'_, '_>) -> bool {
    matches!(
        checked_call_result(ctx).map(|ty| ty.codegen_repr()),
        Some(PhpType::Array(_))
    )
}

/// Reports whether `array_chunk` was checked as a list of packed chunks.
///
/// A list of hashes is the result of chunking an array that started associative. Only a
/// packed inner array means the checker still thought the source was a list.
pub(super) fn checked_chunk_result_is_packed_values(ctx: &LoweringContext<'_, '_>) -> bool {
    match checked_call_result(ctx).map(|ty| ty.codegen_repr()) {
        Some(PhpType::Array(inner)) => !matches!(inner.codegen_repr(), PhpType::AssocArray { .. }),
        _ => false,
    }
}

/// Copies a non-integer int-keyed hash into the packed layout `array_pad` already supports.
///
/// Integer hashes stay on the hash helper, which keeps keys when nothing is added. Objects
/// and other refcounted elements use the existing packed pad path, which retains each value.
pub(super) fn pack_non_int_hash_for_pad(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    operands: &mut [crate::ir::ValueId],
) {
    let Some((_, packed, _)) = int_keyed_hash_local(ctx, sig, args) else {
        return;
    };
    let PhpType::Array(element) = packed.codegen_repr() else {
        return;
    };
    if element.codegen_repr() == PhpType::Int {
        return;
    }
    replace_int_keyed_hash_operand_with_packed_values(ctx, sig, args, operands);
}

/// Passes a packed copy of an int-keyed hash without changing the caller's local.
///
/// `array_slice` and `array_pad` build a new list. The sorted hash stays in the local.
pub(super) fn replace_int_keyed_hash_operand_with_packed_values(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    operands: &mut [crate::ir::ValueId],
) {
    let Some((_, packed, span)) = int_keyed_hash_local(ctx, sig, args) else {
        return;
    };
    let Some(source_value) = operands.first().copied() else {
        return;
    };
    let values = emit_array_values(ctx, source_value, packed, span);
    let source = crate::ir_lower::context::LoweredValue {
        value: source_value,
        ir_type: ctx.builder.value_type(source_value),
    };
    crate::ir_lower::ownership::release_if_owned(ctx, source, Some(span));
    operands[0] = values.value;
}

/// Reports whether `array_chunk`'s preserve-keys flag is a literal true.
pub(super) fn chunk_preserves_keys(args: &[Expr]) -> bool {
    let mut positional = 0usize;
    for arg in args {
        if is_spread_arg(arg) {
            return false;
        }
        match &arg.kind {
            ExprKind::NamedArg { name, value }
                if crate::names::php_symbol_key(name) == "preserve_keys" =>
            {
                return expr_is_truthy(value);
            }
            ExprKind::NamedArg { .. } => {}
            _ => {
                if positional == 2 {
                    return expr_is_truthy(arg);
                }
                positional += 1;
            }
        }
    }
    false
}

/// Reports whether `array_slice`'s preserve-keys flag is a literal true.
pub(super) fn slice_preserves_keys(args: &[Expr]) -> bool {
    let mut positional = 0usize;
    for arg in args {
        if is_spread_arg(arg) {
            return false;
        }
        match &arg.kind {
            ExprKind::NamedArg { name, value }
                if crate::names::php_symbol_key(name) == "preserve_keys" =>
            {
                return expr_is_truthy(value);
            }
            ExprKind::NamedArg { .. } => {}
            _ => {
                if positional == 3 {
                    return expr_is_truthy(arg);
                }
                positional += 1;
            }
        }
    }
    false
}

/// Reports whether a literal flag selects the truthy PHP branch.
pub(super) fn expr_is_truthy(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::BoolLiteral(value) => *value,
        ExprKind::IntLiteral(value) => *value != 0,
        _ => false,
    }
}

/// Returns the local name and packed value type of an int-keyed hash receiver.
pub(super) fn int_keyed_hash_local(
    ctx: &LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Option<(String, PhpType, crate::span::Span)> {
    let receiver = visible_array_receiver(sig, args)?;
    let ExprKind::Variable(name) = &receiver.kind else {
        return None;
    };
    let PhpType::AssocArray { key, value } = ctx.local_type(name).codegen_repr() else {
        return None;
    };
    if key.codegen_repr() != PhpType::Int {
        return None;
    }
    Some((name.clone(), PhpType::Array(value), receiver.span))
}

/// Copies one array operand into a packed list via `array_values`.
pub(super) fn emit_array_values(
    ctx: &mut LoweringContext<'_, '_>,
    source: crate::ir::ValueId,
    packed: PhpType,
    span: crate::span::Span,
) -> crate::ir_lower::context::LoweredValue {
    ctx.emit_owned_value(
        Op::RuntimeCall,
        vec![source],
        Some(crate::ir::Immediate::RuntimeCall(
            crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::ArrayValues),
        )),
        packed,
        crate::ir_lower::effects_lookup::runtime_effects(),
        Some(span),
    )
}

/// Returns the array variable passed as parameter 0 when it is not buried in a spread.
pub(super) fn visible_array_receiver(sig: Option<&FunctionSig>, args: &[Expr]) -> Option<Expr> {
    if let Some(sig) = sig {
        if let Some(plan) = plan_key_sort_args(sig, args) {
            return plan
                .into_iter()
                .find_map(|(slot, arg)| (slot == 0).then_some(arg))
                .and_then(|arg| plain_variable(&arg));
        }
    }
    let mut positional = 0usize;
    for arg in args {
        if is_spread_arg(arg) {
            return None;
        }
        match &arg.kind {
            ExprKind::NamedArg { name, value } => {
                if crate::names::php_symbol_key(name) == "array" {
                    return plain_variable(value);
                }
            }
            _ if positional == 0 => return plain_variable(arg),
            _ => {
                positional += 1;
            }
        }
    }
    None
}

/// Returns the plain local an argument names, looking through `&$a` as reflected calls pass it.
fn plain_variable(arg: &Expr) -> Option<Expr> {
    match &arg.kind {
        ExprKind::Variable(_) => Some(arg.clone()),
        ExprKind::Reference(inner) if matches!(inner.kind, ExprKind::Variable(_)) => {
            Some(inner.as_ref().clone())
        }
        _ => None,
    }
}

/// Lowers `array_walk` operands without changing the receiver's type.
///
/// A list of integers or booleans goes to the typed walker, which passes each value and its key.
/// Any other array is boxed into a hidden temporary for the boxed walker, while the local keeps
/// its type. The checker sends callbacks that write to `lower_writing_array_walk_args`, so what
/// the callback assigns to its first parameter does not have to reach the array from here.
pub(super) fn lower_array_walk_args(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let Some(sig) = sig else {
        return lower_args(ctx, args);
    };
    let Some(plan) = plan_key_sort_args(sig, args) else {
        return lower_args_with_signature(ctx, Some(sig), args);
    };
    let mut bound = Vec::with_capacity(plan.len());
    for (slot, arg) in &plan {
        bound.push((*slot, lower_arg_with_signature(ctx, sig, *slot, arg)));
    }
    bound.sort_by_key(|(slot, _)| *slot);
    let mut operands: Vec<_> = bound.into_iter().map(|(_, value)| value).collect();
    let recursive = canonical == "array_walk_recursive";
    let receiver = plan.iter().find(|(slot, _)| *slot == 0).map(|(_, arg)| walked_place(arg));
    if let (Some(array), Some(place)) = (operands.first().copied(), receiver) {
        if walk_needs_boxed_array(&ctx.builder.value_php_type(array), recursive) {
            operands[0] = box_walked_array(ctx, array, place);
        }
    }
    operands
}

/// Returns the expression an argument passes, without its name, `&` or `@`.
fn walked_place(arg: &Expr) -> &Expr {
    let mut place = arg;
    while let ExprKind::NamedArg { value, .. }
    | ExprKind::Reference(value)
    | ExprKind::ErrorSuppress(value) = &place.kind
    {
        place = value;
    }
    place
}

/// Returns whether a typed array can only be visited by the boxed walker.
fn walk_needs_boxed_array(ty: &PhpType, recursive: bool) -> bool {
    match ty.codegen_repr() {
        PhpType::AssocArray { .. } => true,
        PhpType::Array(element) => {
            recursive || !matches!(element.codegen_repr(), PhpType::Int | PhpType::Bool | PhpType::Never)
        }
        _ => false,
    }
}

/// Boxes a walked array in a hidden temporary and returns the value loaded from it.
///
/// A variable is read again, because the callback argument can have replaced its array. The
/// boxed walker writes its cell back, so the box has to live in a slot.
fn box_walked_array(
    ctx: &mut LoweringContext<'_, '_>,
    array: crate::ir::ValueId,
    place: &Expr,
) -> crate::ir::ValueId {
    let span = Some(place.span);
    let mut source = lowered_value_from_id(ctx, array);
    if let ExprKind::Variable(name) = &place.kind {
        let fresh = ctx.load_local(name, span);
        crate::ir_lower::ownership::release_if_owned(ctx, source, span);
        source = fresh;
    }
    let boxed = ctx.emit_owned_value(
        Op::MixedBox,
        vec![source.value],
        None,
        PhpType::Mixed,
        Op::MixedBox.default_effects(),
        span,
    );
    crate::ir_lower::ownership::release_if_owned(ctx, source, span);
    let temp = ctx.declare_hidden_temp(PhpType::Mixed);
    ctx.store_local(&temp, boxed, PhpType::Mixed, span);
    ctx.load_local(&temp, span).value
}

/// Returns the name and position of a walked variable whose callback may write to it, when the checker
/// approved giving it boxed storage.
pub(super) fn written_array_walk_local(
    ctx: &LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<(String, Span)> {
    args.iter().find_map(|arg| {
        let place = walked_place(arg);
        let ExprKind::Variable(name) = &place.kind else { return None; };
        ctx.boxed_reference_promotion_is_authorized(name, place.span)
            .then(|| (name.clone(), place.span))
    })
}

/// Lowers a walk whose callback may write, giving the array boxed storage.
///
/// The boxed walker hands the callback a reference to each element and publishes the array back.
/// A local that already shares a typed reference cell cannot be boxed, because its other names
/// would keep reading the typed layout, so that call is refused instead of losing the writes.
pub(super) fn lower_writing_array_walk_args(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    (name, span): (String, Span),
) -> Vec<crate::ir::ValueId> {
    let Some(sig) = sig else {
        return lower_args(ctx, args);
    };
    // Bound like an `array &$a` argument, a local is boxed in its own slot. A reference cell
    // would also change how an earlier `foreach` by reference finds the array. A global keeps
    // its boxed symbol storage, which only the `mixed` parameter's promotion can reach.
    let mut sig = sig.clone();
    if !ctx.local_uses_global_storage(&name) {
        if let Some((_, ty)) = sig.params.first_mut() {
            *ty = PhpType::php_array();
        }
    }
    let sig = &sig;
    let operands = match plan_key_sort_args(sig, args) {
        Some(plan) => {
            let mut bound: Vec<_> = plan
                .iter()
                .map(|(slot, arg)| (*slot, lower_arg_with_signature(ctx, sig, *slot, arg)))
                .collect();
            bound.sort_by_key(|(slot, _)| *slot);
            bound.into_iter().map(|(_, value)| value).collect()
        }
        None => lower_args_with_signature(ctx, Some(sig), args),
    };
    let boxed = operands.first().is_some_and(|array| {
        ctx.builder.value_php_type(*array).codegen_repr() == PhpType::Mixed
    });
    if !boxed {
        crate::ir_lower::diagnostics::refuse(span, &format!(
            "{canonical}() cannot pass the elements of this array by reference: the variable shares \
             typed storage with another reference. Walk the array before taking the reference, or \
             use `foreach` by reference",
        ));
    }
    operands
}

/// Promotes a packed local before a sort that must keep its integer keys.
///
/// Packed storage has no independent iteration-order metadata: permuting its slots also
/// renumbers `$array[0]`. Converting the by-reference local to hash storage keeps each
/// key/value pair intact while the runtime helper reorders only the insertion-order links.
/// `ksort()` skips the promotion when the flags cannot reorder keys `0..n-1`. `natsort()`
/// and `natcasesort()` promote only integer elements, whose natural order is numeric order.
pub(super) fn lower_packed_key_preserving_sort_args(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let Some(sig) = sig else {
        return lower_args(ctx, args);
    };
    let Some(plan) = plan_key_sort_args(sig, args) else {
        if let Some(operands) = lower_promoted_spread_key_sort(ctx, canonical, sig, args) {
            return operands;
        }
        // `ksort(...[], array: $a, flags: SORT_STRING)` names the receiver beside a spread.
        promote_named_key_sort_receiver(ctx, canonical, sig, args);
        return lower_args_with_signature(ctx, Some(sig), args);
    };
    let receiver = plan
        .iter()
        .find_map(|(slot, arg)| (*slot == 0).then_some(arg));
    let Some(receiver) = receiver else {
        return lower_args_with_signature(ctx, Some(sig), args);
    };
    if !is_indexed_array_ref_arg(ctx, canonical, sig, 0, receiver) {
        return lower_user_or_plain_sort_args(ctx, canonical, sig, args);
    }
    let mut receiver_value = None;
    let mut flags_value = None;
    for (slot, arg) in &plan {
        if *slot == 0 {
            receiver_value = lower_indexed_array_ref_arg_to_hash(ctx, sig, 0, arg);
        } else if canonical == "uasort" && matches!(arg.kind, ExprKind::Closure { .. }) {
            let element = sort_receiver_element_type(ctx, receiver);
            flags_value = Some(if matches!(element, PhpType::Object(_)) {
                lower_value_sort_comparator_closure(ctx, arg, element)
            } else {
                lower_arg_with_signature(ctx, sig, *slot, arg)
            });
        } else {
            flags_value = Some(lower_arg_with_signature(ctx, sig, *slot, arg));
        }
    }
    let Some(receiver_value) = receiver_value else {
        return lower_args_with_signature(ctx, Some(sig), args);
    };
    match flags_value {
        Some(flags) => vec![receiver_value, flags],
        None => vec![receiver_value],
    }
}

/// Binds each written argument of a key sort to its parameter slot, keeping SOURCE order.
///
/// The promotion below has to know which argument is the receiver before it evaluates
/// anything, because `krsort(flags: f(), array: $a)` writes the flag expression first and a
/// late fallback would evaluate `f()` twice.
///
/// The binding itself comes from the shared planner in `src/types/call_args/` rather than
/// being rebuilt here -- named matching, duplicate detection and spread expansion all live
/// there, and a second copy of those rules is free to drift away from what the checker
/// accepted. This only re-reads the plan in source order, which is the one thing the
/// promotion needs that a parameter-indexed plan does not already say.
///
/// Anything the plan does not resolve to written arguments -- a spread that lands on the
/// receiver slot, or a call the planner rejects outright -- returns `None` and falls back to
/// the shared argument path, which owns those shapes and their diagnostics.
pub(in crate::ir_lower::expr) fn plan_key_sort_args(sig: &FunctionSig, args: &[Expr]) -> Option<Vec<(usize, Expr)>> {
    let span = args.first()?.span;
    let plan = crate::types::call_args::plan_call_args(sig, args, span, false, false).ok()?;
    // A spread has to be evaluated before anything can be said about which element lands on
    // the receiver slot, so it goes to the shared argument path whole.
    if plan.has_spread_args() {
        return None;
    }

    // With no named argument the plan is a passthrough: written order IS parameter order.
    if plan.first_named_pos.is_none() {
        let bound: Vec<(usize, Expr)> = plan.normalized_args().into_iter().enumerate().collect();
        return bound.iter().any(|(slot, _)| *slot == 0).then_some(bound);
    }

    // With one, the plan says which written argument filled each slot; `source_index` is what
    // puts them back in the order they were written, which is the order they must be
    // evaluated in.
    let mut bound: Vec<(usize, usize, Expr)> = Vec::with_capacity(plan.regular_args.len());
    for (slot, planned) in plan.regular_args.iter().enumerate() {
        match planned {
            crate::types::call_args::PlannedRegularArg::Source { source_index, expr } => {
                bound.push((*source_index, slot, expr.clone()));
            }
            // An omitted `$flags` is materialized by the shared default handling below.
            crate::types::call_args::PlannedRegularArg::Default(_) => {}
            crate::types::call_args::PlannedRegularArg::SpreadElement { .. } => return None,
        }
    }
    bound.sort_by_key(|(source_index, _, _)| *source_index);
    let bound: Vec<(usize, Expr)> = bound
        .into_iter()
        .map(|(_, slot, expr)| (slot, expr))
        .collect();
    bound.iter().any(|(slot, _)| *slot == 0).then_some(bound)
}

/// Promotes a packed `ksort` or `krsort` receiver when `$flags` arrives through one trailing spread.
///
/// The positional spread lowerer runs before key-sort promotion, so `ksort($a, ...$flags)` used
/// to keep the packed list and ignore a string flag. The spread is read and the flag is bound
/// first, so a `TypeError` leaves the local packed. The receiver is promoted only after that
/// binding. An int-keyed hash that an earlier statement already promoted still takes this path,
/// so its flag is checked the same way. Any other shape returns `None`.
pub(super) fn lower_promoted_spread_key_sort(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: &FunctionSig,
    args: &[Expr],
) -> Option<Vec<crate::ir::ValueId>> {
    if !matches!(canonical, "ksort" | "krsort") || args.len() < 2 {
        return None;
    }
    let (receiver, spread) = args.split_first()?;
    if !spread.iter().take(spread.len().saturating_sub(1)).all(|arg| !is_spread_arg(arg)) {
        return None;
    }
    let ExprKind::Spread(inner) = &spread.last()?.kind else {
        return None;
    };
    let packed = is_indexed_array_ref_arg(ctx, canonical, sig, 0, receiver);
    if !packed && !is_int_keyed_hash_ref_arg(ctx, sig, 0, receiver) {
        return None;
    }
    let spread_type = indexed_spread_source_type(ctx, inner)?;
    let regular = crate::types::call_args::regular_param_count(sig);
    if regular < 2 {
        return None;
    }
    let span = spread.last()?.span;
    let spread_value = lower_expr(ctx, inner);
    let spread_value = root_evaluated_call_argument(ctx, spread_value, inner.span);
    let temp_name = ctx.declare_hidden_temp(spread_type.clone());
    store_value_into_temp(ctx, &temp_name, spread_type, spread_value, span);
    let spread_expr = Expr::new(ExprKind::Variable(temp_name), span);
    let staged = lower_expr(ctx, &spread_expr);
    emit_builtin_spread_arity_guard(
        ctx,
        staged.value,
        required_positional_spread_len(sig, 1, regular),
        sig.variadic.is_none().then_some(regular - 1),
        canonical,
        span,
    );
    let flag_expr = match sig.defaults.get(1).and_then(|default| default.clone()) {
        Some(default) => spread_element_or_default_expr_for_ir(
            &spread_expr, 0, None, false, default, span,
        ),
        None => spread_element_expr_for_ir(&spread_expr, 0, None, false, span),
    };
    let flag = lower_arg_with_signature(ctx, sig, 1, &flag_expr);
    let flag = coerce_unpacked_sort_flag(ctx, canonical, flag, span);
    let receiver_value = if is_indexed_array_ref_arg(ctx, canonical, sig, 0, receiver) {
        lower_indexed_array_ref_arg_to_hash(ctx, sig, 0, receiver)
            .unwrap_or_else(|| lower_arg_with_signature(ctx, sig, 0, receiver))
    } else {
        lower_arg_with_signature(ctx, sig, 0, receiver)
    };
    Some(vec![receiver_value, flag])
}

/// Binds an unpacked sort flag with PHP's integer parameter check.
///
/// A numeric string such as `"2"` becomes `SORT_STRING`. A non-numeric string throws
/// `TypeError` before the receiver is promoted. A value that is already an integer is kept.
pub(super) fn coerce_unpacked_sort_flag(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    flag: crate::ir::ValueId,
    span: crate::span::Span,
) -> crate::ir::ValueId {
    let lowered = lowered_value_from_id(ctx, flag);
    if lowered.ir_type == crate::ir::IrType::I64 {
        return flag;
    }
    let php_type = ctx.builder.value_php_type(flag).codegen_repr();
    let mixed_cell = php_type == PhpType::Mixed
        || matches!(lowered.ir_type, crate::ir::IrType::Heap(crate::ir::IrHeapKind::Mixed));
    if php_type == PhpType::Str || lowered.ir_type == crate::ir::IrType::Str || mixed_cell {
        let boxed = if mixed_cell {
            lowered
        } else {
            ctx.box_value_as_mixed(lowered, PhpType::Mixed, Some(span))
        };
        let prefix = format!("{canonical}(): Argument #2 ($flags) must be of type int, ");
        if let Some(converted) = super::scalar_param_guards::emit_scalar_guard(
            ctx,
            boxed,
            &PhpType::Int,
            &prefix,
            " given",
            span,
            super::scalar_param_guards::ScalarGuardEmit {
                release_on_refusal: true,
                also_release: Vec::new(),
                diagnostic_span: span,
                complete: false,
                dispatch_receiver: None,
            },
        ) {
            return converted.value;
        }
    }
    coerce_to_int_at_span(ctx, lowered_value_from_id(ctx, flag), Some(span)).value
}

/// Promotes the leading packed local of a key-preserving sort before a shared spread lowering.
pub(super) fn promote_leading_packed_sort_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: &FunctionSig,
    args: &[Expr],
) {
    if !matches!(
        canonical,
        "uksort" | "uasort" | "asort" | "arsort" | "krsort" | "natsort" | "natcasesort"
    ) {
        return;
    }
    let Some(receiver) = args.first() else { return; };
    if is_indexed_array_ref_arg(ctx, canonical, sig, 0, receiver) {
        let _ = lower_indexed_array_ref_arg_to_hash(ctx, sig, 0, receiver);
    }
}

/// Promotes a packed local named `array:` when a spread keeps the call off the planned path.
pub(super) fn promote_named_key_sort_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: &FunctionSig,
    args: &[Expr],
) {
    if !matches!(canonical, "ksort" | "krsort" | "uksort" | "uasort" | "asort" | "arsort") {
        return;
    }
    let Some(receiver) = args.iter().find_map(|arg| match &arg.kind {
        ExprKind::NamedArg { name, value }
            if crate::names::php_symbol_key(name) == "array" =>
        {
            Some(value.as_ref())
        }
        _ => None,
    }) else {
        return;
    };
    if is_indexed_array_ref_arg(ctx, canonical, sig, 0, receiver) {
        let _ = lower_indexed_array_ref_arg_to_hash(ctx, sig, 0, receiver);
    }
}

/// Reports whether `arg` is an int-keyed hash local passed by reference.
pub(super) fn is_int_keyed_hash_ref_arg(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> bool {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return false;
    }
    let ExprKind::Variable(name) = &arg.kind else {
        return false;
    };
    matches!(
        ctx.local_type(name).codegen_repr(),
        PhpType::AssocArray { key, .. } if key.codegen_repr() == PhpType::Int
    )
}

/// Lowers a sort that is not promoting its receiver, keeping `uasort`'s closure typing.
pub(super) fn lower_user_or_plain_sort_args(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: &FunctionSig,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    if canonical == "uasort"
        && !crate::types::call_args::has_named_args(args)
        && !args.iter().any(is_spread_arg)
    {
        lower_user_value_sort_args(ctx, Some(sig), args)
    } else {
        lower_args_with_signature(ctx, Some(sig), args)
    }
}

/// Returns the value type a sort receiver's elements have before promotion.
pub(super) fn sort_receiver_element_type(ctx: &LoweringContext<'_, '_>, receiver: &Expr) -> PhpType {
    let ExprKind::Variable(name) = &receiver.kind else {
        return PhpType::Mixed;
    };
    match ctx.local_type(name).codegen_repr() {
        PhpType::Array(element) => element.codegen_repr(),
        PhpType::AssocArray { value, .. } => value.codegen_repr(),
        other => other,
    }
}

/// Reports whether `arg` is the packed by-reference local that a key-preserving sort must promote.
///
/// This mirrors, without evaluating anything, the shape `lower_indexed_array_ref_arg_to_hash`
/// accepts.
pub(super) fn is_indexed_array_ref_arg(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> bool {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return false;
    }
    let ExprKind::Variable(name) = &arg.kind else {
        return false;
    };
    if !matches!(ctx.local_type(name).codegen_repr(), PhpType::Array(_)) {
        return false;
    }
    // The checker decides where a sort promotes, and types every alias of the cell to match.
    // Any other call keeps the packed list, and the sort renumbers its keys.
    let recorded = ctx
        .call_site_span
        .and_then(|span| ctx.array_layout_change_members(span))
        .is_some_and(|members| members.iter().any(|member| member == name));
    // `krsort` has no packed form, so a call the checker did not record still promotes the
    // receiver here, as it always has. A reference cell is refused instead: a name sharing
    // it would read the hash as a list.
    recorded
        || (canonical == "krsort"
            && !ctx.is_ref_bound_local(name)
            && !ctx.local_uses_global_storage(name))
}

/// Converts one packed by-reference local argument into key-preserving associative storage.
pub(super) fn lower_indexed_array_ref_arg_to_hash(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    arg: &Expr,
) -> Option<crate::ir::ValueId> {
    if !sig.ref_params.get(index).copied().unwrap_or(false) {
        return None;
    }
    let ExprKind::Variable(name) = &arg.kind else {
        return None;
    };
    let PhpType::Array(elem_ty) = ctx.local_type(name).codegen_repr() else {
        return None;
    };
    let assoc_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Int),
        value: elem_ty,
    };
    let array = ctx.load_local(name, Some(arg.span));
    // Keep the raw pointer slot. Widening `Array` storage to `AssocArray` boxes the local as
    // Mixed for the whole frame, including the store that created the list, and a later sort
    // of that name reads the cell as a hash header and faults. The logical type still becomes
    // the int-keyed hash so later loads use associative lowering.
    let hash = ctx.emit_value(
        Op::ArrayToHash,
        vec![array.value],
        None,
        assoc_ty.clone(),
        Op::ArrayToHash.default_effects(),
        Some(arg.span),
    );
    ctx.store_retyped_container_local(name, hash, assoc_ty.clone(), Some(arg.span));
    // `$r = &$a; krsort($r)` writes the hash through the shared cell. The checker retyped
    // every name that shares it, and so must this, or `$a` reads the hash as a list.
    let members = ctx
        .call_site_span
        .and_then(|span| ctx.array_layout_change_members(span))
        .unwrap_or_default();
    for member in members {
        if member != *name {
            ctx.set_local_logical_type(&member, assoc_ty.clone());
        }
    }
    Some(ctx.load_local(name, Some(arg.span)).value)
}
