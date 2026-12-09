//! Purpose:
//! Lets builtins whose runtimes only read packed lists consume an int-keyed hash, and hands
//! their result back in the layout the checker gave the call.
//!
//! Called from:
//! - `function_calls::lower_function_call`, which rewrites positional readers first and
//!   restores a renumbered receiver's hash layout after the call.
//! - `call_arg_coercion::lower_args_with_signature_options_for_capture`, which unpacks an
//!   int-keyed hash local for every call whose signature is known (methods, constructors,
//!   closures).
//! - `callable_resolution`, which restores that layout after a static-callable builtin call.
//! - `array_builtin_args::lower_builtin_call_args`, for the operands.
//! - `function_calls::resolve_registry_builtin_result_type` and the direct builtin call path,
//!   for the result.
//!
//! Key details:
//! - A key-preserving sort leaves an int-keyed hash where a packed list used to be, so these
//!   builtins must keep working on one.
//! - `vprintf` and `vsprintf` read only the values of their array, in order, whatever the keys.
//!   `call_user_func_array` and `...$a` unpacked into a call do the same for integer keys. In
//!   those cases the argument is exactly `array_values`, rewritten before the call is lowered.
//!   `array_values` copies a reference entry as its value, so a `mixed` hash, the only one
//!   that can hold references, is rewritten only for a callee known to bind nothing by
//!   reference. Another callee binds the hash by key (issue #2577).
//! - `array_pad` (non-integer values) runs on the value list. The checker types its result as
//!   the int-keyed hash, so the packed result is copied into a hash under keys `0..n-1`.
//!   `array_diff` and `array_intersect` no longer take this path: they run on hashes and keep
//!   each survivor's original key.
//! - `array_merge` renumbers integer keys itself, so an int-keyed hash operand is exactly its
//!   value list and the packed merge result is the PHP result.

use crate::ir::{Op, ValueId};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::span::Span;
use crate::types::PhpType;

/// Builtins that read an array argument as its values, in order: name, argument index, and
/// whether every key is ignored. `call_user_func_array` binds string keys as named arguments,
/// so only an int-keyed hash is exactly its value list there.
const VALUE_LIST_ARGUMENTS: &[(&str, usize, bool)] = &[
    ("vprintf", 1, true),
    ("vsprintf", 1, true),
    ("call_user_func_array", 1, false),
    ("forward_static_call_array", 1, false),
];

/// Builtins whose result the checker types as their int-keyed hash argument, while their
/// runtime only builds a packed list.
///
/// `array_diff` and `array_intersect` left this list: they run on hashes (`lower_two_hash_arg_builtin`
/// converts a packed operand itself) and return the key-preserving hash the checker declared, so
/// treating their result as a packed list converted a hash a second time and leaked the first.
const VALUE_LIST_RESULTS: &[&str] = &[];

/// Builtins that renumber every integer key, so an int-keyed hash operand is exactly its
/// values. Adapted only when every operand then shares one element layout.
const RENUMBERING_RESULTS: &[&str] = &["array_merge"];

/// Rewrites a function call's arguments that read an int-keyed hash local positionally.
///
/// Runs before the call is lowered, so every later path (direct builtin, callable probe,
/// user call) sees the value list. `None` leaves the arguments as written.
pub(super) fn rewrite_function_call_args(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    args: &[crate::parser::ast::Expr],
) -> Option<Vec<crate::parser::ast::Expr>> {
    let mut rewritten = value_list_arguments(ctx, name, args);
    if callee_binds_no_reference(ctx, name) {
        let current = rewritten.as_deref().unwrap_or(args);
        if let Some(spread) = spread_values(ctx, current) {
            rewritten = Some(spread);
        }
    }
    rewritten
}

/// Rewrites `...$a` of an int-keyed hash local for a callee whose signature is already known.
///
/// Method, static method, constructor, and closure calls resolve their signature on their own
/// paths, so they cannot go through `rewrite_function_call_args`. A by-reference parameter
/// could bind an unpacked entry and write back into it, so those signatures keep `...$a`.
pub(super) fn spread_values_for_signature(
    ctx: &LoweringContext<'_, '_>,
    sig: &crate::types::FunctionSig,
    args: &[crate::parser::ast::Expr],
) -> Option<Vec<crate::parser::ast::Expr>> {
    if sig.ref_params.iter().any(|by_ref| *by_ref) {
        return None;
    }
    spread_values(ctx, args)
}

/// Unpacks `array_values($a)` in place of `...$a` for an int-keyed hash local `$a`.
///
/// PHP binds the integer-keyed entries of an unpacked array positionally, in iteration order,
/// which is exactly the value list.
fn spread_values(
    ctx: &LoweringContext<'_, '_>,
    args: &[crate::parser::ast::Expr],
) -> Option<Vec<crate::parser::ast::Expr>> {
    use crate::parser::ast::{Expr, ExprKind};
    let mut rewritten: Option<Vec<Expr>> = None;
    for (index, arg) in args.iter().enumerate() {
        let ExprKind::Spread(inner) = &arg.kind else {
            continue;
        };
        let ExprKind::Variable(local) = &inner.kind else {
            continue;
        };
        if !is_int_keyed_hash(&ctx.local_type(local)) {
            continue;
        }
        let values = array_values_call(inner);
        rewritten.get_or_insert_with(|| args.to_vec())[index] =
            Expr::new(ExprKind::Spread(Box::new(values)), arg.span);
    }
    rewritten
}

/// Reports whether the named function takes no parameter by reference.
///
/// A by-reference parameter bound from an unpacked array writes back into its entries, which
/// a value list would lose. An unknown callee is left alone.
fn callee_binds_no_reference(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    let canonical = builtin_key(name);
    if let Some(sig) = ctx.functions.get(name).or_else(|| ctx.functions.get(&canonical)) {
        return !sig.ref_params.iter().any(|by_ref| *by_ref);
    }
    crate::types::builtin_call_sig(&canonical)
        .is_some_and(|sig| !sig.ref_params.iter().any(|by_ref| *by_ref))
}

/// Builds `array_values(<source>)` at the source's position.
fn array_values_call(source: &crate::parser::ast::Expr) -> crate::parser::ast::Expr {
    crate::parser::ast::Expr::new(
        crate::parser::ast::ExprKind::FunctionCall {
            name: crate::names::Name::from("array_values"),
            args: vec![source.clone()],
        },
        source.span,
    )
}

/// Passes `array_values($a)` where a value-list builtin reads an int-keyed hash local `$a`.
///
/// The rewrite happens before argument lowering, because these parameters are declared
/// `array` and the hash would otherwise reach the runtime already boxed.
fn value_list_arguments(
    ctx: &LoweringContext<'_, '_>,
    name: &str,
    args: &[crate::parser::ast::Expr],
) -> Option<Vec<crate::parser::ast::Expr>> {
    use crate::parser::ast::ExprKind;
    let canonical = builtin_key(name);
    let (index, any_keys) = VALUE_LIST_ARGUMENTS
        .iter()
        .find_map(|(builtin, index, any_keys)| (*builtin == canonical).then_some((*index, *any_keys)))?;
    let arg = args.get(index)?;
    let ExprKind::Variable(local) = &arg.kind else {
        return None;
    };
    let mut local_type = ctx.local_type(local);
    if !matches!(local_type.codegen_repr(), PhpType::AssocArray { .. }) {
        // A gradual helper (the sort of a boxed list) leaves the storage boxed `Mixed` while the
        // checker still knows the hash the read sees; the checked type decides the rewrite.
        if let Some(read) = ctx
            .local_value_read_types
            .get(&(ctx.loop_storage_scope.clone(), arg.span, local.to_string()))
        {
            if matches!(read.codegen_repr(), PhpType::AssocArray { .. }) {
                local_type = read.clone();
            }
        }
    }
    let concrete_hash = matches!(local_type.codegen_repr(), PhpType::AssocArray { .. });
    if !is_int_keyed_hash(&local_type) && !(any_keys && concrete_hash) {
        return None;
    }
    let callee = args.first();
    if crate::builtins::call_user_func_equivalent(&canonical) == "call_user_func_array"
        && !values_keep_bindings(ctx, &local_type, callee)
    {
        return None;
    }
    let mut rewritten = args.to_vec();
    rewritten[index] = array_values_call(arg);
    Some(rewritten)
}

/// Reports whether calling `callee` with the values of `hash` binds what its entries would.
///
/// `array_values` copies a reference entry as its current value, so a by-reference parameter
/// would no longer write back into the referenced variable. Only a `mixed` hash holds
/// references, so any other hash is safe. A `mixed` one is safe only when the callee is known
/// here to take nothing by reference.
fn values_keep_bindings(
    ctx: &LoweringContext<'_, '_>,
    hash: &PhpType,
    callee: Option<&crate::parser::ast::Expr>,
) -> bool {
    let PhpType::AssocArray { value, .. } = hash.codegen_repr() else {
        return false;
    };
    if !matches!(value.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return true;
    }
    callee.is_some_and(|callee| callee_takes_nothing_by_reference(ctx, callee))
}

/// Reports whether a `call_user_func_array` callee is known here to bind nothing by reference.
///
/// A function name and a closure literal answer from their declaration. Every other callee
/// the descriptor invoker resolves (a callable array, `"Class::method"`, a first-class
/// callable, a tracked callable local) or an invokable object answers from that signature. A
/// ternary, `?:`, `??`, or `match` answers only when every arm does. An extern function's
/// descriptor signature marks no parameter by reference whatever it declares, and an
/// unresolved callee may bind anything, so both answer `false`.
fn callee_takes_nothing_by_reference(
    ctx: &LoweringContext<'_, '_>,
    callee: &crate::parser::ast::Expr,
) -> bool {
    use crate::parser::ast::ExprKind;
    match &callee.kind {
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            callee_takes_nothing_by_reference(ctx, then_expr)
                && callee_takes_nothing_by_reference(ctx, else_expr)
        }
        ExprKind::ShortTernary { value, default } | ExprKind::NullCoalesce { value, default } => {
            callee_takes_nothing_by_reference(ctx, value)
                && callee_takes_nothing_by_reference(ctx, default)
        }
        ExprKind::Match { arms, default, .. } => {
            arms.iter().all(|(_, arm)| callee_takes_nothing_by_reference(ctx, arm))
                && default.as_deref().is_none_or(|arm| callee_takes_nothing_by_reference(ctx, arm))
        }
        ExprKind::StringLiteral(name) if callee_binds_no_reference(ctx, name) => true,
        ExprKind::Closure { params, variadic_by_ref, .. } => {
            !*variadic_by_ref && params.iter().all(|(_, _, _, by_ref)| !by_ref)
        }
        _ => {
            use crate::ir_lower::context::StaticCallableBinding;
            let binding = super::callable_tracking::static_callable_binding_for_expr(ctx, callee);
            if matches!(binding, Some(StaticCallableBinding::ExternFunction(_))) {
                return false;
            }
            // The descriptor lookup answers a variable from its tracked callable only, so an
            // invokable object held in a variable is resolved through its `__invoke`.
            use super::descriptor_invoke::{
                callable_descriptor_signature_for_expr, invokable_object_signature_for_expr,
            };
            callable_descriptor_signature_for_expr(ctx, callee)
                .or_else(|| invokable_object_signature_for_expr(ctx, callee))
                .is_some_and(|sig| !sig.ref_params.iter().any(|by_ref| *by_ref))
        }
    }
}

/// Replaces each int-keyed hash operand of a value-list result builtin with its values.
pub(super) fn adapt_operands(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    operands: &mut [ValueId],
    span: Span,
) {
    let canonical = builtin_key(canonical);
    let canonical = canonical.as_str();
    let renumbers = RENUMBERING_RESULTS.contains(&canonical) && shares_one_value_layout(ctx, operands);
    if VALUE_LIST_RESULTS.contains(&canonical) || renumbers {
        for index in 0..operands.len() {
            replace_with_values(ctx, operands, index, span);
        }
    }
    box_lists_next_to_a_mixed_list(ctx, canonical, operands, span);
}

/// Boxes each packed list of `array_merge(array<mixed>, array<int>, ...)` into an `array<mixed>`.
///
/// The native merge copies slots of one layout, and a list of boxed values (which may hold
/// reference cells php keeps in the result) cannot be merged with raw scalar slots. Boxing the
/// scalar side lets the boxed merge copy every slot, cells included.
fn box_lists_next_to_a_mixed_list(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    operands: &mut [ValueId],
    span: Span,
) {
    if canonical != "array_merge" || !merge_mixes_boxed_and_scalar_lists(|index| {
        operands.get(index).map(|operand| ctx.builder.value_php_type(*operand).codegen_repr())
    }) {
        return;
    }
    for operand in operands.iter_mut() {
        let ty = ctx.builder.value_php_type(*operand).codegen_repr();
        if matches!(&ty, PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed)
            || matches!(&ty, PhpType::AssocArray { .. })
        {
            continue;
        }
        let source = LoweredValue { value: *operand, ir_type: ctx.builder.value_type(*operand) };
        let acquired = crate::ir_lower::ownership::acquire_if_refcounted(ctx, source, Some(span));
        let boxed = ctx.emit_owned_value(
            Op::ArrayToMixed,
            vec![acquired.value],
            None,
            PhpType::Array(Box::new(PhpType::Mixed)),
            Op::ArrayToMixed.default_effects(),
            Some(span),
        );
        let original = LoweredValue { value: *operand, ir_type: ctx.builder.value_type(*operand) };
        crate::ir_lower::ownership::release_if_owned(ctx, original, Some(span));
        *operand = boxed.value;
    }
}

/// Reports whether every operand (read by index) is a packed list of a scalar or boxed element
/// and at least one is an `array<mixed>` next to one that is not.
pub(super) fn merge_mixes_boxed_and_scalar_lists(
    operand_type: impl Fn(usize) -> Option<PhpType>,
) -> bool {
    // The checker types the merge as its FIRST operand, so only a leading `array<mixed>` makes
    // the boxed result agree with the checked type.
    let mut boxed = false;
    let mut scalar = false;
    let mut hash_first = false;
    let mut index = 0;
    while let Some(ty) = operand_type(index) {
        match ty {
            PhpType::Array(element) => match element.codegen_repr() {
                PhpType::Mixed if index == 0 => boxed = true,
                PhpType::Mixed => {}
                PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str => scalar = true,
                _ => return false,
            },
            // An int-keyed hash of boxed values (a list that took a reference element) merges
            // through the boxed merge, which takes exactly two operands.
            PhpType::AssocArray { key, value }
                if index == 0
                    && key.codegen_repr() == PhpType::Int
                    && value.codegen_repr() == PhpType::Mixed =>
            {
                boxed = true;
                hash_first = true;
            }
            _ => return false,
        }
        index += 1;
    }
    boxed && scalar && (!hash_first || index == 2)
}

/// Reports whether every operand is a packed list or an int-keyed hash of one value layout,
/// with at least one hash among them.
fn shares_one_value_layout(ctx: &LoweringContext<'_, '_>, operands: &[ValueId]) -> bool {
    let mut layout = None;
    let mut saw_hash = false;
    for operand in operands {
        let value = match ctx.builder.value_php_type(*operand).codegen_repr() {
            PhpType::Array(element) => element.codegen_repr(),
            PhpType::AssocArray { key, value } if key.codegen_repr() == PhpType::Int => {
                saw_hash = true;
                value.codegen_repr()
            }
            _ => return false,
        };
        if *layout.get_or_insert_with(|| value.clone()) != value {
            return false;
        }
    }
    saw_hash
}

/// Reports whether this builtin's result is rebuilt from a packed list after adaptation.
fn adapts_result(canonical: &str) -> bool {
    VALUE_LIST_RESULTS.contains(&canonical)
        || RENUMBERING_RESULTS.contains(&canonical)
        || canonical == "array_pad"
}

/// Returns the packed type the runtime builds when a value-list builtin read adapted operands.
///
/// The call is emitted with this type, and `reconcile_result` converts it to `checked`.
pub(super) fn emitted_result_type(
    ctx: &LoweringContext<'_, '_>,
    canonical: &str,
    operands: &[ValueId],
    checked: Option<&PhpType>,
) -> Option<PhpType> {
    let canonical = builtin_key(canonical);
    let canonical = canonical.as_str();
    if !adapts_result(canonical) || !checked.is_some_and(is_int_keyed_hash) {
        return None;
    }
    let first = ctx.builder.value_php_type(*operands.first()?).codegen_repr();
    if RENUMBERING_RESULTS.contains(&canonical)
        && operands.iter().any(|operand| ctx.builder.value_php_type(*operand).codegen_repr() != first)
    {
        return None;
    }
    matches!(first, PhpType::Array(_)).then_some(first)
}

/// Converts a packed result back to the int-keyed hash the checker typed the call as.
pub(super) fn reconcile_result(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    call: LoweredValue,
    span: Span,
) -> LoweredValue {
    let canonical = builtin_key(canonical);
    let canonical = canonical.as_str();
    if !adapts_result(canonical) {
        return call;
    }
    let Some(checked) = ctx.builtin_call_type_at(span).cloned() else {
        return call;
    };
    let PhpType::AssocArray { value: checked_value, .. } = checked.codegen_repr() else {
        return call;
    };
    let PhpType::Array(element) = ctx.builder.value_php_type(call.value).codegen_repr() else {
        return call;
    };
    if element.codegen_repr() != checked_value.codegen_repr() {
        return call;
    }
    // `ArrayToHash` consumes its operand. The call result keeps its own release, so the
    // conversion takes a reference of its own.
    let source = crate::ir_lower::ownership::acquire_if_refcounted(ctx, call, Some(span));
    ctx.emit_owned_value(
        Op::ArrayToHash,
        vec![source.value],
        None,
        PhpType::AssocArray {
            key: Box::new(PhpType::Int),
            value: element,
        },
        Op::ArrayToHash.default_effects(),
        Some(span),
    )
}

/// Returns the case-folded builtin name without a leading namespace separator.
fn builtin_key(name: &str) -> String {
    crate::names::php_symbol_key(name.trim_start_matches('\\'))
}

/// Reports whether `ty` is stored as a hash keyed only by integers.
fn is_int_keyed_hash(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::AssocArray { key, .. } if key.codegen_repr() == PhpType::Int)
}

/// Replaces operand `index` with a packed copy of its values when it is an int-keyed hash.
fn replace_with_values(
    ctx: &mut LoweringContext<'_, '_>,
    operands: &mut [ValueId],
    index: usize,
    span: Span,
) {
    let Some(source) = operands.get(index).copied() else {
        return;
    };
    let PhpType::AssocArray { key, value } = ctx.builder.value_php_type(source).codegen_repr() else {
        return;
    };
    if key.codegen_repr() != PhpType::Int {
        return;
    }
    let values = ctx.emit_owned_value(
        Op::RuntimeCall,
        vec![source],
        Some(crate::ir::Immediate::RuntimeCall(
            crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::ArrayValues),
        )),
        PhpType::Array(value),
        crate::ir_lower::effects_lookup::runtime_effects(),
        Some(span),
    );
    let source = LoweredValue {
        value: source,
        ir_type: ctx.builder.value_type(source),
    };
    crate::ir_lower::ownership::release_if_owned(ctx, source, Some(span));
    operands[index] = values.value;
}

/// Rebuilds the int-keyed hash a renumbering builtin's receiver keeps after the call returned.
///
/// `usort`, `array_unshift`, and `array_splice` only run on packed lists, so their argument
/// lowering copied an int-keyed hash's values. Where the checker kept the hash, the copy's
/// result is rebuilt under keys `0..n-1`, exactly what PHP renumbers them to. A copy staged in a
/// hidden temporary replaces the local; a splice that ran on the local is rebuilt in place.
pub(super) fn restore_pending_receiver_hash(ctx: &mut LoweringContext<'_, '_>, span: Span) {
    let Some(pending) = ctx.pending_receiver_layout.take() else {
        return;
    };
    let crate::ir_lower::context::PendingReceiverLayout { local, staged, layout } = pending;
    let Some(staged) = staged else {
        let list = ctx.load_local(&local, Some(span));
        let rebuilt = ctx.emit_value(
            Op::ArrayToHash,
            vec![list.value],
            None,
            layout.clone(),
            Op::ArrayToHash.default_effects(),
            Some(span),
        );
        ctx.store_retyped_container_local(&local, rebuilt, layout, Some(span));
        return;
    };
    // The temporary keeps its own reference to the sorted list; the conversion takes another,
    // and the local's previous hash is released before the rebuilt one replaces it.
    let list = ctx.load_local(&staged, Some(span));
    let list = crate::ir_lower::ownership::acquire_if_refcounted(ctx, list, Some(span));
    let rebuilt = ctx.emit_value(
        Op::ArrayToHash,
        vec![list.value],
        None,
        layout.clone(),
        Op::ArrayToHash.default_effects(),
        Some(span),
    );
    if let Some(slot) = ctx.local_slots.get(&local).copied() {
        ctx.release_stored_local_value_before_overwrite(&local, slot, &ctx.builder.local_php_type(slot), Some(span));
    }
    ctx.store_retyped_container_local(&local, rebuilt, layout, Some(span));
}
