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
/// Boxes an `iterable` operand that reaches an array-only builtin parameter.
///
/// php accepts the call and raises `TypeError: f(): Argument #N ($x) must be of type array,
/// ArrayIterator given` when the iterable is a Traversable. A boxed value takes the boxed path
/// every array builtin already has for a `mixed` argument, whose runtime tag guard raises exactly
/// that error and runs the array code for a real array, so one conversion here serves every
/// builtin instead of an `Iterable` arm in each lowering. The boxed value is checked and handed
/// over as the hash storage every array builtin accepts, with the `name(): Argument #N ($param)`
/// prefix php's message carries. By-reference parameters keep their storage.
pub(super) fn box_iterable_array_operands(
    ctx: &mut LoweringContext<'_, '_>,
    def: &crate::builtins::registry::BuiltinDef,
    operands: &mut [crate::ir::ValueId],
    span: Span,
) -> Vec<usize> {
    let mut handled = Vec::new();
    let argc = operands.len();
    for (index, operand) in operands.iter_mut().enumerate() {
        if !crate::builtins::registry::is_array_only_arg(def, index, argc) {
            continue;
        }
        if ctx.builder.value_php_type(*operand).codegen_repr() != PhpType::Iterable {
            continue;
        }
        let ir_type = crate::ir_lower::context::value_ir_type(&PhpType::Iterable);
        let boxed = ctx.box_value_as_mixed(
            LoweredValue { value: *operand, ir_type },
            PhpType::Mixed,
            Some(span),
        );
        emit_array_operand_guard(ctx, def.spec, index, boxed.value, span);
        *operand = boxed.value;
        handled.push(index);
    }
    handled
}

/// Raises php's `TypeError` for a boxed operand that is not an array.
///
/// The checked conversion carries the `name(): Argument #N ($param)` prefix php's message has; its
/// hash is dropped and the builtin keeps the boxed operand, whose array path every array builtin
/// has.
fn emit_array_operand_guard(
    ctx: &mut LoweringContext<'_, '_>,
    def: &elephc_builtin_contract::BuiltinContract,
    index: usize,
    boxed: crate::ir::ValueId,
    span: Span,
) {
    // php names a fixed parameter (`Argument #2 ($haystack)`) and leaves a variadic position
    // unnamed (`array_merge(): Argument #2`).
    let context = match def.params.get(index) {
        Some(param) => format!("{}(): Argument #{} (${})", def.name, index + 1, param.name),
        None => format!("{}(): Argument #{}", def.name, index + 1),
    };
    let context_data = ctx.intern_string(&context);
    let checked = ctx.emit_value(
        Op::MixedToHash,
        vec![boxed],
        Some(crate::ir::Immediate::Data(context_data)),
        PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed) },
        Op::MixedToHash.default_effects(),
        Some(span),
    );
    crate::ir_lower::ownership::release_if_owned(ctx, checked, Some(span));
}

/// Guards the `iterable` locals written at array-only parameters of a builtin call.
///
/// Many builtins never see the `iterable` operand: they lower their arguments to `mixed` cells or
/// are redirected to a prelude helper (`array_diff()`, `array_reverse()`, `array_merge()`, ...).
/// The written variable decides, before any of that: a plain positional call whose argument is a
/// local typed `iterable` at an array-only parameter is checked once, so a Traversable raises
/// php's `TypeError` whatever path the call takes afterwards. A variable read has no side
/// effect, so reading it for the check cannot change the call.
pub(super) fn guard_iterable_variable_builtin_args(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
) {
    let canonical = php_symbol_key(name.trim_start_matches('\\'));
    if crate::types::call_args::has_named_args(args) || args.iter().any(is_spread_arg) {
        return;
    }
    let Some(def) = elephc_builtin_contract::lookup(&canonical) else { return };
    for (index, arg) in args.iter().enumerate() {
        let ExprKind::Variable(local) = &arg.kind else { continue };
        if !crate::builtins::registry::contract_has_array_only_arg(def, index, args.len())
            || !ctx.has_local_slot(local)
            || ctx.local_type(local).codegen_repr() != PhpType::Iterable
        {
            continue;
        }
        let value = super::lower_expr(ctx, arg);
        let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(arg.span));
        emit_array_operand_guard(ctx, def, index, boxed.value, arg.span);
        crate::ir_lower::ownership::release_if_owned(ctx, boxed, Some(arg.span));
    }
}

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

/// Promotes an indexed-array local to hash storage before a sort that KEEPS its keys.
///
/// `asort([3, 1, 2])` answers keys `1|2|0` in PHP: the key travels with the value, which is the
/// entire difference from `sort()`. An indexed array has no key storage to carry, so the slot
/// permuter the backend uses for a list renumbered them — the values came out ordered and the keys
/// came out `0|1|2`, a silent wrong answer. The result is only representable as a hash.
///
/// A local that shares a reference cell with another name keeps its list: the checker leaves
/// every name of the cell packed (a join cannot retype a cell two names share), and the
/// layout-changing sort path below converts the shared cell itself.
///
/// `uasort` and `uksort` have the same fault and promote through
/// [`promote_indexed_local_to_hash`] from `compat_preludes`, which then routes the hash to their
/// key-preserving prelude helpers (no `__rt_hash_uasort` exists).
fn promote_indexed_receiver_for_key_preserving_sort(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    args: &[Expr],
) {
    if !matches!(canonical, "asort" | "arsort") {
        return;
    }
    if let Some(receiver) = args.first() {
        if matches!(&receiver.kind, ExprKind::Variable(name) if ctx.is_ref_bound_local(name)) {
            return;
        }
        promote_indexed_local_to_hash(ctx, receiver);
    }
}

/// Stores the hash form of an indexed-array local back into it, so a sort that keeps its keys
/// has key storage to carry them in. Returns whether the local was promoted (it is a plain
/// variable holding a list).
pub(super) fn promote_indexed_local_to_hash(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &Expr,
) -> bool {
    let ExprKind::Variable(name) = &receiver.kind else {
        return false;
    };
    let PhpType::Array(element) = ctx.local_type(name).codegen_repr() else {
        return false;
    };
    let array_value = ctx.load_local(name, Some(receiver.span));
    let assoc_ty = PhpType::AssocArray {
        key: Box::new(promoted_hash_key_type(&element)),
        value: Box::new(element.codegen_repr()),
    };
    let hash = ctx.emit_value(
        Op::ArrayToHash,
        vec![array_value.value],
        None,
        assoc_ty.clone(),
        Op::ArrayToHash.default_effects(),
        Some(receiver.span),
    );
    ctx.store_mutated_local(name, hash, assoc_ty, Some(receiver.span));
    true
}

/// Key type for a hash promoted from an `Array(element)` local or place.
///
/// A list promotes with `int` keys. A bare `array<mixed>` is a gradual contract rather than a
/// list -- `array_combine()` hands back a string-keyed hash under it -- so its keys stay `mixed`;
/// typing them `int` made a later `array_keys()` read each string key's pointer as an integer.
pub(in crate::ir_lower) fn promoted_hash_key_type(element: &PhpType) -> PhpType {
    if matches!(element.codegen_repr(), PhpType::Mixed) {
        PhpType::Mixed
    } else {
        PhpType::Int
    }
}

/// Runs the assignments of `$name = <literal>` arguments and answers the arguments with the
/// literals in their place, or `None` when there is none to take.
///
/// php passes the assigned value, so the call is the same; the builtin's checker hook reads such
/// an argument as the literal (`array_slice($a, $o, $l, $preserveKeys = true)` in
/// nunomaduro/collision's `Highlighter`), and the backend has to see that literal as well, or the
/// two disagree on the result shape. A variable another argument also reads keeps its order.
fn hoist_literal_assignment_args(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
) -> Option<Vec<Expr>> {
    let literal_assignment = |arg: &Expr| match &arg.kind {
        ExprKind::Assignment { target, value, .. }
            if matches!(target.kind, ExprKind::Variable(_))
                && matches!(
                    value.kind,
                    ExprKind::BoolLiteral(_)
                        | ExprKind::IntLiteral(_)
                        | ExprKind::FloatLiteral(_)
                        | ExprKind::StringLiteral(_)
                        | ExprKind::Null
                ) =>
        {
            let ExprKind::Variable(name) = &target.kind else { unreachable!() };
            Some((name.clone(), (**value).clone()))
        }
        _ => None,
    };
    if !args.iter().any(|arg| literal_assignment(arg).is_some()) {
        return None;
    }
    let reads = |name: &str, skip: usize| {
        args.iter().enumerate().any(|(index, arg)| {
            index != skip && {
                let mut found = false;
                let wrapped = [crate::parser::ast::Stmt::new(
                    crate::parser::ast::StmtKind::ExprStmt(arg.clone()),
                    arg.span,
                )];
                crate::parser::ast::visit::walk_nodes(&wrapped, &mut |node| {
                    if let crate::parser::ast::visit::Node::Expr(expr) = node {
                        found |= matches!(&expr.kind, ExprKind::Variable(v) if v == name);
                    }
                });
                found
            }
        })
    };
    let mut rewritten = Vec::with_capacity(args.len());
    let mut changed = false;
    for (index, arg) in args.iter().enumerate() {
        match literal_assignment(arg) {
            Some((name, literal)) if !reads(&name, index) => {
                let assigned = super::lower_expr(ctx, arg);
                crate::ir_lower::ownership::release_if_owned(ctx, assigned, Some(arg.span));
                rewritten.push(Expr::new(literal.kind, arg.span));
                changed = true;
            }
            _ => rewritten.push(arg.clone()),
        }
    }
    changed.then_some(rewritten)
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
    // A handler registrar hands the registered value back as written (`set_exception_handler('var_dump')`
    // returns the string the next call replaced), so its string stays a string.
    let registers_handler = matches!(
        php_symbol_key(name.trim_start_matches('\\')).as_str(),
        "set_error_handler" | "set_exception_handler"
    );
    let rewritten = if registers_handler {
        None
    } else {
        builtin_string_callbacks_as_first_class(sig, args, &callback_positions)
    };
    let args = rewritten.as_deref().unwrap_or(args);
    let normalized =
        declared_callable_callbacks_as_descriptors(ctx, sig, args, &callback_positions);
    let args = normalized.as_deref().unwrap_or(args);
    let operands = borrowed_string_args::try_lower(ctx, name, sig, args)
        .unwrap_or_else(|| lower_planned_builtin_call_args(ctx, name, sig, args));
    let canonical = php_symbol_key(name.trim_start_matches('\\'));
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
        let span = args.first().map_or_else(Span::dummy, |arg| arg.span);
        // An `iterable` operand that reaches an array-only parameter is boxed and checked.
        box_iterable_array_operands(ctx, def, &mut operands, span);
        validate_array_chunk_element_layout(ctx, def, &operands, span);
    }
    let span = ctx.call_site_span.unwrap_or_else(|| args.first().map_or_else(Span::dummy, |arg| arg.span));
    super::int_keyed_hash_adapters::adapt_operands(ctx, &canonical, &mut operands, span);
    normalize_invokable_object_callbacks(ctx, sig, args, operands)
}

/// Turns an invokable-object callback operand (`array_map($this->doubler, ...)`, `usort($a, new
/// Cmp)`) into the callable descriptor the callback builtins invoke.
///
/// The callback builtins bind a static callback, a Closure or a descriptor; an object whose class
/// declares `__invoke` is none of them, and the backend refused it ("non-static callback operand").
/// `Op::NormalizeCallable` is the conversion a `callable` PARAMETER already applies to such an
/// object (`call_arg_coercion`), so the builtin sees the same descriptor and calls `__invoke`.
/// The descriptor retains the object; a temporary the call owned is released here.
fn normalize_invokable_object_callbacks(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
    mut operands: Vec<crate::ir::ValueId>,
) -> Vec<crate::ir::ValueId> {
    let Some(sig) = sig else { return operands };
    if operands.len() != args.len()
        || args.iter().any(|arg| is_spread_arg(arg) || matches!(arg.kind, ExprKind::NamedArg { .. }))
    {
        return operands;
    }
    for (index, operand) in operands.iter_mut().enumerate() {
        let is_callback = sig.params.get(index).is_some_and(|(name, ty)| {
            name.trim_start_matches('$') == "callback" || ty.codegen_repr() == PhpType::Callable
        });
        if !is_callback || sig.ref_params.get(index).copied().unwrap_or(false) {
            continue;
        }
        let source_ty = ctx.builder.value_php_type(*operand);
        let PhpType::Object(class_name) = &source_ty else { continue };
        if source_ty.is_closure_object()
            || !ctx
                .classes
                .get(class_name.trim_start_matches('\\'))
                .is_some_and(|info| info.methods.contains_key("__invoke"))
        {
            continue;
        }
        let source = LoweredValue {
            value: *operand,
            ir_type: crate::ir_lower::context::value_ir_type(&source_ty),
        };
        let span = args[index].span;
        let descriptor = ctx.emit_owned_value(
            Op::NormalizeCallable,
            vec![source.value],
            None,
            PhpType::Callable,
            Op::NormalizeCallable.default_effects(),
            Some(span),
        );
        if ctx.value_is_owning_temporary(source) {
            crate::ir_lower::ownership::release_if_owned(ctx, source, Some(span));
        }
        *operand = descriptor.value;
    }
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
        coerce_container_to_mixed_payload(ctx, source, &source_ty.codegen_repr(), &payload_ty, Some(span))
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
    if let Some(literal_args) = hoist_literal_assignment_args(ctx, args) {
        return lower_builtin_call_args(ctx, name, sig, &literal_args);
    }
    // The contracts of array_udiff/array_uintersect are variadic for eval, but the compiled
    // lowering takes exactly two arrays and the comparator: a variadic tail operand (empty for a
    // named-argument spread) would reach it as a fourth argument.
    let fixed_arity_sig = matches!(canonical.as_str(), "array_udiff" | "array_uintersect")
        .then(|| sig.cloned())
        .flatten()
        .map(|mut fixed| {
            fixed.params.truncate(3);
            fixed.param_type_exprs.truncate(3);
            fixed.param_attributes.truncate(3);
            fixed.defaults.truncate(3);
            fixed.ref_params.truncate(3);
            fixed.declared_params.truncate(3);
            fixed.variadic = None;
            fixed
        });
    let sig = fixed_arity_sig.as_ref().or(sig);
    promote_indexed_receiver_for_key_preserving_sort(ctx, &canonical, args);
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
                // The builtin reads the original value (a dynamic flag must reach its own type
                // check): a declared scalar parameter type would convert it at the call.
                for (_, ty) in &mut sig.params {
                    if *ty == PhpType::Bool {
                        *ty = PhpType::Mixed;
                    }
                }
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
        crate::builtins::semantics::BuiltinArgumentLowering::NullableStringOperands => {
            lower_nullable_string_operand_args(ctx, &canonical, sig, args)
        }
        crate::builtins::semantics::BuiltinArgumentLowering::PcntlPreserveOmitted => {
            let writeback_sig = pcntl_writeback_signature(&canonical, sig);
            lower_args_with_signature_trimming_trailing_defaults(
                ctx,
                writeback_sig.as_ref().or(sig),
                args,
            )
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
                false,
            )
        }
        crate::builtins::semantics::BuiltinArgumentLowering::PositionalRegex
            if !crate::types::call_args::has_named_args(args)
                && !args.iter().any(is_spread_arg) =>
        {
            lower_positional_builtin_args_with_signature(ctx, sig, args)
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
            let hash_local = int_keyed_hash_local(ctx, sig, args);
            // A list (or an empty `[]`) takes the normalizing path: it widens an array whose
            // element layout cannot hold a gradual value before the value is prepended.
            if hash_local.is_none()
                && !crate::types::call_args::has_named_args(args)
                && !args.iter().any(is_spread_arg)
            {
                return lower_array_unshift_args(ctx, sig, args);
            }
            let int_values = hash_local.is_some_and(|(_, packed, _)| {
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
        _ if canonical == "krsort" && !args.iter().any(is_spread_arg) => {
            lower_key_sort_args(ctx, sig, args)
        }
        _ if canonical == "array_unshift"
            && !crate::types::call_args::has_named_args(args)
            && !args.iter().any(is_spread_arg) =>
        {
            lower_array_unshift_args(ctx, sig, args)
        }
        _ if matches!(canonical.as_str(), "array_keys" | "array_values")
            && !crate::types::call_args::has_named_args(args)
            && !args.iter().any(is_spread_arg) =>
        {
            let mut operands = lower_args_with_signature(ctx, sig, args);
            if let Some(&array) = operands.first() {
                if matches!(
                    ctx.builder.value_php_type(array).codegen_repr(),
                    PhpType::Mixed | PhpType::Union(_)
                ) {
                    // php names the builtin in the TypeError for a non-array: the boundary
                    // carries its `name(): Argument #1 ($array)` prefix as an immediate.
                    let context = format!("{canonical}(): Argument #1 ($array)");
                    operands[0] = convert_mixed_array_to_assoc_hash_with_context(
                        ctx, array, args[0].span, Some(&context), canonical == "array_values",
                    );
                }
            }
            operands
        }
        _ if !crate::types::call_args::has_named_args(args)
            && !args.iter().any(is_spread_arg) =>
        {
            lower_positional_builtin_args_with_signature(ctx, sig, args)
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
    // A tagged scalar reaching `array_filter` is a value the checker could not see become an
    // array (DeepClone's `$topMask[0]`, filled through a by-reference parameter, is typed
    // `int|null` and holds an array). Box it, so the gradual path checks the payload at run
    // time -- filtering an array, or throwing php's TypeError for a scalar.
    let mut lowered = lowered;
    if canonical == "array_filter" {
        if let Some(&array) = lowered.first() {
            if ctx.builder.value_php_type(array).codegen_repr() == PhpType::TaggedScalar {
                let span = args.first().map_or_else(crate::span::Span::dummy, |arg| arg.span);
                let value = LoweredValue {
                    value: array,
                    ir_type: ctx.builder.value_type(array),
                };
                lowered[0] = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span)).value;
            }
        }
    }
    // An `iterable` operand of implode()/join() (a Traversable object is possible) is boxed, so
    // the backend's run-time guard raises php's TypeError for a non-array, or joins an array.
    if matches!(canonical.as_str(), "implode" | "join") {
        for index in 0..lowered.len() {
            let value = lowered[index];
            if ctx.builder.value_php_type(value) == PhpType::Iterable {
                let span = args.get(index).map_or_else(crate::span::Span::dummy, |arg| arg.span);
                let lowered_value = LoweredValue { value, ir_type: ctx.builder.value_type(value) };
                lowered[index] = ctx.box_value_as_mixed(lowered_value, PhpType::Mixed, Some(span)).value;
            }
        }
    }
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
            _ => pcntl_output_type(canonical, parameter_index)?,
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
fn pcntl_writeback_signature(
    canonical: &str,
    sig: Option<&FunctionSig>,
) -> Option<FunctionSig> {
    let mut sig = sig?.clone();
    let mut changed = false;
    for (index, (_, ty)) in sig.params.iter_mut().enumerate() {
        let Some(output_ty) = pcntl_output_type(canonical, index) else {
            continue;
        };
        *ty = output_ty;
        changed = true;
    }
    changed.then_some(sig)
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

/// Lowers `array_unshift()` operands and widens an incompatible local payload to boxed Mixed.
///
/// Empty arrays carry a `Void`/`Never` placeholder element type. Prepending a gradual value into
/// that raw scalar layout would store a boxed-cell pointer while the array header still describes
/// null slots. Convert the caller-visible local first so both the header and subsequent reads use
/// `Array(Mixed)`. Concrete values that already fit the payload keep the compact typed path.
fn lower_array_unshift_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let mut operands = lower_positional_builtin_args_with_signature(ctx, sig, args);
    let Some(sig) = sig else {
        return operands;
    };
    let Some((name, span)) = first_parameter_plain_local(ctx, sig, args) else {
        return operands;
    };
    // An `iterable` parameter that a guard narrowed to an array at run time
    // (`if (!is_array($p)) { $p = iterator_to_array($p, false); } array_unshift($p, $x);`) still
    // carries the `iterable` type at the join: it may hold a keyed array, a list or an object, so
    // no indexed layout can be assumed. Re-store it boxed and let the gradual unshift path, which
    // reads the real shape at run time, take it. Boxing retains the old payload, so the store
    // that releases the previous occupant is the normal one.
    if ctx.local_type(&name).codegen_repr() == PhpType::Iterable {
        let local = ctx.load_local(&name, Some(span));
        let boxed = ctx.box_value_as_mixed(local, PhpType::Mixed, Some(span));
        ctx.store_call_argument_local(&name, boxed, PhpType::Mixed, Some(span));
        if let Some(receiver) = operands.first_mut() {
            *receiver = ctx.load_local(&name, Some(span)).value;
        }
        return operands;
    }
    let PhpType::Array(element) = ctx.local_type(&name).codegen_repr() else {
        return operands;
    };
    let element = element.codegen_repr();
    let values_already_fit = operands.iter().skip(1).all(|value| {
            let value = ctx.builder.value_php_type(*value).codegen_repr();
            value == element
                || (matches!(element, PhpType::Void | PhpType::Never)
                    && matches!(value, PhpType::Int | PhpType::Bool))
        });
    // `array<mixed>` is a semantic label, not proof that an empty property/default array has
    // already been stamped with boxed-Mixed slots at runtime. Normalize it before prepending so a
    // gradual value cannot be stored as a raw pointer in the empty array's scalar layout. The
    // runtime helper checks tag 7 and is a no-op for arrays that are already normalized.
    if element != PhpType::Mixed && values_already_fit {
        return operands;
    }
    let target = PhpType::Array(Box::new(PhpType::Mixed));
    let local = ctx.load_local(&name, Some(span));
    let converted = ctx.emit_value(
        Op::ArrayToMixed,
        vec![local.value],
        None,
        target.clone(),
        Op::ArrayToMixed.default_effects(),
        Some(span),
    );
    ctx.store_call_normalized_local(&name, converted, target, Some(span));
    if let Some(receiver) = operands.first_mut() {
        *receiver = ctx.load_local(&name, Some(span)).value;
    }
    operands
}

/// Lowers key-sort operands and promotes a plain indexed receiver to integer-keyed hash storage.
fn lower_key_sort_args(
    ctx: &mut LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let mut operands = if crate::types::call_args::has_named_args(args) {
        lower_args_with_signature(ctx, sig, args)
    } else {
        lower_positional_builtin_args_with_signature(ctx, sig, args)
    };
    let Some((name, span)) = key_sort_receiver_local(ctx, sig, args) else {
        return operands;
    };
    let local_type = ctx.local_type(&name).codegen_repr();
    let PhpType::Array(value_type) = local_type else {
        return operands;
    };
    if matches!(value_type.codegen_repr(), PhpType::Never | PhpType::Void) {
        return operands;
    }

    let hash_type = PhpType::AssocArray {
        key: Box::new(promoted_hash_key_type(&value_type)),
        value: value_type,
    };
    let local = ctx.load_local(&name, Some(span));
    let converted = ctx.emit_value(
        Op::ArrayToHash,
        vec![local.value],
        None,
        hash_type.clone(),
        Op::ArrayToHash.default_effects(),
        Some(span),
    );
    ctx.store_mutated_local(&name, converted, hash_type, Some(span));
    if let Some(receiver) = operands.first_mut() {
        *receiver = ctx.load_local(&name, Some(span)).value;
    }
    operands
}

/// Returns the local mutated by a key sort, including aliases and write-back temporaries.
///
/// General argument normalization excludes reference-bound and `__eir_place*` locals from
/// representation changes. Key sorting is different: descending packed keys have no valid
/// in-place representation, so every local receiver must publish the promoted hash. A reference
/// cell propagates that new pointer directly; a ref-place plan writes it back to its container.
fn key_sort_receiver_local(
    ctx: &LoweringContext<'_, '_>,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Option<(String, Span)> {
    let receiver = args.iter().enumerate().find_map(|(index, arg)| {
        let (param_index, place) = match &arg.kind {
            ExprKind::NamedArg { name, value } => (
                sig?.params.iter().position(|(param, _)| param == name)?,
                value.as_ref(),
            ),
            _ => (index, arg),
        };
        (param_index == 0).then_some(place)
    })?;
    let ExprKind::Variable(name) = &receiver.kind else {
        return None;
    };
    ctx.has_local_slot(name)
        .then(|| (name.clone(), receiver.span))
}

/// Converts a boxed gradual array operand into an independently owned Mixed-valued hash.
///
/// A non-array raises php's TypeError naming `context` (`array_values(): Argument #1 ($array)`),
/// or the anonymous `Value` without one.
///
/// `list_target` asks for the list boundary instead (`MixedToHash` keys its behavior on the result
/// type): an indexed source stays indexed and is widened once to Mixed slots, rather than being
/// rebuilt as a hash entry by entry. `array_values()` of a list is that list, so it asks for it.
fn convert_mixed_array_to_assoc_hash_with_context(
    ctx: &mut LoweringContext<'_, '_>,
    value: crate::ir::ValueId,
    span: Span,
    context: Option<&str>,
    list_target: bool,
) -> crate::ir::ValueId {
    let result_ty = if list_target {
        PhpType::Array(Box::new(PhpType::Mixed))
    } else {
        PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed) }
    };
    let immediate = context.map(|context| crate::ir::Immediate::Data(ctx.intern_string(context)));
    let source = LoweredValue {
        value,
        ir_type: value_ir_type(&ctx.builder.value_php_type(value)),
    };
    let converted = ctx
        .emit_value(
            Op::MixedToHash,
            vec![value],
            immediate,
            result_ty,
            Op::MixedToHash.default_effects(),
            Some(span),
        )
        .value;
    if ctx.value_is_owning_temporary(source) {
        crate::ir_lower::ownership::release_if_owned(ctx, source, Some(span));
    }
    converted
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
        capture_output_index.map(|index| (index, PhpType::Mixed)), false,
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

/// Lowers a builtin's declared `?string` parameters as `string|null` so a runtime `null`
/// is not cast to `""` before the backend can tell the two apart.
fn lower_nullable_string_operand_args(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    sig: Option<&FunctionSig>,
    args: &[Expr],
) -> Vec<crate::ir::ValueId> {
    let mut sig = sig.cloned();
    if let (Some(sig), Some(def)) = (sig.as_mut(), crate::builtins::registry::lookup(canonical)) {
        for (index, param) in def.spec.params.iter().enumerate() {
            let elephc_builtin_contract::TypeSpec::Nullable(inner) = param.ty else {
                continue;
            };
            if !matches!(inner, elephc_builtin_contract::TypeSpec::Str) {
                continue;
            }
            if let Some((_, ty)) = sig.params.get_mut(index) {
                *ty = PhpType::Union(vec![PhpType::Str, PhpType::Void]);
            }
        }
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
    // A literal `[$object, 'method']` comparator is built as the descriptor the sorter binds
    // (the array form reaches the backend as a plain array and was refused as a "non-static
    // callback operand"). The receiver is evaluated once, in source order, after the array.
    if args.len() == 2 && matches!(&args[1].kind, ExprKind::ArrayLiteral(_)) {
        if let Some(sig) = sig {
            if let Some(StaticCallableBinding::InstanceMethod { object, method, direct_call: true, .. }) =
                static_callable_binding_for_expr(ctx, &args[1])
            {
                let array = lower_arg_with_signature(ctx, sig, 0, &args[0]);
                let target = CallableTarget::Method { object, method };
                let callback = super::scoped_values::lower_callable_array_value(ctx, &target, &args[1]);
                return vec![array, callback.value];
            }
        }
    }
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
