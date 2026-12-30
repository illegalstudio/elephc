//! Purpose:
//! Callable descriptor argument-container and reference-marker lowering.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Returns true when the EIR backend has descriptor dispatch for this callback type.
///
/// A `Mixed`/`Union` callback (e.g. a callable read back from an untyped property)
/// is routed here too: the codegen `callable_descriptor_invoke` unboxes it and
/// dispatches by runtime tag (string function name or closure descriptor), so the
/// robust descriptor path is preferred over the `Op::ExprCall` fallback, which has
/// no Mixed arm.
pub(super) fn descriptor_callback_php_type_supported(php_type: &PhpType) -> bool {
    matches!(
        php_type,
        PhpType::Str
            | PhpType::Callable
            | PhpType::Array(_)
            | PhpType::Object(_)
            | PhpType::Mixed
            | PhpType::Union(_)
    )
}

/// Builds the descriptor-invoker argument container for `call_user_func()`.
///
/// Every argument shape has a container form, so this never declines. Named arguments and
/// spreads build a key-normalized boxed hash; plain positional arguments build an indexed
/// array. Callers depend on that totality, because the callback is already published in the
/// unwind chain by the time the container is built and abandoning the lowering here would either
/// leave an owner record behind or re-evaluate the callback expression on a fallback path.
///
/// A spread of a string-keyed array therefore lands in the hash container just as written-out
/// named arguments do, which is what `$obj->$method(...$named)` and `$class::method(...$named)`
/// need, since each desugars into a `call_user_func` through here (issue #685); the runtime
/// walk binds the source's actual keys rather than trusting its static type.
pub(super) fn lower_descriptor_invoker_arg_container_for_call_user_func(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    sig: Option<&FunctionSig>,
    native_references: bool,
    span: Span,
) -> LoweredValue {
    if crate::types::call_args::has_named_args(args)
        || descriptor_args_need_runtime_unpack_keys(args)
    {
        return lower_named_descriptor_invoker_arg_container(ctx, args, sig, native_references, span);
    }
    lower_indexed_descriptor_invoker_arg_array(ctx, args, sig, native_references, span)
}

/// Builds an indexed `array<mixed>` container for spread-free positional arguments.
///
/// The array is published for the whole construction: it is the only owner of every argument
/// already inserted, and a later argument expression can throw into a catch in this same frame.
/// It is reloaded from the published slot after every insertion, because growth reallocates the
/// payload and writes the new pointer back into that slot.
pub(super) fn lower_indexed_descriptor_invoker_arg_array(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    sig: Option<&FunctionSig>,
    native_references: bool,
    span: Span,
) -> LoweredValue {
    let elem_ty = PhpType::Mixed;
    let array_ty = PhpType::Array(Box::new(elem_ty.clone()));
    let array = ctx.emit_value(
        Op::ArrayNew,
        Vec::new(),
        Some(Immediate::Capacity(args.len() as u32)),
        array_ty.clone(),
        Op::ArrayNew.default_effects(),
        Some(span),
    );
    let owner = publish_constructed_container(ctx, array, span);
    let mut positional_index = 0usize;
    for arg in args {
        let value = lower_signature_invoker_ref_arg_marker(ctx, sig, positional_index, arg, native_references)
            .unwrap_or_else(|| {
                let value = lower_expr(ctx, arg);
                coerce_variadic_tail_value(ctx, value, &array_ty, arg.span)
            });
        let array = load_published_container(ctx, owner, array_ty.clone(), arg.span);
        ctx.emit_void(
            Op::ArrayPush,
            vec![array.value, value.value],
            None,
            Op::ArrayPush.default_effects(),
            Some(arg.span),
        );
        ctx.refresh_argument_array_guard(array, arg.span);
        crate::ir_lower::stmt::release_indexed_array_write_operand(ctx, Some(&elem_ty), value, arg.span);
        positional_index += 1;
    }
    take_published_container(ctx, owner, array_ty, span)
}

/// Builds a boxed hash argument container for named `call_user_func()` args.
///
/// The hash is published exactly like the indexed container, and reloaded before every insertion.
/// A spread is merged in through the shared descriptor unpack walk, which reads any physical
/// array representation and binds integer keys positionally and string keys by name, so the typed
/// builder covers `f(...$a, name: $x)` without abandoning the callback the caller has already
/// published. Reference markers and the string-transfer rule stay signature-driven.
pub(super) fn lower_named_descriptor_invoker_arg_container(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    sig: Option<&FunctionSig>,
    native_references: bool,
    span: Span,
) -> LoweredValue {
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(args.len() as u32)),
        hash_ty.clone(),
        Op::HashNew.default_effects(),
        Some(span),
    );
    let owner = publish_constructed_container(ctx, hash, span);
    let state = begin_descriptor_unpack(ctx, owner, hash_ty.clone(), span);
    let mb_variables = sig.is_some_and(|signature| {
        crate::types::first_class_callable_builtin_sig("mb_convert_variables").as_ref()
            == Some(signature)
    });
    // The runtime key counter owns the argument numbering. This compile-time index only
    // selects a by-reference signature slot and, exactly as before, counts explicit
    // positional arguments rather than unpacked entries.
    let mut positional_index = 0usize;
    for arg in args {
        match &arg.kind {
            ExprKind::Spread(inner) => {
                let by_ref_origin = (mb_variables && positional_index >= 2)
                    .then(|| crate::ir_lower::stmt::promote_by_ref_foreach_source(ctx, inner, true))
                    .flatten();
                let source = lower_expr(ctx, inner);
                lower_descriptor_unpack_source(ctx, &state, source, arg.span, by_ref_origin);
            }
            ExprKind::NamedArg { name, value } => {
                let key = lower_string_literal(ctx, name, arg);
                let param_index = sig.and_then(|sig| {
                    let regular_param_count = crate::types::call_args::regular_param_count(sig);
                    crate::types::call_args::named_param_index(sig, regular_param_count, name)
                        .or_else(|| {
                            (sig.variadic.is_some() && variadic_param_is_by_ref(sig))
                                .then_some(regular_param_count)
                        })
                });
                // `call_user_func*` binds named values by value: a plain named argument must
                // become a container value, not a reference marker, so the invoker can warn and
                // hand the callee a temporary. Direct dynamic calls keep their native references.
                let value = if native_references {
                    if let Some(index) = param_index {
                        lower_signature_invoker_ref_arg_marker(ctx, sig, index, value, native_references)
                    } else if sig.is_none() {
                        lower_signature_invoker_ref_arg_marker(ctx, None, 0, value, native_references)
                    } else {
                        None
                    }
                } else {
                    None
                }
                .unwrap_or_else(|| lower_expr(ctx, value));
                bind_descriptor_unpack_named(ctx, &state, key, value, None, arg.span);
            }
            _ => {
                let value = lower_signature_invoker_ref_arg_marker(
                    ctx,
                    sig,
                    positional_index,
                    arg,
                    native_references,
                )
                .unwrap_or_else(|| lower_expr(ctx, arg));
                positional_index += 1;
                bind_descriptor_unpack_positional(ctx, &state, value, None, arg.span);
            }
        }
    }
    let hash = load_published_container(ctx, owner, hash_ty, span);
    let boxed = ctx.box_value_as_mixed(hash, PhpType::Mixed, Some(span));
    retire_owned_call_operand(ctx, owner, span);
    boxed
}

/// Evaluates the arguments of a call php-src refuses once they are bound, a runtime spread among
/// them, and answers whether the call counts as passing arguments: with `counts_named`, whether
/// any value was bound (`newInstanceArgs()` counts every element of its array), otherwise whether
/// any binds positionally, as php-src's `ZEND_NUM_ARGS()` counts. A spread binds its integer keys
/// positionally and its string keys by name, through the shared unpack walk that also throws
/// PHP's unpacking `Error`s. Every value stays in the published container until the count was
/// read, then the container is released. Answers `None` when an argument left the block (it
/// threw).
pub(super) fn lower_discarded_args_count(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    counts_named: bool,
    span: Span,
) -> Option<LoweredValue> {
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(args.len() as u32)),
        hash_ty.clone(),
        Op::HashNew.default_effects(),
        Some(span),
    );
    let owner = publish_constructed_container(ctx, hash, span);
    let state = begin_descriptor_unpack(ctx, owner, hash_ty, span);
    for arg in args {
        if ctx.builder.insertion_block_is_terminated() {
            return None;
        }
        match &arg.kind {
            ExprKind::Spread(inner) => {
                let source = lower_expr(ctx, inner);
                lower_descriptor_unpack_source(ctx, &state, source, arg.span, None);
            }
            ExprKind::NamedArg { name, value } => {
                let key = lower_string_literal(ctx, name, arg);
                let value = lower_expr(ctx, value);
                bind_descriptor_unpack_named(ctx, &state, key, value, None, arg.span);
            }
            _ => {
                let value = lower_expr(ctx, arg);
                bind_descriptor_unpack_positional(ctx, &state, value, None, arg.span);
            }
        }
    }
    if ctx.builder.insertion_block_is_terminated() {
        return None;
    }
    let counted = if counts_named {
        descriptor_unpack_bound_any(ctx, &state, span)
    } else {
        descriptor_unpack_bound_positional(ctx, &state, span)
    };
    retire_owned_call_operand(ctx, owner, span);
    Some(counted)
}

/// Returns the variable name when this literal argument should be passed by reference.
pub(super) fn invoker_ref_arg_variable<'a>(
    _ctx: &LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    index: usize,
    item: &'a Expr,
) -> Option<&'a str> {
    let ExprKind::Variable(name) = &item.kind else {
        return None;
    };
    if let Some(sig) = sig {
        let regular_param_count = crate::types::call_args::regular_param_count(sig);
        let variadic_reference = index >= regular_param_count && variadic_param_is_by_ref(sig);
        if !sig.ref_params.get(index).copied().unwrap_or(false) && !variadic_reference {
            return None;
        }
    }
    Some(name.as_str())
}

/// Emits a signature-driven reference marker after normalizing its caller storage.
pub(super) fn lower_signature_invoker_ref_arg_marker(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    index: usize,
    item: &Expr,
    native_references: bool,
) -> Option<LoweredValue> {
    if native_references && sig.is_some_and(|sig| {
        let regular = crate::types::call_args::regular_param_count(sig);
        (index >= regular && variadic_param_is_by_ref(sig))
            || sig.ref_params.get(index).copied().unwrap_or(false)
    }) && is_native_selection_reference_argument(ctx, item)
    {
        let alias = stage_native_selection_reference(ctx, item);
        return Some(lower_invoker_ref_variadic_arg_marker(ctx, &alias, item.span));
    }
    let var_name = invoker_ref_arg_variable(ctx, sig, index, item)?;
    if sig.is_none() && !ctx.is_ref_bound_local(var_name)
        && ctx.local_is_promotable_to_ref_cell(var_name)
    {
        // An unknown target can accept an untyped reference or a variadic tail and retype it.
        return Some(lower_invoker_ref_variadic_arg_marker(ctx, var_name, item.span));
    }
    if let Some(sig) = sig {
        let regular_param_count = crate::types::call_args::regular_param_count(sig);
        let expects_mixed = (index >= regular_param_count && variadic_param_is_by_ref(sig))
            || sig
                .params
                .get(index)
                .is_some_and(|(_, ty)| matches!(ty, PhpType::Mixed));
        if expects_mixed
            && ctx.boxed_reference_promotion_is_authorized(var_name, item.span)
            && !ctx.is_ref_bound_local(var_name)
            && ctx.local_is_promotable_to_ref_cell(var_name)
        {
            ctx.promote_local_mixed_ref_cell(var_name, Some(item.span));
        }
    }
    Some(lower_invoker_ref_arg_marker(ctx, var_name, item.span))
}

/// Emits an invoker reference-cell marker for a local variable argument.
///
/// The marker points at the local's own storage, so the callee writes straight back into the
/// caller's slot using the selected compiled parameter ABI. PHP only checks a parameter's
/// type at entry; a later incompatible retyping needs boxed storage or an explicit refusal.
pub(super) fn lower_invoker_ref_arg_marker(
    ctx: &mut LoweringContext<'_, '_>,
    var_name: &str,
    span: Span,
) -> LoweredValue {
    lower_invoker_ref_arg_marker_at(ctx, var_name, RefArgStorage::AsDeclared, span)
}

/// Emits the marker for an argument absorbed by a BY-REFERENCE VARIADIC tail, widening the
/// local to a boxed `Mixed` reference cell first.
///
/// `&...$items` writes through
/// `$items[n]`, an untyped element of an `array<mixed>`, so it may store a value of any type
/// into a caller local currently holding something else -- `function r(&...$items) { $items[0] =
/// "s"; }` called with an `int` local is ordinary PHP. Pointing the marker at the local's
/// concrete storage made that write land in a slot sized and typed for the OLD value: a string
/// written over an `I64` slot read back as the string's pointer and printed as an integer, with
/// no diagnostic (issue #1062).
///
/// A known signature can preserve its selected concrete ABI. An unknown target uses the same
/// widening because its storage contract is unavailable until descriptor dispatch.
///
/// `promote_local_mixed_ref_cell` is idempotent and is the same helper PDO's `bindColumn` /
/// `bindParam` use for exactly this situation.
pub(super) fn lower_invoker_ref_variadic_arg_marker(
    ctx: &mut LoweringContext<'_, '_>,
    var_name: &str,
    span: Span,
) -> LoweredValue {
    lower_invoker_ref_arg_marker_at(ctx, var_name, RefArgStorage::WidenedToMixed, span)
}

/// How wide the reference cell behind an invoker ref-arg marker has to be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RefArgStorage {
    /// The callee writes at the parameter's declared type, so the local keeps its own storage.
    AsDeclared,
    /// The callee may write any type, so the local is boxed before it is aliased.
    WidenedToMixed,
}

/// Builds the marker for a program global, whose boxed value lives in its symbol.
///
/// The alias slot a function declares for `global $x` never holds the value, so the marker must
/// name the symbol. A request superglobal keeps a raw hash instead of a box and is passed by value.
fn lower_invoker_global_ref_arg_marker(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    span: Span,
) -> LoweredValue {
    if ctx.global_alias_type(name) != PhpType::Mixed {
        let value = ctx.load_local(name, Some(span));
        return ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span));
    }
    let global = ctx.intern_global_name(name);
    let effects = Op::InvokerRefArg.default_effects() | crate::ir::Effects::READS_GLOBAL;
    ctx.emit_value(
        Op::InvokerRefArg, Vec::new(), Some(Immediate::GlobalName(global)),
        PhpType::Mixed, effects, Some(span),
    )
}

/// Builds the runtime marker that lets a callee update a caller-local reference cell.
///
/// `storage` selects whether the caller slot keeps its declared representation or is widened
/// to boxed `Mixed`; the marker carries the local slot and source span into the invoker array.
fn lower_invoker_ref_arg_marker_at(
    ctx: &mut LoweringContext<'_, '_>,
    var_name: &str,
    storage: RefArgStorage,
    span: Span,
) -> LoweredValue {
    if ctx.local_uses_global_storage(var_name) && !ctx.is_ref_bound_local(var_name) {
        return lower_invoker_global_ref_arg_marker(ctx, var_name, span);
    }
    if storage == RefArgStorage::WidenedToMixed {
        ctx.promote_local_mixed_ref_cell(var_name, Some(span));
    }
    let php_type = ctx.local_type(var_name);
    let slot = ctx.declare_local(var_name, php_type);
    ctx.emit_value(
        Op::InvokerRefArg,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        PhpType::Mixed,
        Op::InvokerRefArg.default_effects(),
        Some(span),
    )
}
