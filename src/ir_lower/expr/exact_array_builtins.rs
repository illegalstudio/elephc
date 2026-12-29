//! Purpose:
//! Runs builtins whose runtimes take only a list or only a hash on an exact PHP `array`, whose
//! boxed storage holds either one.
//!
//! Called from:
//! - `function_calls::lower_function_call_unviewed` and `callable_resolution`, for builtins that
//!   change a local by reference.
//! - `array_builtin_args::lower_builtin_call_args`, for by-value operands.
//!
//! Key details:
//! - `Op::ArrayToHash` reads the runtime heap kind, so one instruction gives a hash view of
//!   both layouts: PHP's list is the hash with keys `0..n-1`.
//! - A by-reference builtin works on a private hash that replaces the local's value after the
//!   call. The shared payload is separated by the builtin's own copy-on-write split.
//! - `array_splice()` has only a list runtime, which works in place. For a hash it is composed
//!   from `array_slice()` and `array_merge()`, which keep string keys and renumber integer ones
//!   exactly as it does. The layout is tested at run time, for any boxed receiver.
//! - `uasort()` and `uksort()` run user code, so `boxed_user_sort` owns them.
//! - The checker accepts an exact `array` for these builtins through
//!   `checker::builtins::hash_view_of_exact_array`, whose lists of names must match these.

use super::*;
use crate::parser::ast::CastType;
use crate::types::call_args::PlannedRegularArg;

/// Builtins that change their array in place and have a runtime for a hash of boxed values.
const IN_PLACE_HASH_BUILTINS: &[&str] = &["arsort", "asort", "shuffle"];

/// Builtins that read only array operands and have a runtime for hashes of boxed values.
const BY_VALUE_HASH_BUILTINS: &[&str] =
    &["array_diff", "array_diff_key", "array_intersect", "array_intersect_key"];

/// The runtime tag of a boxed cell whose payload is a list.
const LIST_PAYLOAD_TAG: i64 = 4;

/// The runtime tag of a boxed cell whose payload is a hash.
const HASH_PAYLOAD_TAG: i64 = 5;

/// The hash type both layouts of an exact PHP `array` are viewed as.
pub(super) fn hash_view_type() -> PhpType {
    PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed) }
}

/// Lowers a by-reference builtin whose array argument is a local holding an exact `array`.
///
/// Returns `None`, leaving the call to the ordinary lowering, for any other builtin, receiver
/// or argument shape.
pub(super) fn lower_in_place_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let canonical = php_symbol_key(name.trim_start_matches('\\'));
    let splice = canonical == "array_splice";
    if !splice && !IN_PLACE_HASH_BUILTINS.contains(&canonical.as_str())
        || ctx.functions.contains_key(name)
        || args.iter().any(is_spread_arg)
    {
        return None;
    }
    let position = args.iter().enumerate().position(|(index, arg)| match &arg.kind {
        ExprKind::NamedArg { name, .. } => name == "array",
        _ => index == 0,
    })?;
    let ExprKind::Variable(receiver) = &argument_value(&args[position]).kind else {
        return None;
    };
    // A boxed cell can hold either layout: a captured local, a `mixed` value, or a program global,
    // whose storage is boxed whatever type the checker inferred. `array_splice()` tests the layout
    // at run time, and its list arm raises the `TypeError` for a non-array. The checker refuses
    // the boxed non-arrays of the other builtins.
    let receiver_ty = ctx.local_type(receiver);
    let boxed = receiver_ty.codegen_repr() == PhpType::Mixed;
    let proven = !splice
        || boxes_exact_array(&receiver_ty)
        || ctx.builtin_call_types.get(&expr.span).is_some_and(PhpType::is_php_array);
    if !receiver_ty.is_php_array() && !(boxed && proven) {
        return None;
    }
    let receiver = Expr::new(ExprKind::Variable(receiver.clone()), args[position].span);
    if splice {
        return lower_splice(ctx, &receiver, position, args, expr);
    }
    let ExprKind::Variable(local) = &receiver.kind else {
        return None;
    };
    let source = ctx.load_local(local, Some(receiver.span));
    let hash = unbox_hash_param_storage(ctx, source, hash_view_type(), Some(receiver.span));
    let work = ctx.declare_synthetic_php_local(hash_view_type());
    ctx.store_local(&work, hash, hash_view_type(), Some(receiver.span));
    let work_read = Expr::new(ExprKind::Variable(work.clone()), receiver.span);
    let mut call_args = args.to_vec();
    match &mut call_args[position].kind {
        ExprKind::NamedArg { value, .. } => **value = work_read.clone(),
        _ => call_args[position] = work_read.clone(),
    }
    let result = lower_function_call(ctx, &Name::from(name), &call_args, expr);
    assign_local(ctx, local, PhpType::php_array(), &work_read);
    release_slot(ctx, &work, hash_view_type(), expr.span);
    Some(result)
}

/// Returns whether a value of type `ty`, which the checker proved an array, is boxed without a
/// known element layout. A `?array` that lost its null in a `??` is one; a nullable typed array
/// is not, because its payload keeps its own layout.
pub(super) fn boxes_exact_array(ty: &PhpType) -> bool {
    ty.codegen_repr() == PhpType::Mixed
        && array_builtin_args::nullable_concrete_container_payload(ty).is_none()
}

/// Gives every exact `array` operand of a by-value hash builtin its hash view.
///
/// `keeps_keys` says the call is `array_chunk()` or `array_slice()` with `preserve_keys`, the
/// form of those builtins that needs the source's keys.
pub(super) fn view_operands_as_hashes(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    keeps_keys: bool,
    operands: &mut [ValueId],
    span: Span,
) {
    // The set builtins take only arrays; a slice or chunk takes its bounds after the first operand.
    let arrays = if BY_VALUE_HASH_BUILTINS.contains(&canonical) {
        operands.len()
    } else if keeps_keys {
        1
    } else {
        return;
    };
    for (index, operand) in operands.iter_mut().enumerate().take(arrays) {
        let ty = ctx.builder.value_php_type(*operand);
        if !ty.is_php_array() && !boxes_exact_array(&ty) {
            continue;
        }
        // The checker proves only the first operand an array.
        if index > 0 && !ty.is_php_array() {
            require_array_operand(ctx, canonical, index + 1, *operand, span);
        }
        let source = LoweredValue { value: *operand, ir_type: ctx.builder.value_type(*operand) };
        let hash = unbox_hash_param_storage(ctx, source, hash_view_type(), Some(span));
        *operand = root_evaluated_call_argument(ctx, hash, span).value;
    }
}

/// Compares a runtime tag read by `Op::MixedTagOf` with a known one.
fn tag_equals(
    ctx: &mut LoweringContext<'_, '_>,
    tag: LoweredValue,
    expected: i64,
    span: Span,
) -> LoweredValue {
    let expected = ctx.emit_value(
        Op::ConstI64, Vec::new(), Some(Immediate::I64(expected)), PhpType::Int,
        Op::ConstI64.default_effects(), Some(span),
    );
    ctx.emit_value(
        Op::ICmp, vec![tag.value, expected.value],
        Some(Immediate::CmpPredicate(crate::ir::CmpPredicate::Eq)), PhpType::Bool,
        Op::ICmp.default_effects(), Some(span),
    )
}

/// Raises PHP's `TypeError` when the boxed operand at 1-based `position` is not an array.
fn require_array_operand(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    position: usize,
    operand: ValueId,
    span: Span,
) {
    // Reading the tag leaves the operand's ownership alone; an `is_array()` call would retire it.
    let tag = ctx.emit_value(
        Op::MixedTagOf, vec![operand], None, PhpType::Int,
        Op::MixedTagOf.default_effects(), Some(span),
    );
    let ready = ctx.builder.create_named_block("operand.array.valid", Vec::new());
    let invalid = ctx.builder.create_named_block("operand.array.invalid", Vec::new());
    let not_hash = ctx.builder.create_named_block("operand.array.list", Vec::new());
    for (payload, next) in [(HASH_PAYLOAD_TAG, not_hash), (LIST_PAYLOAD_TAG, invalid)] {
        let matches = tag_equals(ctx, tag, payload, span);
        ctx.builder.terminate(Terminator::CondBr {
            cond: matches.value, then_target: ready, then_args: Vec::new(),
            else_target: next, else_args: Vec::new(),
        });
        ctx.builder.position_at_end(next);
    }
    let initialized = ctx.initialized_slots_snapshot();
    let rejected = ctx.declare_synthetic_php_local(PhpType::Mixed);
    let value = LoweredValue { value: operand, ir_type: ctx.builder.value_type(operand) };
    let value = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
    ctx.store_local(&rejected, value, PhpType::Mixed, Some(span));
    let text = |text: String| Expr::new(ExprKind::StringLiteral(text), span);
    let given = enum_argument_guards::runtime_debug_type(
        &Expr::new(ExprKind::Variable(rejected), span), span,
    );
    let message = binary(BinOp::Concat,
        text(format!("{name}(): Argument #{position} must be of type array, ")),
        binary(BinOp::Concat, given, text(" given".to_string()), span), span);
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::Throw(Expr::new(
        ExprKind::NewObject { class_name: Name::unqualified("TypeError"), args: vec![message] }, span,
    )), span));
    ctx.builder.position_at_end(ready);
    ctx.restore_initialized_slots(initialized);
}

/// Lowers `array_splice()` on a local holding an exact `array`, whichever layout it has.
///
/// The other arguments are evaluated once, in source order, before the array is read. A list
/// then takes the ordinary in-place runtime and a hash is rebuilt around the removed window.
/// `None` when a required argument is missing or a name is unknown, which the ordinary path
/// reports.
fn lower_splice(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &Expr,
    receiver_position: usize,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let sig = call_signature(ctx, "array_splice", false)?;
    let plan = crate::types::call_args::plan_call_args(&sig, args, expr.span, false, false).ok()?;
    let mut sources: [Option<usize>; 4] = [None; 4];
    if plan.first_named_pos.is_none() {
        // The planner passes a positional-only call through in source order.
        for index in 0..plan.source_args.len() {
            *sources.get_mut(index)? = Some(index);
        }
    } else {
        for (parameter, planned) in plan.regular_args.iter().enumerate() {
            match planned {
                PlannedRegularArg::Source { source_index, .. } => {
                    *sources.get_mut(parameter)? = Some(*source_index);
                }
                PlannedRegularArg::Default(_) => {}
                PlannedRegularArg::SpreadElement { .. } => return None,
            }
        }
    }
    sources[1]?;
    let span = receiver.span;
    let mut temps: Vec<(String, PhpType)> = Vec::new();
    let mut values: Vec<Option<Expr>> = vec![None; args.len()];
    for (index, arg) in args.iter().enumerate() {
        let source = argument_value(arg);
        if index == receiver_position || matches!(source.kind, ExprKind::Null) {
            continue;
        }
        values[index] = Some(bind_temp(ctx, source, &mut temps));
    }
    let mut value_of = |parameter: usize| sources[parameter].and_then(|index| values[index].take());
    // Both layouts bind the offset as an integer once: comparing or adding the raw value would
    // follow the rules of its own type (`true`, `-1.5`, `"2"`).
    let offset = value_of(1).unwrap_or_else(|| Expr::new(ExprKind::IntLiteral(0), span));
    let offset = bind_temp(ctx, &cast(CastType::Int, offset, span), &mut temps);
    let length = value_of(2);
    // PHP inserts the replacement's values whatever its keys, and a scalar as one element.
    let replacement = value_of(3).map(|replacement| {
        let array = cast(CastType::Array, replacement, span);
        bind_temp(ctx, &call("array_values", vec![array], span), &mut temps)
    });
    let removed = ctx.declare_synthetic_php_local(PhpType::php_array());

    let array = lower_expr(ctx, receiver);
    let tag = ctx.emit_value(
        Op::MixedTagOf, vec![array.value], None, PhpType::Int,
        Op::MixedTagOf.default_effects(), Some(span),
    );
    let is_hash = tag_equals(ctx, tag, HASH_PAYLOAD_TAG, span);
    let hash_block = ctx.builder.create_named_block("splice.hash", Vec::new());
    let list_block = ctx.builder.create_named_block("splice.list", Vec::new());
    let done = ctx.builder.create_named_block("splice.done", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_hash.value,
        then_target: hash_block, then_args: Vec::new(),
        else_target: list_block, else_args: Vec::new(),
    });
    let initialized = ctx.initialized_slots_snapshot();

    ctx.builder.position_at_end(hash_block);
    splice_hash(ctx, receiver, &removed, &offset, length.as_ref(), replacement.as_ref(), expr);
    super::merge_temps::branch_to(ctx, done);

    ctx.builder.position_at_end(list_block);
    ctx.restore_initialized_slots(initialized);
    splice_list(ctx, receiver, &removed, offset, length, replacement, expr);
    super::merge_temps::branch_to(ctx, done);

    // Both arms initialize `removed`; every other slot they declare is released inside its arm.
    ctx.builder.position_at_end(done);
    for (temp, ty) in temps {
        release_slot(ctx, &temp, ty, expr.span);
    }
    let result = ctx.load_local(&removed, Some(expr.span));
    let result = crate::ir_lower::ownership::acquire_if_refcounted(ctx, result, Some(expr.span));
    release_slot(ctx, &removed, PhpType::php_array(), expr.span);
    Some(result)
}

/// Splices a list through the in-place runtime and stores the removed elements in `removed`.
fn splice_list(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &Expr,
    removed: &str,
    offset: Expr,
    length: Option<Expr>,
    replacement: Option<Expr>,
    expr: &Expr,
) {
    let name = "array_splice";
    let mut args = vec![receiver.clone(), offset];
    if length.is_some() || replacement.is_some() {
        args.push(length.unwrap_or_else(|| Expr::new(ExprKind::Null, receiver.span)));
    }
    args.extend(replacement);
    let sig = call_signature(ctx, name, false);
    begin_call_argument_evaluation(ctx);
    let previous_call_site = ctx.call_site_span.replace(expr.span);
    let mut operands = lower_builtin_call_args(ctx, name, sig.as_ref(), &args);
    ctx.call_site_span = previous_call_site;
    let intermediates = finish_call_argument_evaluation(ctx, &mut operands);
    let value =
        emit_builtin_call_value(ctx, name, operands, PhpType::php_array(), expr.span, None);
    retire_call_argument_intermediates(ctx, &intermediates);
    store_value_into_temp(ctx, removed, PhpType::php_array(), value, expr.span);
}

/// Splices a hash as the slices around the removed window, merged, and stores the window in
/// `removed`.
fn splice_hash(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &Expr,
    removed: &str,
    offset: &Expr,
    length: Option<&Expr>,
    replacement: Option<&Expr>,
    expr: &Expr,
) {
    let ExprKind::Variable(local) = &receiver.kind else {
        return;
    };
    let span = receiver.span;
    let mut temps: Vec<(String, PhpType)> = Vec::new();
    let count = bind_temp(ctx, &call("count", vec![receiver.clone()], span), &mut temps);
    let from_end = binary(BinOp::Add, count.clone(), offset.clone(), span);
    let zero = Expr::new(ExprKind::IntLiteral(0), span);
    // PHP clamps the offset into `0..=count` before it removes anything.
    let start = ternary(
        binary(BinOp::Lt, offset.clone(), zero.clone(), span),
        call("max", vec![zero.clone(), from_end], span),
        call("min", vec![offset.clone(), count], span),
        span,
    );
    let start = bind_temp(ctx, &cast(CastType::Int, start, span), &mut temps);

    let mut window = vec![receiver.clone(), start.clone()];
    window.extend(length.cloned());
    assign_local(ctx, removed, PhpType::php_array(), &call("array_slice", window, span));
    let removed_read = Expr::new(ExprKind::Variable(removed.to_string()), span);
    let resume = binary(BinOp::Add, start.clone(), call("count", vec![removed_read], span), span);
    let mut kept = call("array_slice", vec![receiver.clone(), zero, start], span);
    if let Some(replacement) = replacement {
        kept = call("array_merge", vec![kept, replacement.clone()], span);
    }
    let tail = call("array_slice", vec![receiver.clone(), resume], span);
    assign_local(ctx, local, PhpType::php_array(), &call("array_merge", vec![kept, tail], span));
    for (temp, ty) in temps {
        release_slot(ctx, &temp, ty, expr.span);
    }
}

/// Returns the value expression of a positional or named argument.
fn argument_value(arg: &Expr) -> &Expr {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => value,
        _ => arg,
    }
}

/// Evaluates `source` into a fresh local recorded in `temps` and returns a read of it.
fn bind_temp(
    ctx: &mut LoweringContext<'_, '_>,
    source: &Expr,
    temps: &mut Vec<(String, PhpType)>,
) -> Expr {
    let value = lower_expr(ctx, source);
    let ty = normalize_value_php_type(ctx.builder.value_php_type(value.value));
    let temp = ctx.declare_synthetic_php_local(ty.clone());
    ctx.store_local(&temp, value, ty.clone(), Some(source.span));
    temps.push((temp.clone(), ty));
    Expr::new(ExprKind::Variable(temp), source.span)
}

/// Stores `source` in the local `name`, in the storage its type `ty` declares.
fn assign_local(ctx: &mut LoweringContext<'_, '_>, name: &str, ty: PhpType, source: &Expr) {
    let value = lower_expr(ctx, source);
    store_value_into_temp(ctx, name, ty, value, source.span);
}

/// Releases a generated local once its value is no longer read.
fn release_slot(ctx: &mut LoweringContext<'_, '_>, name: &str, ty: PhpType, span: Span) {
    let slot = ctx.declare_local(name, ty);
    ctx.emit_void(
        Op::ReleaseLocalSlot,
        Vec::new(),
        Some(Immediate::LocalSlot(slot)),
        Op::ReleaseLocalSlot.default_effects(),
        Some(span),
    );
}

/// Builds a builtin call at `span`. The span is an argument's, never a call's, so no checker
/// result type is filed under it and the result type comes from the operands.
fn call(name: &str, args: Vec<Expr>, span: Span) -> Expr {
    Expr::new(ExprKind::FunctionCall { name: Name::from(name), args }, span)
}

/// Builds a cast of `value` to `target` at `span`.
fn cast(target: CastType, value: Expr, span: Span) -> Expr {
    Expr::new(ExprKind::Cast { target, expr: Box::new(value) }, span)
}

/// Builds a binary operation at `span`.
fn binary(op: BinOp, left: Expr, right: Expr, span: Span) -> Expr {
    Expr::new(ExprKind::BinaryOp { left: Box::new(left), op, right: Box::new(right) }, span)
}

/// Builds `condition ? then_expr : else_expr` at `span`.
fn ternary(condition: Expr, then_expr: Expr, else_expr: Expr, span: Span) -> Expr {
    Expr::new(
        ExprKind::Ternary {
            condition: Box::new(condition),
            then_expr: Box::new(then_expr),
            else_expr: Box::new(else_expr),
        },
        span,
    )
}
