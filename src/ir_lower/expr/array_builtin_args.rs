//! Purpose:
//! Array mutation and comparator-specific builtin argument lowering.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

mod packed_layout;

use packed_layout::*;
pub(super) use packed_layout::{
    int_keyed_hash_receiver_type, plan_key_sort_args, reindex_lowered_splice_receiver,
};

/// Reports source-located storage incompatibility when boxed parameters reach a typed hash push.
pub(super) fn validate_typed_array_push_operands(
    ctx: &LoweringContext<'_, '_>, def: &crate::builtins::registry::BuiltinDef,
    operands: &[crate::ir::ValueId], span: Span,
) {
    if !matches!(def.spec.semantics.lowering,
        crate::builtins::semantics::BuiltinLowering::Runtime(
            crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::ArrayPush)))
    { return; }
    let Some(receiver) = operands.first() else { return; };
    let PhpType::AssocArray { value, .. } = ctx.builder.value_php_type(*receiver).codegen_repr()
        else { return; };
    if matches!(value.codegen_repr(), PhpType::Mixed | PhpType::Iterable) { return; }
    if operands.iter().skip(1).any(|value|
        ctx.builder.value_php_type(*value).codegen_repr() == PhpType::Mixed)
    {
        crate::ir_lower::diagnostics::refuse(span,
            "array_push() values must match the associative receiver entry type; use mixed entries for boxed values");
    }
}

/// Lowers `array_push($local, $value…)` as direct indexed-array mutations.
///
/// The fast path for the common receiver: a plain local already typed as an indexed array, where
/// the append can be emitted inline instead of going through the `runtime.array_push` call. Any
/// number of values is accepted, matching PHP's `array_push(array &$array, mixed ...$values)`;
/// each is appended in source order through its own `ArrayPush`, because an append may relocate
/// the array and the surrounding write-back has to run between values rather than once at the
/// end.
///
/// `array_push($a)` with no values is legal PHP and reads the length straight back.
pub(super) fn lower_static_array_push(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if php_symbol_key(name.trim_start_matches('\\')) != "array_push" || args.is_empty() {
        return None;
    }
    if crate::types::call_args::has_named_args(args) || args.iter().any(is_spread_arg) {
        return None;
    }
    let ExprKind::Variable(array_name) = &args[0].kind else {
        return None;
    };
    if !matches!(ctx.local_type(array_name).codegen_repr(), PhpType::Array(_)) {
        return None;
    }
    if ctx.load_local(array_name, Some(args[0].span)).ir_type != IrType::Heap(IrHeapKind::Array) {
        return None;
    }
    // Every value is lowered BEFORE the first append. PHP evaluates a call's arguments and only
    // then enters the function, so nothing an argument reads may observe an append this same
    // call performs: `$a = [10]; array_push($a, 1, count($a));` appends `1`, not `2`.
    // Interleaving the two loops was invisible while the arity was pinned at one value.
    let values: Vec<LoweredValue> = args[1..].iter().map(|arg| lower_expr(ctx, arg)).collect();
    for value in values {
        let appended = try_append_indexed_array_local_value(ctx, array_name, value, expr.span);
        debug_assert!(appended, "static array_push receiver stopped being an indexed array");
    }
    // PHP returns the new element count. Reading it from the final array rather than tracking it
    // across the appends also gives the value-less form its answer for free.
    let array_value = ctx.load_local(array_name, Some(args[0].span));
    Some(ctx.emit_value(
        Op::ArrayLen,
        vec![array_value.value],
        None,
        PhpType::Int,
        Op::ArrayLen.default_effects(),
        Some(expr.span),
    ))
}

/// Converts a packed indexed receiver of a KEY-PRESERVING sort to int-keyed hash storage.
///
/// php sorts with `zend_array_sort(Z_ARRVAL_P(array), <comparator>, renumber)`
/// (ext/standard/array.c). `sort()` passes `renumber = 1`; `natsort()` and `natcasesort()` pass
/// `0`, so php moves only the iteration order and leaves every key on its own value:
/// `natsort(["img12","img2"])` yields `{"1":"img2","0":"img12"}`, measured under `php -n` 8.5.6. A
/// packed array stores its keys implicitly as slot positions `0..n-1`, which cannot express that
/// permutation, so the receiver's STORAGE has to become a hash before the sort runs. Once it is
/// one, the backend's existing `__rt_hash_natsort` / `__rt_hash_natcasesort` relinkers — which
/// rewrite only the table's iteration chain — deliver php's answer with no new runtime code.
///
/// The conversion is the same `Op::ArrayToHash` pairing `lower_string_key_array_promotion` uses for
/// `$a["k"] = …` on a packed local: release the boxed owner, convert, store the result back. It is
/// emitted HERE, before the argument is lowered, so the by-reference receiver the call loads is
/// already the hash; and because it goes through `set_local_type`, the statement-level
/// representation fixed point sees the conversion and hoists it above any branch that hides it.
/// `Op::ArrayToHash` is idempotent, so a hoisted copy plus this one stay correct.
///
/// Which receivers move is `crate::types::key_preserving_sort_promotes`, the SAME predicate the
/// checker's `promote_indexed_local_for_key_preserving_sort` applies to the type environment: if
/// the two disagreed, one side would compile the local's later reads against a layout the other
/// never built.
pub(super) fn promote_key_preserving_sort_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
) {
    if args.len() != 1
        || crate::types::call_args::has_named_args(args)
        || args.iter().any(is_spread_arg)
    {
        return;
    }
    let ExprKind::Variable(local) = &args[0].kind else {
        return;
    };
    // A local that ALIASES other storage (`$s = &$r`, a `&$a` parameter) keeps the packed layout:
    // converting it rewrites storage every other name for it is still compiled against, which then
    // reads the hash header as elements — measured, `$r = ["img12","img2"]; $s = &$r; natsort($s);
    // json_encode($r)` printed `[5,0]`. The checker skips the same locals through
    // `active_ref_params`, so the two never disagree about what the receiver's storage is.
    if ctx.is_ref_bound_local(local) {
        return;
    }
    // Matched on the local's own recorded type, not on `codegen_repr()`, because the checker's
    // half matches the environment entry the same way: a shape that only COLLAPSES to `Array` is
    // promoted by neither, so the two can never end up compiling the local against different
    // storage.
    let PhpType::Array(elem_ty) = ctx.local_type(local) else {
        return;
    };
    if !crate::types::key_preserving_sort_promotes(name, &elem_ty) {
        return;
    }
    let span = args[0].span;
    let assoc_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Int),
        value: elem_ty,
    };
    let array_value = ctx.load_local(local, Some(span));
    ctx.prepare_mutated_local_owner(local, array_value, assoc_ty.clone(), Some(span));
    let hash = ctx.emit_value(
        Op::ArrayToHash,
        vec![array_value.value],
        None,
        assoc_ty.clone(),
        Op::ArrayToHash.default_effects(),
        Some(span),
    );
    ctx.store_prepared_mutated_local(local, hash, assoc_ty, Some(span));
}

/// Wraps `array|false` union arguments to array-taking builtins in an unbox-or-throw call.
///
/// The wrapped value is a raw array pointer typed with the union's array member, so the
/// consumer's lowering is untouched; a runtime `false` throws php's TypeError with the exact
/// message php composes, built here at compile time.
fn wrap_array_or_false_args(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    args: &[Expr],
    values: &mut [crate::ir::ValueId],
) {
    for &(name, index, param) in crate::builtins::array_or_false::ARRAY_OR_FALSE_ARG_SITES {
        if name != canonical {
            continue;
        }
        wrap_array_or_false_args_impl(ctx, name, param, index, args, values);
    }
}

/// Wraps ONE argument slot in the unbox-or-throw call when it carries an `array|false` union.
fn wrap_array_or_false_args_impl(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    param: Option<&str>,
    index: usize,
    args: &[Expr],
    values: &mut [crate::ir::ValueId],
) {
    let Some(&value) = values.get(index) else {
        return;
    };
    let ty = ctx.builder.value_php_type(value);
    let Some(member) = ty.array_or_false_member().cloned() else {
        return;
    };
    let span = args.get(index).map(|arg| arg.span);
    // A variadic argument has no name in php's wording: `array_merge(): Argument #2 must be
    // of type array, false given` — measured, no `($name)` segment.
    let message = match param {
        Some(param) => format!(
            "{}(): Argument #{} (${}) must be of type array, false given",
            name,
            index + 1,
            param
        ),
        None => format!(
            "{}(): Argument #{} must be of type array, false given",
            name,
            index + 1
        ),
    };
    let data = ctx.intern_string(&message);
    let message = ctx
        .builder
        .emit_with_effects(
            Op::ConstStr,
            Vec::new(),
            Some(Immediate::Data(data)),
            IrType::Str,
            PhpType::Str,
            Ownership::Persistent,
            Op::ConstStr.default_effects(),
            span,
        )
        .expect("const_str produces a value");
    // BORROWED, not owned: the unboxed pointer is the box's own storage, and the consuming
    // call's owned-argument release would otherwise free the array UNDER the box — measured as
    // `sort($d)` sorting freed memory after an earlier `in_array(..., $d)` had "released" it.
    let member_ir = crate::ir_lower::context::return_ir_type(&member);
    let wrapped = ctx
        .builder
        .emit_with_effects(
            Op::RuntimeCall,
            vec![value, message],
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(
                crate::builtins::array_or_false::EXPECT_ARRAY_ARG,
            ))),
            member_ir,
            member,
            Ownership::Borrowed,
            Op::RuntimeCall.default_effects(),
            span,
        )
        .expect("expect_array_arg produces a value");
    values[index] = wrapped;
}


/// Creates the variables a builtin's BY-REFERENCE parameters are about to bind.
///
/// `stream_socket_server($address, $errno, $errstr, ...)` names `$errno` and `$errstr` for the
/// callee to write into, and PHP creates them there rather than reading them: MEASURED on
/// `php -n` 8.5.6, which raises nothing for either, against the same two names read one line
/// earlier, which do warn. Without this they were ordinary reads, and `examples/udp-socket` and
/// `examples/udg-socket` each printed two warnings PHP does not.
///
/// The predicate is `by_ref`, not `writes`: `writes` marks the narrower write-ONLY subset
/// (`ref(Int) error_code`), while `preg_match`'s `$matches` is a plain `ref` the callee also
/// reads. PHP creates the variable for both, so the wider flag is the right one. Either way the
/// positions come from the registry, the single source `out_params` reads too, so the checker's
/// idea of which parameters are out-parameters and the lowering's cannot drift apart.
fn create_by_ref_arg_locals(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    args: &[Expr],
) {
    let Some(def) = crate::builtins::registry::lookup(canonical) else {
        return;
    };
    for (index, arg) in args.iter().enumerate() {
        let (target, param) = match &arg.kind {
            ExprKind::NamedArg { name, value } => (
                value.as_ref(),
                def.spec.params.iter().find(|param| param.name == name),
            ),
            _ => (arg, def.spec.params.get(index)),
        };
        let binds_by_ref = match param {
            Some(param) => param.by_ref,
            None => index >= def.spec.params.len() && def.spec.variadic_writes.is_some(),
        };
        if !binds_by_ref {
            continue;
        }
        let ExprKind::Variable(name) = &target.kind else {
            continue;
        };
        let declared = param.map(|param| crate::builtins::convert::builtin_param_php_type(def.spec, &param.ty));
        // A callee that FILLS the caller's array needs one handed over, not the boxed null every
        // other out-parameter starts as — and afterwards the local holds what it filled it with.
        // Both halves are the same shared answer the checker binds its own view to.
        // The preg family's output type depends on its flags, so the flag-aware answer is
        // asked first (the checker does the same); the shared filled-array answer backs it up.
        let filled = (index == 2)
            .then(|| crate::builtins::preg_capture_output_type(canonical, args))
            .flatten()
            .or_else(|| crate::builtins::by_ref_fill::filled_array_arg_type(canonical, index));
        // Only a variable the call CREATES is typed here. A defined one may also be read by an
        // earlier operand — `preg_match_all($p, $s, $s)` reads `$s` as the subject — so its
        // output type is applied in source order by the call's capture lowering instead.
        let created = ctx.local_name_is_undefined(name) && !ctx.local_uses_global_storage(name);
        create_by_ref_arg_local(ctx, name, declared.as_ref(), target, filled.clone());
        if let Some(filled) = filled.filter(|_| created) {
            ctx.set_local_type(name, filled);
        }
    }
}

/// Appends one value to an indexed local while preserving its evolving storage type.
///
/// A heterogeneous append converts typed storage to Mixed before the write, republishes a
/// relocated pointer, updates the local type fact, and releases only an operand the write owned.
/// Returning `false` leaves non-indexed or boxed receivers for their ordinary builtin path.
pub(super) fn try_append_indexed_array_local_value(
    ctx: &mut LoweringContext<'_, '_>,
    array_name: &str,
    value: LoweredValue,
    span: Span,
) -> bool {
    if !matches!(ctx.local_type(array_name).codegen_repr(), PhpType::Array(_)) {
        return false;
    }
    // Re-read the local for every append: an earlier one may have replaced the slot's pointer,
    // and appending into the stale one would write to freed storage.
    let array_value = ctx.load_local(array_name, Some(span));
    if array_value.ir_type != IrType::Heap(IrHeapKind::Array) {
        return false;
    }
    // A packed record address or `null` appended to pointers is the pointer word, as in the
    // `$a[] = ...` statement.
    let array_ty = ctx.builder.value_php_type(array_value.value);
    let value = ctx.retype_value_for_container_element(&array_ty, value, Some(span));
    let (array_value, updated_ty, needs_storeback) =
        if crate::ir_lower::stmt::ref_bound_mixed_indexed_array_write(ctx, array_name, value) {
            (array_value, Some(ctx.local_type(array_name)), true)
        } else {
            crate::ir_lower::stmt::prepare_indexed_array_local_write(
                ctx,
                array_value,
                value,
                span,
            )
        };
    ctx.emit_void(
        Op::ArrayPush,
        vec![array_value.value, value.value],
        None,
        Op::ArrayPush.default_effects(),
        Some(span),
    );
    let elem_ty = crate::ir_lower::stmt::indexed_array_write_element_type(
        ctx,
        array_value,
        updated_ty.as_ref(),
    );
    crate::ir_lower::stmt::finish_indexed_array_local_write(
        ctx,
        array_name,
        array_value,
        updated_ty,
        needs_storeback,
        span,
    );
    crate::ir_lower::stmt::release_indexed_array_write_operand(
        ctx,
        elem_ty.as_ref(),
        value,
        span,
    );
    true
}

/// Lowers builtin call operands, applying builtin-specific preservation where source order matters.
pub(super) fn lower_builtin_call_args(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    debug_assert!(
        ctx.pending_receiver_layout.is_none(),
        "a builtin call path lowered renumbering arguments without restoring the receiver's hash"
    );
    // The contract's structural callback metadata names the comparator parameters php-src
    // does not call `$callback` (`$key_compare_func`, `$value_compare_func`).
    let callback_positions = crate::builtins::registry::lookup(&php_symbol_key(
        name.trim_start_matches('\\'),
    ))
    .map(crate::builtins::registry::callback_parameter_indices)
    .unwrap_or_default();
    let rewritten = builtin_string_callbacks_as_first_class(sig, args, &callback_positions);
    let args = rewritten.as_deref().unwrap_or(args);
    let normalized =
        declared_callable_callbacks_as_descriptors(ctx, sig, args, &callback_positions);
    let args = normalized.as_deref().unwrap_or(args);
    let mut operands = borrowed_string_args::try_lower(ctx, name, sig, args)
        .unwrap_or_else(|| lower_planned_builtin_call_args(ctx, name, sig, args));
    let canonical = php_symbol_key(name.trim_start_matches('\\'));
    coerce_null_operands_to_builtin_params(ctx, &canonical, args, &mut operands);
    let operands = preg_match_args::normalize_operands(ctx, &canonical, args, operands);
    let def = crate::builtins::registry::lookup(&canonical);
    let lowering = def.map(|def| def.spec.semantics.argument_lowering);
    let mut operands = match lowering {
        Some(crate::builtins::semantics::BuiltinArgumentLowering::BareArrayValues { arg, sole }) => {
            lower_bare_array_values_operand(ctx, sig, args, operands, arg, sole)
        }
        Some(crate::builtins::semantics::BuiltinArgumentLowering::WeakStringUnion { arg }) => {
            lower_weak_string_union_operand(ctx, args, operands, arg)
        }
        _ => operands,
    };
    // `array_chunk` without `preserve_keys` renumbers every chunk, and the checker types the
    // chunks as lists. The hash chunk runtime would build hashes, so an int-keyed hash passes
    // its values instead.
    if canonical == "array_chunk"
        && !chunk_preserves_keys(args)
        && checked_chunk_result_is_packed_values(ctx)
    {
        replace_int_keyed_hash_operand_with_packed_values(ctx, sig, args, &mut operands);
    }
    if let Some(def) = def {
        validate_array_chunk_element_layout(ctx, def, &operands,
            args.first().map_or_else(Span::dummy, |arg| arg.span));
    }
    let span = ctx.call_site_span.unwrap_or_else(|| args.first().map_or_else(Span::dummy, |arg| arg.span));
    super::int_keyed_hash_adapters::adapt_operands(ctx, &canonical, &mut operands, span);
    operands
}

/// Reports the existing indexed-string chunking limitation before target codegen.
fn validate_array_chunk_element_layout(
    ctx: &LoweringContext<'_, '_>, def: &crate::builtins::registry::BuiltinDef,
    operands: &[crate::ir::ValueId], span: Span,
) {
    if !matches!(def.spec.semantics.lowering,
        crate::builtins::semantics::BuiltinLowering::Runtime(
            crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::ArrayChunk)))
    { return; }
    if operands.first().is_some_and(|value| matches!(ctx.builder.value_php_type(*value),
        PhpType::Array(element) if element.codegen_repr() == PhpType::Str))
    {
        crate::ir_lower::diagnostics::refuse(span,
            "array_chunk() on indexed string arrays is not supported in AOT mode");
    }
}

/// Wraps a declared-`callable` value at a builtin callback position in
/// `__elephc_normalize_callable()`.
///
/// A declared callable is stored as the PHP value the caller passed (see
/// `declared_callables`), while the builtin callback runtimes take a descriptor whose signature
/// gives the callback result its static type. Normalizing at the call keeps that contract; the
/// stored value itself is unchanged. Spreads are left alone, as in
/// `builtin_string_callbacks_as_first_class`.
fn declared_callable_callbacks_as_descriptors(
    ctx: &LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    callback_positions: &[usize],
) -> Option<Vec<Expr>> {
    let sig = sig?;
    if args.iter().any(is_spread_arg) {
        return None;
    }
    let is_callable_param = |index: usize| {
        callback_positions.contains(&index)
            || sig.params.get(index).is_some_and(|(name, ty)| {
                name.trim_start_matches('$') == "callback"
                    || ty.codegen_repr() == PhpType::Callable
            })
    };
    let mut changed = false;
    let rewritten = args
        .iter()
        .enumerate()
        .map(|(index, arg)| {
            let (position, value) = match &arg.kind {
                ExprKind::NamedArg { name, value } => (
                    sig.params.iter().position(|(param, _)| param.trim_start_matches('$') == name),
                    value.as_ref(),
                ),
                _ => (Some(index), arg),
            };
            if !position.is_some_and(is_callable_param)
                || !super::declared_callables::expr_is_declared_callable(ctx, value)
            {
                return arg.clone();
            }
            changed = true;
            let normalized = Expr::new(
                ExprKind::FunctionCall {
                    name: crate::names::Name::unqualified("__elephc_normalize_callable"),
                    args: vec![value.clone()],
                },
                value.span,
            );
            match &arg.kind {
                ExprKind::NamedArg { name, .. } => Expr::new(
                    ExprKind::NamedArg { name: name.clone(), value: Box::new(normalized) },
                    arg.span,
                ),
                _ => normalized,
            }
        })
        .collect();
    changed.then_some(rewritten)
}

/// Replaces a NULL operand with what PHP coerces it to for an INTERNAL function's scalar
/// parameter.
///
/// php-src coerces null into a non-nullable scalar parameter of an internal function rather
/// than refusing: `strlen(null)` answers `int(0)` and `ord(null)` answers `int(0)`, each after
/// a `Passing null to parameter #N ... is deprecated` notice. USER functions do NOT get this —
/// `function f(int $v) {} f(null);` is an uncaught `TypeError` — which is why this is keyed to
/// the builtin registry and not to the shared argument coercion.
///
/// Without it a null operand reached the builtin's own EIR lowering, which has no null case
/// and PANICKED the compiler: `if ($c) { $x = "a"; } strlen($x);` — a program `php -n` 8.5.6
/// runs to `int(0)` — died with `strlen cannot lower checked operand type Void`. Adopting PHP's
/// semantics for undefined variables is what made that reachable; a conditionally assigned
/// variable is null on the path that skips the assignment, exactly as PHP says.
///
/// The operand it replaces is left in place and still runs: it is the `warned_null`
/// that raises `Warning: Undefined variable $x`, which PHP raises here too. Only the VALUE
/// handed to the builtin changes.
///
/// The DEPRECATION notice is not emitted — a measured, separate gap that elephc has for an
/// explicit `null` argument as well.
/// Builtins whose php implementation reads `ZEND_NUM_ARGS()`, so an explicit trailing `null` is
/// php-visibly different from an omitted argument and the operand must not be dropped.
///
/// MEASURED on `php -n` 8.5.6, and the whole difference is the deprecation:
///
/// ```text
/// stream_context_set_option($c, ['http' => [...]])        E_DEPRECATED, then bool(true)
/// stream_context_set_option($c, ['http' => [...]], null)  bool(true), and NO deprecation
/// ```
///
/// This is a list because nothing in the contract can express it: ZPP hands a `?T $x = null`
/// parameter a value plus an `is_null` flag, and whether a given C implementation consults that
/// flag or the argument count is a property of its BODY. A name belongs here only with a
/// measurement like the one above showing the two spellings differ.
const ARITY_SENSITIVE_BUILTINS: &[&str] = &["stream_context_set_option"];

fn coerce_null_operands_to_builtin_params(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    args: &[Expr],
    values: &mut Vec<crate::ir::ValueId>,
) {
    let Some(def) = crate::builtins::registry::lookup(canonical) else {
        return;
    };
    // A TRAILING null on a `?T $x = null` parameter is php's OMITTED argument, not a coerced
    // scalar: `substr("hello", 1, null)` answers `"ello"` and `umask(null)` reads the mask,
    // exactly as the shorter call does. Dropping the operand routes each builtin to the
    // omitted-argument branch its own lowering already has, instead of asking 33 lowerings to
    // learn a null case. MEASURED against `php -n` 8.5.6: coercing instead answered `""` for that
    // `substr`, `""` for `stream_get_contents($h, null)`, and copied nothing for
    // `stream_copy_to_stream($a, $b, null)`.
    //
    // Only from the END: a null in a middle position — `stream_copy_to_stream($a, $b, null, 4)` —
    // still has to reach the builtin, where the site's own "no bound" word is materialised.
    //
    // Only for a DECLARED SCALAR, which is where php's own two spellings coincide. For a `mixed`
    // parameter they do not: `stream_filter_append($h, "convert.base64-encode",
    // STREAM_FILTER_WRITE, null)` answers `false` while the same call with the argument OMITTED
    // answers a resource, because php's `convert.*` filters test the zval POINTER and it is null
    // only when nothing was supplied. ZPP gives a `?int $x = null` parameter a value plus an
    // `is_null` flag instead, and every builtin here reads that flag as "take the default".
    //
    // The dropped operand's INSTRUCTION stays in the IR and still runs, which is what keeps a
    // `warned_null` argument raising its `Warning: Undefined variable` before the call.
    //
    // And not at all for a builtin that reads the argument COUNT rather than the flag, because
    // for those the two spellings are php-visibly different — see `ARITY_SENSITIVE_BUILTINS`.
    while !ARITY_SENSITIVE_BUILTINS.contains(&canonical) {
        let Some(last) = values.len().checked_sub(1) else {
            break;
        };
        let Some(param) = def.spec.params.get(last) else {
            break;
        };
        if param.by_ref
            || !matches!(param.default, Some(crate::builtins::spec::DefaultSpec::Null))
            || !matches!(
                crate::builtins::convert::builtin_param_php_type(def.spec, &param.ty),
                PhpType::Int | PhpType::Str | PhpType::Float | PhpType::Bool
            )
        {
            break;
        }
        if !matches!(ctx.builder.value_php_type(values[last]), PhpType::Void) {
            break;
        }
        values.pop();
    }
    for (index, value) in values.iter_mut().enumerate() {
        let Some(param) = def.spec.params.get(index) else {
            break;
        };
        if param.by_ref {
            continue;
        }
        // A parameter php spells `?T $x = null` accepts null as a VALUE; only a non-nullable
        // scalar gets the coercion this function is named for. Reaching here means the null is
        // not trailing, so it could not be dropped above and the builtin's own lowering sees it.
        if matches!(param.default, Some(crate::builtins::spec::DefaultSpec::Null)) {
            continue;
        }
        if !matches!(ctx.builder.value_php_type(*value), PhpType::Void) {
            continue;
        }
        let Some(arg) = args.get(index) else {
            break;
        };
        let (coerced, type_label) =
            match crate::builtins::convert::builtin_param_php_type(def.spec, &param.ty) {
                PhpType::Str => (lower_string_literal(ctx, "", arg), "string"),
                PhpType::Int => (lower_int_literal(ctx, 0, arg), "int"),
                PhpType::Float => (lower_float_literal(ctx, 0.0, arg), "float"),
                PhpType::Bool => (lower_bool_literal(ctx, false, arg), "bool"),
                _ => continue,
            };
        // php-src's ZPP accepts null for a non-nullable scalar and raises this deprecation
        // before the function body; a strict file refuses the value instead (and the checker
        // owns that diagnostic). The warning is reported at the null's own line: measured on
        // php 8.5.10, `strlen(\n  null\n)` names the line holding `null`.
        if !crate::source::current_strict_types() {
            let message = format!(
                "{canonical}(): Passing null to parameter #{} (${}) of type {type_label} is deprecated",
                index + 1,
                param.name,
            );
            let diagnostic = Expr::new(
                ExprKind::FunctionCall {
                    name: "__elephc_builtin_deprecated".into(),
                    args: vec![Expr::new(ExprKind::StringLiteral(message), arg.span)],
                },
                arg.span,
            );
            let result = lower_expr(ctx, &diagnostic);
            crate::ir_lower::ownership::release_if_owned(ctx, result, Some(arg.span));
        }
        *value = coerced.value;
    }
}

/// Lowers a string literal naming a BUILTIN, at a `callable` parameter, as that builtin's
/// first-class callable: `array_filter($a, 'is_numeric')` as `array_filter($a, is_numeric(...))`.
///
/// The checker types a builtin named by string with the signature `is_numeric(...)` gets (see
/// `check_callback_builtin_call_in_engine_frame`). The lowering has to match it, because the
/// runtime resolves a callback STRING against user functions only: left as a string,
/// `array_filter` died at run time with "must be a valid callback", where `origin/main` had refused
/// the program at compile time — a regression, which this closes. In php the two spellings name the
/// same callable, so nothing observable changes; the first-class form is simply the one the backend
/// already builds a PHP-ABI wrapper for.
///
/// A builtin whose first-class form the backend cannot build yet (`usort` with `strcmp(...)`) is
/// then refused at compile time, loudly, instead of crashing at run time. Spreads are left alone:
/// which parameter a spread element lands on is not known here.
fn builtin_string_callbacks_as_first_class(
    sig: Option<&FunctionSig>,
    args: &[Expr],
    callback_positions: &[usize],
) -> Option<Vec<Expr>> {
    let sig = sig?;
    if args.iter().any(is_spread_arg) {
        return None;
    }
    // The builtin contracts type most callback parameters `mixed` — `array_filter`, `usort` and
    // `array_reduce` all do — so the type alone misses them. php-src names most of them
    // `$callback`; the contract's structural metadata (`callback_positions`) covers the rest.
    let is_callable_param = |index: usize| {
        callback_positions.contains(&index)
            || sig.params.get(index).is_some_and(|(name, ty)| {
                name.trim_start_matches('$') == "callback"
                    || ty.codegen_repr() == PhpType::Callable
            })
    };
    let builtin_callable = |literal: &Expr| -> Option<Expr> {
        let ExprKind::StringLiteral(function) = &literal.kind else { return None };
        if !crate::name_resolver::is_builtin_function(function) {
            return None;
        }
        let key = php_symbol_key(function.trim_start_matches('\\'));
        if crate::builtins::registry::first_class_callable_rejection(&key).is_some()
            || crate::types::first_class_callable_builtin_sig(&key).is_none()
        {
            return None;
        }
        Some(Expr::new(
            ExprKind::FirstClassCallable(CallableTarget::Function(crate::names::Name::from(
                function.clone(),
            ))),
            literal.span,
        ))
    };
    let mut rewritten: Option<Vec<Expr>> = None;
    for (position, arg) in args.iter().enumerate() {
        let (index, literal) = match &arg.kind {
            ExprKind::NamedArg { name, value } => {
                let Some(index) = sig.params.iter().position(|(param, _)| param == name) else {
                    continue;
                };
                (index, value.as_ref())
            }
            _ => (position, arg),
        };
        if !is_callable_param(index) {
            continue;
        }
        let Some(callable) = builtin_callable(literal) else { continue };
        let replacement = match &arg.kind {
            ExprKind::NamedArg { name, .. } => Expr::new(
                ExprKind::NamedArg { name: name.clone(), value: Box::new(callable) },
                arg.span,
            ),
            _ => callable,
        };
        rewritten.get_or_insert_with(|| args.to_vec())[position] = replacement;
    }
    rewritten
}

/// Replaces a bare-`array` operand with the owned `array<mixed>` list of its values.
///
/// See `BuiltinArgumentLowering::BareArrayValues` for why. A checked array read may still
/// have boxed nullable storage after a guard or coalescing assignment. A single concrete
/// container payload keeps its element/key contract through the existing typed unbox. Only
/// runtime-layout arrays use the generic values list; native typed arrays remain direct.
///
/// Ownership follows `coerce_operands_to_params`, which makes the same kind of substitution: every
/// by-value operand is rooted FIRST, because `array_values()` may throw and an unrooted owned
/// temporary evaluated earlier would then leak; the source is released if it was a temporary the
/// call owned, and the fresh list is rooted in its place.
fn lower_bare_array_values_operand(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    mut operands: Vec<crate::ir::ValueId>,
    arg: usize,
    sole: bool,
) -> Vec<crate::ir::ValueId> {
    if sole && (args.len() != 1 || args.iter().any(is_spread_arg)) {
        return operands;
    }
    let Some(&operand) = operands.get(arg) else {
        return operands;
    };
    if !ctx.builder.value_php_type(operand).is_php_array()
        && ctx.builder.value_type(operand) != IrType::Heap(crate::ir::IrHeapKind::Mixed)
    {
        return operands;
    }
    let span = args.first().map_or_else(crate::span::Span::dummy, |first| first.span);
    for index in 0..operands.len() {
        if sig.is_some_and(|sig| sig.ref_params.get(index).copied().unwrap_or(false)) {
            continue;
        }
        let lowered = LoweredValue {
            value: operands[index],
            ir_type: ctx.builder.value_type(operands[index]),
        };
        operands[index] = root_evaluated_call_argument(ctx, lowered, span).value;
    }
    let source = LoweredValue {
        value: operands[arg],
        ir_type: ctx.builder.value_type(operands[arg]),
    };
    let source_ty = ctx.builder.value_php_type(source.value).clone();
    let values = if let Some(payload_ty) = nullable_concrete_container_payload(&source_ty) {
        coerce_container_to_mixed_payload(ctx, source, &source_ty.codegen_repr(), &payload_ty, span)
    } else {
        let values = ctx.emit_owned_value(
            crate::ir::Op::RuntimeCall,
            vec![source.value],
            Some(crate::ir::Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(
                crate::ir::RuntimeFnId::ArrayValues,
            ))),
            PhpType::Array(Box::new(PhpType::Mixed)),
            crate::ir_lower::effects_lookup::runtime_effects(),
            Some(span),
        );
        release_coerced_source_if_owned(ctx, source, Some(span));
        values
    };
    operands[arg] = root_evaluated_call_argument(ctx, values, span).value;
    operands
}

/// Keeps the sole concrete container alternative of nullable physical storage.
fn nullable_concrete_container_payload(ty: &PhpType) -> Option<PhpType> {
    let PhpType::Union(members) = ty else { return None; };
    let mut non_null = members.iter().filter(|member| !matches!(member, PhpType::Void | PhpType::Never));
    let payload = non_null.next()?;
    if non_null.next().is_none() && matches!(payload, PhpType::Array(_) | PhpType::AssocArray { .. }) {
        Some(payload.clone())
    } else { None }
}

/// Lowers builtin operands through the builtin's own argument-lowering strategy.
fn lower_planned_builtin_call_args(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    // The checker uses this shared projection for literal positional unpacks. Builtins consume
    // individual values, so a projected tail must not be packed as a user-function variadic array.
    let expanded = crate::types::call_args::expand_planned_positional_spreads(args);
    let args = expanded.as_deref().unwrap_or(args);
    if is_empty_static_indexed_spread_arg(args) && zero_arity_call_signature(name, sig) {
        return Vec::new();
    }
    let canonical = php_symbol_key(name.trim_start_matches('\\'));
    if canonical == "eval" {
        return lower_eval_args(ctx, sig, args);
    }
    create_by_ref_arg_locals(ctx, &canonical, args);
    // A write-only parameter (`ref(Int) $error_code`) is declared `mixed` so the caller may pass
    // any value, but its storage after the call is the written type. Binding the lowering copy
    // here, before any branch runs, keeps every lowering shape — positional, named, spread,
    // materialized defaults — on the concrete slot the backend helpers write into.
    let writeback_sig = write_only_writeback_signature(&canonical, sig);
    let sig = writeback_sig.as_ref().or(sig);
    let argument_lowering = crate::builtins::registry::lookup(&canonical)
        .map(|def| def.spec.semantics.argument_lowering)
        .unwrap_or(crate::builtins::semantics::BuiltinArgumentLowering::Standard);
    // `proc_open()` boxes every operand for its prelude helper, which applies php-src's
    // strict or coercive conversions itself: binding a `string|false` cwd to the contract's
    // `?string` here would convert it before a strict-mode TypeError could be thrown.
    let value_slots = (canonical == "proc_open").then(|| sig.map(mixed_value_slots)).flatten();
    let sig = value_slots.as_ref().or(sig);
    // A spread of a run-time array cannot tell which trailing defaults it omits, so it binds
    // like a standard call: its length is checked (a catchable ArgumentCountError) and the
    // defaults it does not reach are materialized. A literal (keyed) spread still names the
    // omitted ones, and a by-reference PCNTL output keeps its own path.
    let argument_lowering = if matches!(argument_lowering,
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveOmitted
        | crate::builtins::semantics::BuiltinArgumentLowering::PcntlPreserveOmitted)
        && args.iter().any(|arg| matches!(&arg.kind, ExprKind::Spread(source)
            if !matches!(source.kind, ExprKind::ArrayLiteral(_)
                | ExprKind::ArrayLiteralAssoc(_) | ExprKind::ArrayLiteralMixed(_))))
        && !sig.is_some_and(|sig| sig.ref_params.iter().any(|by_ref| *by_ref))
    {
        crate::builtins::semantics::BuiltinArgumentLowering::Standard
    } else {
        argument_lowering
    };
    let output_locals = prepare_write_only_output_locals(ctx, &canonical, sig, args);
    let capture_regex_output = (canonical == "preg_match" || canonical == "preg_match_all")
        && !output_locals.is_empty();
    if matches!(argument_lowering,
        crate::builtins::semantics::BuiltinArgumentLowering::Standard
        | crate::builtins::semantics::BuiltinArgumentLowering::MaterializeDefaults
        | crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues
        | crate::builtins::semantics::BuiltinArgumentLowering::PreserveUncoerced
        | crate::builtins::semantics::BuiltinArgumentLowering::BareArrayValues { .. }
        | crate::builtins::semantics::BuiltinArgumentLowering::WeakStringUnion { .. }
    ) {
        if let Some(sig) = sig {
            if let Some(operands) = dynamic_spreads::lower_boxed_spread_args(ctx, sig, args, name,
                matches!(argument_lowering, crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues
                    | crate::builtins::semantics::BuiltinArgumentLowering::PreserveUncoerced)) {
                return operands;
            }
        }
    }
    if !crate::types::call_args::has_named_args(args)
        && !capture_regex_output
        && !matches!(argument_lowering,
            crate::builtins::semantics::BuiltinArgumentLowering::PcntlPreserveOmitted
            | crate::builtins::semantics::BuiltinArgumentLowering::PreserveOmitted
            | crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues
            | crate::builtins::semantics::BuiltinArgumentLowering::PreserveUncoerced)
    {
        if let Some(sig) = sig {
            // A trailing spread is lowered here, before the key-sort match below, so
            // `ksort($a, ...$flags)` never reached the promotion and a string flag was ignored.
            if matches!(argument_lowering,
                crate::builtins::semantics::BuiltinArgumentLowering::PreservePackedKeys
                | crate::builtins::semantics::BuiltinArgumentLowering::ReverseKeySort
                | crate::builtins::semantics::BuiltinArgumentLowering::UserValueSort)
            {
                if let Some(operands) = lower_promoted_spread_key_sort(ctx, &canonical, sig, args) {
                    return operands;
                }
                // `uksort($a, ...$cmp)` never reaches the key-sort match below. Promote the
                // leading packed local first so the shared spread path loads the hash.
                promote_leading_packed_sort_receiver(ctx, &canonical, sig, args);
            }
            if let Some(mut operands) = lower_positional_spread_args_with_signature(
                ctx, sig, args, Some(name), false, None, false,
            ) {
                if canonical == "usort" {
                    reindex_usort_receiver_after_arguments(ctx, Some(sig), args, &mut operands);
                }
                for (name, ty) in output_locals {
                    ctx.set_local_logical_type(&name, ty);
                }
                return operands;
            }
        }
    }
    let lowered = match argument_lowering {
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveUncoerced => {
            let storage = sig.cloned().map(|mut sig| {
                sig.declared_params.fill(false);
                sig
            });
            lower_args_with_signature_options(ctx, storage.as_ref(), args, true, false)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues => {
            lower_builtin_args_preserving_values(ctx, &canonical, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::MaterializeDefaults => {
            lower_args_with_signature(ctx, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::Count => {
            lower_count_args(ctx, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::Date => {
            lower_date_args(ctx, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::JsonSource => {
            lower_json_source_args(ctx, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::Getenv => {
            lower_refined_nullable_args(ctx, crate::ir::RuntimeFnId::Getenv, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveNullable => {
            match crate::builtins::registry::lookup(&canonical)
                .map(|def| def.spec.semantics.runtime_functions)
            {
                Some(crate::builtins::semantics::BuiltinRuntimeFunctions::One(target)) => {
                    lower_refined_nullable_args(ctx, target, sig, args)
                }
                _ => lower_args_with_signature(ctx, sig, args),
            }
        }
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveOmitted => {
            lower_args_with_signature_trimming_trailing_defaults(ctx, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::PcntlPreserveOmitted => {
            lower_args_with_signature_trimming_trailing_defaults(ctx, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::PregReplaceCallback
            if !crate::types::call_args::has_named_args(args)
                && !args.iter().any(is_spread_arg) =>
        {
            lower_preg_replace_callback_args(ctx, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::PositionalRegex
            if capture_regex_output =>
        {
            // Publish an owner at the output's source-order evaluation point, not
            // while preparing storage before earlier arguments have run.
            lower_args_with_signature_options_for_capture(
                ctx, sig, args, true, false,
                crate::builtins::preg_capture_output_type(&canonical, args).map(|ty| (2, ty)),
            )
        }
        crate::builtins::semantics::BuiltinArgumentLowering::PositionalRegex
            if !crate::types::call_args::has_named_args(args)
                && !args.iter().any(is_spread_arg) =>
        {
            args.iter()
                .enumerate()
                .map(|(index, arg)| {
                    let value = lower_expr(ctx, arg);
                    if index + 1 < args.len()
                        && !sig.is_some_and(|sig| {
                            sig.ref_params.get(index).copied().unwrap_or(false)
                        })
                    {
                        root_evaluated_call_argument(ctx, value, arg.span).value
                    } else {
                        value.value
                    }
                })
                .collect()
        }
        _ if canonical == "array_reverse" => {
            // `array_reverse` reads its argument. Box that value for the call without
            // retyping the local, so a later `asort` still sees the int-keyed hash.
            let mut operands = if args.iter().any(is_spread_arg) {
                lower_args_with_signature(ctx, sig, args)
            } else if !crate::types::call_args::has_named_args(args) {
                lower_positional_builtin_args_with_signature(ctx, sig, args)
            } else {
                lower_named_builtin_args_with_signature(ctx, sig, args)
            };
            box_int_keyed_hash_operand(ctx, sig, args, &mut operands);
            operands
        }
        _ if canonical == "array_unshift" =>
        {
            // `array_unshift` renumbers every integer key. An int-keyed hash of integers is
            // copied to packed storage after the other arguments ran, and the packed runtime
            // inserts into it. A hash of boxed values keeps the hash runtime.
            let int_values = int_keyed_hash_local(ctx, sig, args).is_some_and(|(_, packed, _)| {
                matches!(packed.codegen_repr(), PhpType::Array(element) if element.codegen_repr() == PhpType::Int)
            });
            let mut operands = if args.iter().any(is_spread_arg) {
                lower_args_with_signature(ctx, sig, args)
            } else if !crate::types::call_args::has_named_args(args) {
                lower_positional_builtin_args_with_signature(ctx, sig, args)
            } else {
                lower_named_builtin_args_with_signature(ctx, sig, args)
            };
            if int_values {
                reindex_usort_receiver_after_arguments(ctx, sig, args, &mut operands);
            }
            operands
        }
        _ if canonical == "array_walk" => {
            lower_array_walk_args(ctx, sig, args)
        }
        _ if matches!(canonical.as_str(), "array_slice" | "array_pad") => {
            let mut operands = if args.iter().any(is_spread_arg) {
                lower_args_with_signature(ctx, sig, args)
            } else if !crate::types::call_args::has_named_args(args) {
                lower_positional_builtin_args_with_signature(ctx, sig, args)
            } else {
                lower_named_builtin_args_with_signature(ctx, sig, args)
            };
            // `array_pad` keeps the hash. Its runtime returns that hash when no element is
            // added and renumbers only when padding actually happens.
            if canonical == "array_slice"
                && !slice_preserves_keys(args)
                && checked_slice_result_is_packed(ctx)
            {
                replace_int_keyed_hash_operand_with_packed_values(ctx, sig, args, &mut operands);
            }
            if canonical == "array_pad" {
                pack_non_int_hash_for_pad(ctx, sig, args, &mut operands);
            }
            operands
        }
        crate::builtins::semantics::BuiltinArgumentLowering::UserValueSort
            if canonical == "uasort" =>
        {
            lower_packed_key_preserving_sort_args(ctx, &canonical, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::UserValueSort
            if canonical == "usort" =>
        {
            // Lower the comparator first so it still sees the sorted hash keys.
            // `usort` then renumbers, which the indexed backend only accepts as a packed list.
            let mut operands = if args.iter().any(is_spread_arg) {
                lower_args_with_signature(ctx, sig, args)
            } else if !crate::types::call_args::has_named_args(args) {
                lower_user_value_sort_args(ctx, sig, args)
            } else {
                lower_named_builtin_args_with_signature(ctx, sig, args)
            };
            reindex_usort_receiver_after_arguments(ctx, sig, args, &mut operands);
            operands
        }
        crate::builtins::semantics::BuiltinArgumentLowering::UserValueSort
            if !crate::types::call_args::has_named_args(args)
                && !args.iter().any(is_spread_arg) =>
        {
            lower_user_value_sort_args(ctx, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::ReverseKeySort
        | crate::builtins::semantics::BuiltinArgumentLowering::PreservePackedKeys => {
            lower_packed_key_preserving_sort_args(ctx, &canonical, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::OpensslEncrypt => {
            prepare_openssl_encrypt_tag_local(ctx, args);
            if !crate::types::call_args::has_named_args(args)
                && !args.iter().any(is_spread_arg)
            {
                lower_positional_builtin_args_with_signature(ctx, sig, args)
            } else {
                lower_args_with_signature(ctx, sig, args)
            }
        }
        crate::builtins::semantics::BuiltinArgumentLowering::ArraySplice
            if !args.iter().any(is_spread_arg) =>
        {
            lower_array_splice_args(ctx, sig, args)
        }
        _ if canonical == "array_splice" => {
            let pre_type = int_keyed_hash_receiver_type(ctx, sig, args);
            let mut operands = lower_args_with_signature(ctx, sig, args);
            if pre_type.is_some() {
                reindex_lowered_splice_receiver(ctx, sig, args, &mut operands);
            }
            operands
        }
        crate::builtins::semantics::BuiltinArgumentLowering::XmlHandlerSetter => {
            lower_xml_handler_setter_call(ctx, &canonical, sig, args)
        }
        _ if !crate::types::call_args::has_named_args(args)
            && !args.iter().any(is_spread_arg) =>
        {
            if let Some(values) =
                lower_write_only_variadic_builtin_args(ctx, &canonical, sig, args)
            {
                return values;
            }
            let mut values = lower_positional_builtin_args_with_signature(ctx, sig, args);
            // Named/spread spellings skip the wrap and fail the consumer's own gate loudly at
            // compile time — an honest refusal, where the wrap's absence at RUN time would
            // have been a boxed cell read as an array.
            wrap_array_or_false_args(ctx, &canonical, args, &mut values);
            values
        }
        _ if !args.iter().any(is_spread_arg) => {
            // A named call materializes every parameter of the signature it is planned
            // against. Plan it against the parameters the builtin's enforced arity accepts,
            // so a parameter the contract documents and the backend does not lower
            // (`str_replace`'s `$count`, `hash`'s `$options`) is not filled with its default.
            let accepted = sig.and_then(|sig| {
                crate::builtins::registry::sig_within_enforced_arity(&canonical, sig)
            });
            lower_named_builtin_args_with_signature(ctx, accepted.as_ref().or(sig), args)
        }
        _ => lower_args_with_signature(ctx, sig, args),
    };
    for (name, ty) in output_locals {
        let ty = if capture_regex_output {
            if ctx.local_type(&name).codegen_repr() == ty.codegen_repr() {
                ctx.local_type(&name)
            } else { PhpType::Mixed }
        } else { ty };
        ctx.set_local_logical_type(&name, ty);
    }
    lowered
}

/// Finds regex outputs without changing flow types, and prepares concrete PCNTL writeback slots.
fn prepare_write_only_output_locals(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<(String, PhpType)> {
    let mut outputs = Vec::new();
    let capture = crate::builtins::preg_capture_output_type(canonical, args);
    let capture = capture.as_ref();
    if !crate::types::call_args::has_named_args(args) && !args.iter().any(is_spread_arg) {
        for (index, arg) in args.iter().enumerate() {
            if let Some(output) = prepare_write_only_output_local(ctx, canonical, index, arg, capture) {
                outputs.push(output);
            }
        }
        return outputs;
    }
    let Some(sig) = sig else {
        return outputs;
    };
    let call_span = args
        .first()
        .map(|arg| arg.span)
        .unwrap_or_else(crate::span::Span::dummy);
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    let Ok(plan) = crate::types::call_args::plan_call_args_with_regular_param_count_and_assoc_spreads(
        sig,
        args,
        call_span,
        regular_param_count,
        false,
        true,
        &assoc_spread_sources(ctx, args),
    ) else {
        return outputs;
    };
    for (index, arg) in plan.regular_args.iter().enumerate() {
        let crate::types::call_args::PlannedRegularArg::Source { expr, .. } = arg else {
            continue;
        };
        if let Some(output) = prepare_write_only_output_local(ctx, canonical, index, expr, capture) {
            outputs.push(output);
        }
    }
    outputs
}

/// Plans an output's frame representation without reinterpreting its pre-call value.
///
/// `regex_capture` is `preg_capture_output_type()` for the call: the type a capturing regex
/// builtin writes to `$matches`, which depends on whether it passes `$flags` or `$offset`.
fn prepare_write_only_output_local(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    parameter_index: usize,
    value: &Expr,
    regex_capture: Option<&PhpType>,
) -> Option<(String, PhpType)> {
    let boxed_output = crate::builtins::registry::lookup(canonical).is_some_and(|def| {
        matches!(def.spec.semantics.argument_lowering,
            crate::builtins::semantics::BuiltinArgumentLowering::WriteOnlyMixedOutputs(indices)
                if indices.contains(&parameter_index))
    });
    let ty = if boxed_output {
        PhpType::Mixed
    } else {
        match (canonical, parameter_index) {
            ("preg_match" | "preg_match_all", 2) => regex_capture?.clone(),
            _ => builtin_write_only_output_type(canonical, parameter_index)
                .or_else(|| pcntl_output_type(canonical, parameter_index))?,
        }
    };
    let ExprKind::Variable(name) = &value.kind else {
        return None;
    };
    if (canonical == "preg_match" || canonical == "preg_match_all")
        && matches!(ctx.local_kinds.get(name),
            Some(crate::ir::LocalKind::StaticLocal | crate::ir::LocalKind::GlobalAlias))
    {
        // The regex backend diagnoses these unsupported output destinations itself.
        return None;
    }
    if canonical == "preg_match" || canonical == "preg_match_all" {
        // The shared argument planner promotes this slot when evaluating the
        // output argument. Earlier arguments must still see its original type.
        // Frame representation is whole-function metadata, not an evaluation:
        // expose it now so earlier narrowed loads receive their detached owner.
        if !ctx.is_ref_bound_local(name) && ctx.local_type(name).codegen_repr() != ty.codegen_repr() {
            if let Some(slot) = ctx.local_slots.get(name).copied() {
                ctx.builder.widen_local_storage_type(slot, PhpType::Mixed);
            }
        }
        return Some((name.clone(), ty));
    }
    if ctx.local_type(name).codegen_repr() != ty.codegen_repr() {
        ctx.set_local_type(name, PhpType::Mixed);
    }
    Some((name.clone(), ty))
}

/// Gives PCNTL write-only outputs their concrete post-call storage type during lowering.
///
/// The PHP contract accepts any pre-call value for these `Mixed` by-reference parameters. Generic
/// reference argument lowering would therefore promote an ordinary output local to a managed Mixed
/// cell, even though the PCNTL backend replaces the value directly and already handles raw,
/// dynamically promoted, and definite ref-cell slots. Refining only the lowering copy prevents the
/// needless promotion while the checker-visible contract remains unchanged.
fn write_only_writeback_signature(
    canonical: &str,
    sig: Option<&FunctionSig>,
) -> Option<FunctionSig> {
    let mut sig = sig?.clone();
    let mut changed = false;
    for (index, (_, ty)) in sig.params.iter_mut().enumerate() {
        let Some(output_ty) = builtin_write_only_output_type(canonical, index)
            .or_else(|| pcntl_output_type(canonical, index))
        else {
            continue;
        };
        *ty = output_ty;
        changed = true;
    }
    changed.then_some(sig)
}

/// Returns the concrete storage type a registry builtin's write-only parameter publishes.
///
/// `ParamSpec::writes` is the authoritative post-call type; the parameter itself is declared
/// `mixed` so PHP accepts any pre-call value at the reference. Binding the LOWERING copy of the
/// signature to the written type is what keeps generic reference lowering from promoting the
/// caller's local to a boxed cell: the backend helpers already write concrete `Int`/`Str` slots
/// as well as ref cells, and only the boxed promotion was unhandled.
fn builtin_write_only_output_type(canonical: &str, parameter_index: usize) -> Option<PhpType> {
    let def = crate::builtins::registry::lookup(canonical)?;
    let written = def.spec.params.get(parameter_index)?.writes?;
    Some(crate::builtins::convert::type_spec_to_php_preserving_null(
        &written,
    ))
}

/// Returns the concrete value a PCNTL write-only parameter publishes after its call.
fn pcntl_output_type(canonical: &str, parameter_index: usize) -> Option<PhpType> {
    Some(match (canonical, parameter_index) {
        ("pcntl_wait", 0) | ("pcntl_waitpid", 1) => PhpType::Int,
        ("pcntl_wait", 2) | ("pcntl_waitpid", 3) => PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Int),
        },
        ("pcntl_waitid", 2) => PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Mixed),
        },
        ("pcntl_waitid", 4) => PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Int),
        },
        ("pcntl_sigprocmask", 2) => PhpType::Array(Box::new(PhpType::Int)),
        ("pcntl_sigwaitinfo", 1) | ("pcntl_sigtimedwait", 1) => PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Mixed),
        },
        _ => return None,
    })
}

/// Promotes the OpenSSL encrypt tag target to string-capable storage before lowering its load.
fn prepare_openssl_encrypt_tag_local(ctx: &mut LoweringContext<'_, '_>, args: &[Expr]) {
    let expanded = crate::types::call_args::expand_static_assoc_spread_args(args);
    let tag = expanded
        .iter()
        .find_map(|arg| match &arg.kind {
            ExprKind::NamedArg { name, value } if php_symbol_key(name) == "tag" => {
                Some(value.as_ref())
            }
            _ => None,
        })
        .or_else(|| {
            expanded
                .get(5)
                .filter(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. }))
        });
    let Some(Expr {
        kind: ExprKind::Variable(name),
        ..
    }) = tag
    else {
        return;
    };
    // A native reference can already expose a canonical value whose runtime tag differs
    // from its entry declaration. Output preparation must preserve that boxed view.
    if !ctx.is_ref_bound_local(name) || ctx.local_type(name).codegen_repr() != PhpType::Mixed {
        ctx.set_local_type(name, PhpType::Str);
    }
}

/// Lowers plain positional builtin operands without materializing omitted defaults or packing tails.
///
/// Runtime helpers consume the caller-provided arity, while the registry signature still supplies
/// by-reference handling and scalar storage coercions for every visible regular parameter.
pub(super) fn lower_positional_builtin_args_with_signature(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let Some(sig) = sig else {
        return lower_args(ctx, args);
    };
    let regular_param_count = crate::types::call_args::regular_param_count(sig);
    args.iter()
        .enumerate()
        .map(|(index, arg)| {
            let value = if index < regular_param_count {
                lower_arg_with_signature(ctx, sig, index, arg)
            } else {
                lower_expr(ctx, arg).value
            };
            if index + 1 < args.len()
                && !sig.ref_params.get(index).copied().unwrap_or(false)
            {
                let lowered = lowered_value_from_id(ctx, value);
                root_evaluated_call_argument(ctx, lowered, arg.span).value
            } else {
                value
            }
        })
        .collect()
}

/// Lowers a builtin whose VARIADIC TAIL is write-only, auto-vivifying each output variable.
///
/// `sscanf($s, '%d %s', $n, $w)` fills both variables and neither has to exist beforehand — php
/// binds an undeclared variable to a by-reference parameter by materializing it as `null` first.
/// Two things go wrong without that. An undeclared caller slot holds whatever the frame held, and
/// the callee's store into a `mixed` reference releases the previous occupant, so the call
/// SEGFAULTED on a garbage pointer. A declared one holding `null` fares no better: the lowering
/// keeps its own local-type map, so the load after the call still read `php=null` and every use
/// of it constant-folded to `NULL` while the write went through the pointer unseen.
///
/// Storing a freshly boxed `null` fixes both at once: the slot is initialized AND re-typed, which
/// is exactly what `variadic_writes` promises about the tail.
fn lower_write_only_variadic_builtin_args(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Option<Vec<crate::ir::ValueId>> {
    let def = crate::builtins::registry::lookup(canonical)?;
    let written = def.spec.variadic_writes?;
    let sig = sig?;
    let regular = crate::types::call_args::regular_param_count(sig);
    if args.len() <= regular {
        return None;
    }
    let written = crate::builtins::convert::type_spec_to_php_preserving_null(&written);
    let mut values = Vec::with_capacity(args.len());
    for (index, arg) in args.iter().enumerate() {
        if index < regular {
            values.push(lower_arg_with_signature(ctx, sig, index, arg));
            continue;
        }
        values.push(lower_write_only_out_arg(ctx, arg, &written));
    }
    Some(values)
}

/// Materializes one write-only output variable as a fresh `null` in the caller's storage.
fn lower_write_only_out_arg(
    ctx: &mut LoweringContext<'_, '_>,
    arg: &Expr,
    written: &PhpType,
) -> crate::ir::ValueId {
    let ExprKind::Variable(name) = &arg.kind else {
        // Anything that is not a plain variable has no slot to write back through; the checker
        // rejects those separately, and lowering it as a value keeps that diagnostic the one the
        // caller sees.
        return lower_expr(ctx, arg).value;
    };
    let null = ctx.emit_value(
        Op::ConstNull,
        Vec::new(),
        None,
        PhpType::Void,
        Op::ConstNull.default_effects(),
        Some(arg.span),
    );
    let initial = if matches!(written.codegen_repr(), PhpType::Mixed) {
        ctx.emit_value(
            Op::MixedBox,
            vec![null.value],
            None,
            PhpType::Mixed,
            Op::MixedBox.default_effects(),
            Some(arg.span),
        )
    } else {
        null
    };
    ctx.store_call_normalized_local(name, initial, written.clone(), Some(arg.span));
    ctx.load_local(name, Some(arg.span)).value
}

/// Returns a storage copy of `sig` whose by-value slots are `Mixed`, which suppresses scalar
/// binding while keeping names, defaults, arity and reference modes.
fn mixed_value_slots(sig: &FunctionSig) -> FunctionSig {
    let mut storage = sig.clone();
    for (index, (_, ty)) in storage.params.iter_mut().enumerate() {
        if !storage.ref_params.get(index).copied().unwrap_or(false) {
            *ty = PhpType::Mixed;
        }
    }
    storage
}

/// Uses shared argument planning without converting values before a runtime-owned parameter parser.
///
/// The storage signature retains names, defaults, arity, and reference modes. Mixed value slots
/// suppress scalar binding without changing the authoritative PHP signature or argument order.
fn lower_builtin_args_preserving_values(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let Some(sig) = sig else {
        return lower_args(ctx, args);
    };
    if name.eq_ignore_ascii_case("mb_convert_variables")
        && !crate::types::call_args::has_named_args(args)
        && !args.iter().any(is_spread_arg)
    {
        return lower_live_mb_convert_variables_args(ctx, args);
    }
    let storage = mixed_value_slots(sig);
    let capture_output_index = crate::builtins::registry::lookup(name)
        .and_then(|def| def.spec.runtime_builtin_id())
        .filter(|id| matches!(id,
            elephc_builtin_contract::RuntimeBuiltinId::MbEreg
                | elephc_builtin_contract::RuntimeBuiltinId::MbEregi
                | elephc_builtin_contract::RuntimeBuiltinId::MbParseStr
                | elephc_builtin_contract::RuntimeBuiltinId::ParseStr
                | elephc_builtin_contract::RuntimeBuiltinId::MbConvertVariables))
        .and_then(|id| elephc_builtin_contract::lookup_id(id.builtin_id()))
        .and_then(|contract| contract.params.iter().position(|param| param.by_ref));
    ctx.begin_argument_guard_scope();
    let operands = lower_args_with_signature_options_for_capture(
        ctx, Some(&storage), args, true, true,
        capture_output_index.map(|index| (index, PhpType::Mixed)),
    );
    ctx.end_argument_guard_scope();
    operands
}

/// Keeps each variable's existing reference-cell shape while staging value arguments first.
fn lower_live_mb_convert_variables_args(
    ctx: &mut LoweringContext<'_, '_>, args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    ctx.begin_argument_guard_scope();
    let mut operands = Vec::with_capacity(4);
    for (index, arg) in args.iter().take(2).enumerate() {
        let lowered = lower_expr(ctx, arg);
        operands.push(capture_call_argument_value(ctx, lowered, index, arg.span).value);
    }
    if let Some(root) = args.get(2) {
        if let ExprKind::Variable(name) = &root.kind {
            ctx.promote_local_ref_cell(name, Some(root.span));
        }
        operands.push(lower_expr(ctx, root).value);
    }
    let tail = &args[args.len().min(3)..];
    let array_ty = PhpType::Array(Box::new(PhpType::Mixed));
    let array = ctx.emit_value(
        Op::ArrayNew, Vec::new(), Some(Immediate::Capacity(tail.len() as u32)),
        array_ty, Op::ArrayNew.default_effects(),
        tail.first().map(|arg| arg.span),
    );
    for arg in tail {
        let marker = if let ExprKind::Variable(name) = &arg.kind {
            ctx.promote_local_ref_cell(name, Some(arg.span));
            let ty = ctx.local_type(name);
            let slot = ctx.declare_local(name, ty);
            ctx.emit_value(
                Op::InvokerRefArg, Vec::new(), Some(Immediate::LocalSlot(slot)),
                PhpType::Mixed, Op::InvokerRefArg.default_effects(), Some(arg.span),
            )
        } else { lower_expr(ctx, arg) };
        ctx.emit_void(
            Op::ArrayPush, vec![array.value, marker.value], None,
            Op::ArrayPush.default_effects(), Some(arg.span),
        );
        crate::ir_lower::stmt::release_indexed_array_write_operand(
            ctx, Some(&PhpType::Mixed), marker, arg.span,
        );
    }
    operands.push(array.value);
    ctx.end_argument_guard_scope();
    operands
}

/// Preserves a boxed nullable operand while reusing shared named and spread argument planning.
///
/// The runtime target's refined signature types the operand `string|null`, so a null that is
/// only known at run time reaches the backend instead of being converted to `""`.
fn lower_refined_nullable_args(
    ctx: &mut LoweringContext<'_, '_>,
    target: crate::ir::RuntimeFnId,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let mut sig = sig.cloned();
    if let Some(sig) = sig.as_mut() {
        target.refine_first_class_callable_sig(sig);
    }
    if !crate::types::call_args::has_named_args(args) && !args.iter().any(is_spread_arg) {
        lower_positional_builtin_args_with_signature(ctx, sig.as_ref(), args)
    } else {
        lower_args_with_signature(ctx, sig.as_ref(), args)
    }
}

/// Lowers `count()` arguments, dropping a statically-default mode argument.
///
/// The EIR backend implements only `COUNT_NORMAL`; a literal `0` mode (named
/// or positional) is semantically a no-op and would otherwise trip the unary
/// count contract in codegen.
pub(super) fn lower_count_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let pruned: Vec<Expr> = args
        .iter()
        .enumerate()
        .filter(|(index, arg)| !count_arg_is_static_default_mode(*index, arg))
        .map(|(_, arg)| arg.clone())
        .collect();
    // A promotable `array<int>` local is counted in its own storage, packed or promoted: both
    // headers keep the element count in their first word, so the `array<mixed>` copy a
    // whole-value read would build (every iteration of a `$i < count($a)` loop) is never needed.
    if let [Expr { kind: ExprKind::Variable(name), span, .. }] = pruned.as_slice() {
        if ctx.is_promotable_array_local(name)
            && matches!(ctx.local_type(name).codegen_repr(),
                PhpType::Array(element) if element.codegen_repr() == PhpType::Int)
        {
            return vec![ctx.load_local(name, Some(*span)).value];
        }
    }
    let mut operands = lower_args_with_signature(ctx, sig, &pruned);
    // Named and spread plans re-materialize the optional `mode` default even
    // after the AST prune; a trailing constant-zero mode stays a no-op for
    // the unary count contract, so drop the operand (DCE reclaims the const).
    if operands.len() == 2 {
        let trailing_zero_mode = ctx
            .builder
            .value_defining_instruction(operands[1])
            .is_some_and(|inst| {
                inst.op == Op::ConstI64
                    && matches!(inst.immediate, Some(crate::ir::Immediate::I64(0)))
            });
        if trailing_zero_mode {
            operands.pop();
        }
    }
    operands
}

/// Returns true when a `count()` argument is a statically-zero mode.
pub(super) fn count_arg_is_static_default_mode(index: usize, arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { name, value } => {
            name == "mode" && matches!(value.kind, ExprKind::IntLiteral(0))
        }
        ExprKind::IntLiteral(0) => index == 1,
        _ => false,
    }
}

/// Lowers eval's code operand and coerces it through PHP string-conversion rules.
pub(super) fn lower_eval_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let operands = lower_args_with_signature(ctx, sig, args);
    let Some(code) = operands.first().copied() else {
        return operands;
    };
    let code_value = LoweredValue {
        value: code,
        ir_type: ctx.builder.value_type(code),
    };
    let span = args.first().map(|arg| arg.span);
    vec![coerce_to_string_at_span(ctx, code_value, span).value]
}

/// Lowers `usort`/`uasort` arguments, typing an unannotated comparator closure
/// against the array's object element type.
///
/// `usort`/`uasort` compare values, so a comparator over an array of objects must
/// see each element as the object handle — for `<=>` instant comparison and for
/// property/method access — not the raw pointer-sized integer the runtime stores
/// in each slot. The array operand is lowered exactly as the default positional
/// path would (positional builtin calls reach here with no signature); only an
/// unannotated closure comparator over an object-element array is specialized,
/// matching the element-type hint the checker applied to the comparator body.
pub(super) fn lower_user_value_sort_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    if args.len() != 2 || !matches!(&args[1].kind, ExprKind::Closure { .. }) {
        return lower_args_with_signature(ctx, sig, args);
    }
    // The mutating sort keeps its by-reference local storeback in the EIR backend,
    // so the array operand only has to resolve to the array's value here.
    let array = match sig {
        Some(sig) => lower_arg_with_signature(ctx, sig, 0, &args[0]),
        None => lower_expr(ctx, &args[0]).value,
    };
    let elem_ty = match ctx.builder.value_php_type(array).codegen_repr() {
        PhpType::Array(elem) => elem.codegen_repr(),
        _ => PhpType::Int,
    };
    // Only an object-element array needs the comparator parameters re-typed; scalar
    // comparators already lower correctly through the default path.
    let callback = if matches!(elem_ty, PhpType::Object(_)) {
        lower_value_sort_comparator_closure(ctx, &args[1], elem_ty)
    } else {
        match sig {
            Some(sig) => lower_arg_with_signature(ctx, sig, 1, &args[1]),
            None => lower_expr(ctx, &args[1]).value,
        }
    };
    vec![array, callback]
}

/// Lowers a value-sort comparator closure with both parameters typed as the array element.
///
/// Falls back to the plain closure lowering for any non-closure callback operand,
/// though callers only reach this path with a closure comparator.
pub(super) fn lower_value_sort_comparator_closure(
    ctx: &mut LoweringContext<'_, '_>,
    callback: &Expr,
    elem_ty: PhpType,
) -> crate::ir::ValueId {
    let ExprKind::Closure {
        params,
        variadic,
        variadic_by_ref,
        return_type,
        body,
        captures,
        capture_refs,
        is_static,
        ..
    } = &callback.kind
    else {
        return lower_expr(ctx, callback).value;
    };
    lower_closure_with_context(
        ctx,
        params,
        variadic.as_deref(),
        *variadic_by_ref,
        return_type.as_ref(),
        body,
        captures,
        capture_refs,
        callback,
        &[elem_ty.clone(), elem_ty],
        None,
        None,
        *is_static,
    )
    .value
}

#[cfg(test)]
mod tests {
    /// Every `BuiltinArgumentLowering` variant a builtin can declare has an arm that runs it.
    ///
    /// A variant is a four-sided contract: the enum declares it, a builtin selects it, the docs
    /// generator names it, and this file does the work. The origin/main merge resolved the
    /// conflict in this file toward the branch's own copy, which predates upstream's
    /// `ReverseKeySort`, so three sides survived and the one that acts did not. Nothing said so:
    /// the variant simply fell through to the default arm, and `krsort($a)` on a packed array
    /// reached a backend refusal written on the assumption that this lowering had already
    /// promoted the receiver. Fourteen tests failed a long way from the cause.
    ///
    /// The dispatch is a `match` with guards, so it cannot be made exhaustive over the enum and
    /// have the compiler carry this. Reading the two sources is the honest alternative: it costs
    /// nothing and it names the missing side directly. `Standard` is excluded because it IS the
    /// default arm and has no name of its own there.
    #[test]
    fn every_argument_lowering_variant_has_a_dispatch_arm() {
        let declared = include_str!("../../builtins/semantics.rs");
        // Two other lowerings intercept a variant BEFORE it reaches this file's dispatch:
        // `ArrayInternalPointer` is resolved from its descriptor by `expr::mod` and scanned for
        // by `array_pointer_scan`, so it never arrives here and rightly has no arm. Listing
        // them keeps the property "a variant is consumed SOMEWHERE" rather than narrowing it to
        // one file and reporting a correctly-handled variant as missing.
        let dispatch = concat!(
            include_str!("array_builtin_args.rs"),
            include_str!("mod.rs"),
            include_str!("../array_pointer_scan.rs"),
        );
        let variants: Vec<&str> = declared
            .split("pub enum BuiltinArgumentLowering {")
            .nth(1)
            .expect("the argument-lowering enum is declared in builtins::semantics")
            .split("\n}")
            .next()
            .expect("the enum body is brace-terminated")
            .lines()
            .map(str::trim)
            .filter(|line| {
                line.ends_with(',')
                    && !line.starts_with("///")
                    && line.chars().next().is_some_and(char::is_uppercase)
            })
            // A tuple or struct variant carries a payload — `ArrayInternalPointer(ArrayPointerOp)`,
            // `BareArrayValues { arg: usize, sole: bool }` — and only the identifier before it is
            // the name to look for.
            .map(|line| {
                let name = line.trim_end_matches(',');
                name.split(['(', '{']).next().unwrap_or(name).trim()
            })
            .filter(|name| *name != "Standard")
            .collect();
        assert!(
            variants.len() >= 8,
            "the enum parse found only {variants:?}, which cannot be the whole list"
        );
        // Comment lines are stripped first: a variant NAMED in prose is exactly the state this
        // test exists to reject, and the arm that ran `ReverseKeySort` was gone while the
        // module still talked about key sorts.
        let code: String = dispatch
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for variant in variants {
            assert!(
                code.contains(&format!("BuiltinArgumentLowering::{variant}")),
                "{variant} is declared and selectable but no arm in this file runs it"
            );
        }
    }
}
