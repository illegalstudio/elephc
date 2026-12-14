//! Purpose:
//! Shared EIR lowering for `SplFileInfo` constructor surplus and unpacked positional arguments.
//!
//! Called from:
//! - `crate::ir_lower::expr::object_construction::lower_new_object()`
//! - `crate::ir_lower::expr::dynamic_constructors::dynamic_new_class_is_planning_candidate()`
//!
//! Key details:
//! - Keeps evaluated argument temporaries rooted through argument evaluation and arity throws so
//!   destructors run after later argument side effects and unwind cleanly.
//! - Counts dynamic unpacked positional arguments before binding `$filename` so both direct and
//!   dynamic-class construction throw PHP's `ArgumentCountError`.

use super::*;

/// Returns whether `owner` resolves `SplFileInfo::__construct` directly or by inheritance.
pub(super) fn owner_declares_spl_file_info_constructor(
    owner: Option<(&str, &crate::types::ClassInfo)>,
) -> bool {
    owner.is_some_and(|(name, info)| {
        info.method_declaring_classes
            .get("__construct")
            .map(String::as_str)
            .unwrap_or(name)
            == "SplFileInfo"
    })
}

/// Returns whether `class_name` should dispatch through fixed-class `SplFileInfo` lowering for a
/// dynamic `new $class(...)` call with unpacked positional arguments or direct `SplFileInfo`
/// surplus positional arguments.
pub(super) fn is_spl_file_info_dynamic_new_candidate(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    args: &[Expr],
) -> bool {
    let trimmed = class_name.trim_start_matches('\\');
    let owner = crate::types::constructor_owner(ctx.classes, trimmed);
    if !owner_declares_spl_file_info_constructor(owner) {
        return false;
    }
    if crate::types::call_args::has_named_args(args) {
        return false;
    }
    if args.iter().any(is_spread_arg) {
        return !is_string_keyed_assoc_spread_only(ctx, args);
    }
    trimmed == "SplFileInfo" && args.len() > 1
}

/// Lowers `SplFileInfo` (and inheriting subclass) constructions that require runtime arity checks
/// before parameter binding, returning `None` when ordinary fixed-arity lowering applies.
pub(super) fn lower_spl_file_info_new_object(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &Name,
    owner: Option<(&str, &crate::types::ClassInfo)>,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !owner_declares_spl_file_info_constructor(owner) {
        return None;
    }
    if crate::types::call_args::has_named_args(args) {
        return None;
    }
    let expanded = has_static_call_spread_args(args).then(|| expand_static_call_spread_args(args));
    let effective_args = expanded.as_deref().unwrap_or(args);
    if crate::types::call_args::has_named_args(effective_args) {
        return None;
    }
    let php_type = PhpType::Object(class_name.as_str().to_string());
    if plain_positional_call_args(effective_args) {
        if effective_args.len() == 1 {
            return None;
        }
        return Some(lower_spl_file_info_static_arity_throw(
            ctx,
            effective_args,
            php_type,
            expr.span,
        ));
    }
    if is_string_keyed_assoc_spread_only(ctx, effective_args) {
        return None;
    }
    let sig = owner
        .and_then(|(_, info)| info.methods.get("__construct"))
        .cloned()?;
    Some(lower_spl_file_info_dynamic_spread(
        ctx,
        class_name,
        &sig,
        effective_args,
        php_type,
        expr.span,
    ))
}

/// Returns true when the call is a single spread over a statically non-int-keyed associative array.
fn is_string_keyed_assoc_spread_only(ctx: &LoweringContext<'_, '_>, args: &[Expr]) -> bool {
    let [arg] = args else {
        return false;
    };
    let ExprKind::Spread(inner) = &arg.kind else {
        return false;
    };
    if !is_assoc_spread_source(ctx, inner) {
        return false;
    }
    !matches!(
        spread_source_storage_type_for_ir(ctx, inner).codegen_repr(),
        PhpType::AssocArray { key, .. } if key.codegen_repr() == PhpType::Int
    )
}

/// Evaluates positional arguments in source order with shared call-operand rooting and throws
/// `ArgumentCountError` for a statically known invalid `SplFileInfo::__construct` argument count.
fn lower_spl_file_info_static_arity_throw(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    php_type: PhpType,
    span: Span,
) -> LoweredValue {
    begin_call_argument_evaluation(ctx);
    let mut operands = lower_args(ctx, args);
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut operands);
    let roots = root_user_call_operands(
        ctx,
        &mut operands,
        None,
        &ReturnArgAlias::None,
        &php_type,
        span,
    );
    let message = format!(
        "SplFileInfo::__construct() expects exactly 1 argument, {} given",
        args.len()
    );
    let result = crate::ir_lower::stmt::lower_throw_access_exception_expr_as(
        ctx,
        "ArgumentCountError",
        &message,
        span,
        php_type,
    );
    release_owned_call_arg_temporaries_with_roots(
        ctx,
        &operands,
        None,
        &ReturnArgAlias::None,
        None,
        &roots,
        span,
    );
    retire_call_argument_intermediates(ctx, &evaluation_intermediates);
    result
}

/// Evaluates positional prefix and spread sources with shared rooting, counts the unpacked
/// positional arguments before binding `$filename`, and either throws `ArgumentCountError` or
/// constructs the `SplFileInfo` instance.
fn lower_spl_file_info_dynamic_spread(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &Name,
    sig: &FunctionSig,
    args: &[Expr],
    php_type: PhpType,
    span: Span,
) -> LoweredValue {
    let positional_count = args.iter().filter(|arg| !is_spread_arg(arg)).count();
    let can_succeed = positional_count <= 1;
    let result_staging = can_succeed
        .then(|| {
            prepublish_user_call_result(ctx, Some(sig), &ReturnArgAlias::None, &php_type, span)
        })
        .flatten();

    begin_call_argument_evaluation(ctx);
    let mut raw_operands = Vec::with_capacity(args.len());
    let mut is_spread = Vec::with_capacity(args.len());
    for (index, arg) in args.iter().enumerate() {
        let (inner, spread_flag) = match &arg.kind {
            ExprKind::Spread(inner) => (inner.as_ref(), true),
            _ => (arg, false),
        };
        let value = lower_expr(ctx, inner);
        let value = if index + 1 < args.len() {
            root_evaluated_call_argument(ctx, value, arg.span).value
        } else {
            value.value
        };
        raw_operands.push(value);
        is_spread.push(spread_flag);
    }
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut raw_operands);
    let roots = root_user_call_operands(
        ctx,
        &mut raw_operands,
        None,
        &ReturnArgAlias::None,
        &php_type,
        span,
    );

    let (total, captured_first) = count_spl_file_info_unpacked_args(
        ctx,
        args,
        &raw_operands,
        &is_spread,
        positional_count,
        can_succeed,
        span,
    );

    if !can_succeed {
        let result = emit_spl_file_info_dynamic_arity_throw_expr(ctx, total, span, php_type);
        if let Some(slot_name) = captured_first {
            retire_owned_call_operand(ctx, ctx.local_slots[&slot_name], span);
        }
        release_owned_call_arg_temporaries_with_roots(
            ctx,
            &raw_operands,
            None,
            &ReturnArgAlias::None,
            None,
            &roots,
            span,
        );
        retire_call_argument_intermediates(ctx, &evaluation_intermediates);
        return result;
    }

    let one = emit_i64_at_span(ctx, 1, span);
    let valid = ctx.emit_value(
        Op::ICmp,
        vec![total.value, one.value],
        Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
        PhpType::Bool,
        Op::ICmp.default_effects(),
        Some(span),
    );
    let ok_block = ctx
        .builder
        .create_named_block("spl_file_info.arity.ok", Vec::new());
    let bad_block = ctx
        .builder
        .create_named_block("spl_file_info.arity.bad", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: valid.value,
        then_target: ok_block,
        then_args: Vec::new(),
        else_target: bad_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(bad_block);
    emit_spl_file_info_dynamic_arity_throw_terminator(ctx, total, span);

    ctx.builder.position_at_end(ok_block);
    begin_call_argument_evaluation(ctx);
    let filename_arg = if positional_count == 1 {
        borrow_rooted_value(ctx, raw_operands[0], span)
    } else if let Some(first_slot) = &captured_first {
        ctx.load_local(first_slot, Some(span))
    } else {
        extract_indexed_first_element(ctx, raw_operands[0], span)
    };
    let prepared = prepare_spl_file_info_filename_operand(ctx, filename_arg, span);
    let previous_description = ctx
        .call_description
        .replace("SplFileInfo::__construct".to_string());
    let previous_call_site = ctx.call_site_span.replace(span);
    let sources = [super::scalar_param_guards::GuardSource::Unrecorded];
    let mut ctor_operands =
        coerce_operands_to_params_guarded(ctx, sig, vec![prepared.value], Some(&sources), false);
    ctx.call_description = previous_description;
    ctx.call_site_span = previous_call_site;
    let bind_intermediates = finish_call_argument_evaluation(ctx, &mut ctor_operands);
    let bind_roots = root_user_call_operands(
        ctx,
        &mut ctor_operands,
        Some(sig),
        &ReturnArgAlias::None,
        &php_type,
        span,
    );

    let data = ctx.intern_class_name(class_name.as_str());
    let object = ctx.emit_value(
        Op::ObjectNew,
        ctor_operands.clone(),
        Some(Immediate::Data(data)),
        php_type,
        Op::ObjectNew.default_effects(),
        Some(span),
    );
    stage_call_result(ctx, result_staging.as_ref(), object, span);
    release_owned_call_arg_temporaries_with_roots(
        ctx,
        &ctor_operands,
        None,
        &ReturnArgAlias::None,
        Some(sig),
        &bind_roots,
        span,
    );
    retire_call_argument_intermediates(ctx, &bind_intermediates);
    if let Some(slot_name) = captured_first {
        retire_owned_call_operand(ctx, ctx.local_slots[&slot_name], span);
    }
    release_owned_call_arg_temporaries_with_roots(
        ctx,
        &raw_operands,
        None,
        &ReturnArgAlias::None,
        None,
        &roots,
        span,
    );
    retire_call_argument_intermediates(ctx, &evaluation_intermediates);
    take_prepublished_call_result(ctx, result_staging, object, span)
}

/// Counts total positional arguments contributed by `positional_count` plus every spread operand,
/// capturing the first unpacked element into a rooted `Mixed` slot when multiple spreads or
/// non-indexed iterables can supply `$filename`.
fn count_spl_file_info_unpacked_args(
    ctx: &mut LoweringContext<'_, '_>,
    args: &[Expr],
    raw_operands: &[ValueId],
    is_spread: &[bool],
    positional_count: usize,
    can_succeed: bool,
    span: Span,
) -> (LoweredValue, Option<String>) {
    let spread_indices: Vec<usize> = is_spread
        .iter()
        .enumerate()
        .filter_map(|(index, flag)| flag.then_some(index))
        .collect();
    let all_indexed = spread_indices.iter().all(|&index| {
        matches!(
            ctx.builder.value_php_type(raw_operands[index]).codegen_repr(),
            PhpType::Array(_)
        )
    });
    if all_indexed && (positional_count >= 1 || spread_indices.len() == 1) {
        let mut total = emit_i64_at_span(ctx, positional_count as i64, span);
        for index in spread_indices {
            let arg_span = args[index].span;
            let source = borrow_rooted_value(ctx, raw_operands[index], arg_span);
            super::array_push_spread::validate_unpack_source_value(ctx, source, arg_span);
            let len = ctx.emit_value(
                Op::ArrayLen,
                vec![raw_operands[index]],
                None,
                PhpType::Int,
                Op::ArrayLen.default_effects(),
                Some(arg_span),
            );
            total = if positional_count == 0 && index == 0 {
                len
            } else {
                ctx.emit_value(
                    Op::IAdd,
                    vec![total.value, len.value],
                    None,
                    PhpType::Int,
                    Op::IAdd.default_effects(),
                    Some(arg_span),
                )
            };
        }
        return (total, None);
    }

    let total_slot = ctx.declare_hidden_temp(PhpType::Int);
    let initial_total = emit_i64_at_span(ctx, positional_count as i64, span);
    ctx.store_local(&total_slot, initial_total, PhpType::Int, Some(span));
    let captured_first = if can_succeed && positional_count == 0 {
        let name = ctx.declare_hidden_temp(PhpType::Mixed);
        store_expr_into_temp(
            ctx,
            &name,
            PhpType::Mixed,
            &Expr::new(ExprKind::Null, span),
            span,
        );
        register_owned_call_operand(ctx, ctx.local_slots[&name], span);
        Some(name)
    } else {
        None
    };

    for index in spread_indices {
        let arg_span = args[index].span;
        let spread_id = raw_operands[index];
        if matches!(
            ctx.builder.value_php_type(spread_id).codegen_repr(),
            PhpType::Array(_)
        ) {
            let source = borrow_rooted_value(ctx, spread_id, arg_span);
            super::array_push_spread::validate_unpack_source_value(ctx, source, arg_span);
            let len = ctx.emit_value(
                Op::ArrayLen,
                vec![spread_id],
                None,
                PhpType::Int,
                Op::ArrayLen.default_effects(),
                Some(arg_span),
            );
            if let Some(first_slot) = &captured_first {
                let current = ctx.load_local(&total_slot, Some(arg_span));
                let zero = emit_i64_at_span(ctx, 0, arg_span);
                let total_is_zero = ctx.emit_value(
                    Op::ICmp,
                    vec![current.value, zero.value],
                    Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
                    PhpType::Bool,
                    Op::ICmp.default_effects(),
                    Some(arg_span),
                );
                let len_positive = ctx.emit_value(
                    Op::ICmp,
                    vec![len.value, zero.value],
                    Some(Immediate::CmpPredicate(CmpPredicate::Sgt)),
                    PhpType::Bool,
                    Op::ICmp.default_effects(),
                    Some(arg_span),
                );
                let take_first = ctx.emit_value(
                    Op::IBitAnd,
                    vec![total_is_zero.value, len_positive.value],
                    None,
                    PhpType::Bool,
                    Op::IBitAnd.default_effects(),
                    Some(arg_span),
                );
                let capture_block = ctx
                    .builder
                    .create_named_block("spl_file_info.spread.capture", Vec::new());
                let after_block = ctx
                    .builder
                    .create_named_block("spl_file_info.spread.after", Vec::new());
                ctx.builder.terminate(Terminator::CondBr {
                    cond: take_first.value,
                    then_target: capture_block,
                    then_args: Vec::new(),
                    else_target: after_block,
                    else_args: Vec::new(),
                });
                ctx.builder.position_at_end(capture_block);
                let elem = extract_indexed_first_element(ctx, spread_id, arg_span);
                store_value_into_temp(ctx, first_slot, PhpType::Mixed, elem, arg_span);
                branch_to(ctx, after_block);
                ctx.builder.position_at_end(after_block);
            }
            let current = ctx.load_local(&total_slot, Some(arg_span));
            let sum = ctx.emit_value(
                Op::IAdd,
                vec![current.value, len.value],
                None,
                PhpType::Int,
                Op::IAdd.default_effects(),
                Some(arg_span),
            );
            ctx.store_local(&total_slot, sum, PhpType::Int, Some(arg_span));
            continue;
        }

        count_non_indexed_spl_file_info_spread(
            ctx,
            spread_id,
            &total_slot,
            captured_first.as_deref(),
            arg_span,
        );
    }

    (ctx.load_local(&total_slot, Some(span)), captured_first)
}

/// Iterates one non-indexed spread source once to count its entries and optionally capture the
/// first element while rejecting unknown string keys.
fn count_non_indexed_spl_file_info_spread(
    ctx: &mut LoweringContext<'_, '_>,
    spread_id: ValueId,
    total_slot: &str,
    captured_first: Option<&str>,
    span: Span,
) {
    let source = borrow_rooted_value(ctx, spread_id, span);
    super::array_push_spread::validate_unpack_source_value(ctx, source, span);
    let (iterator, iterator_owner, _) = ctx.emit_iter_start(source, false, span);
    let key_slot = captured_first.map(|_| {
        let name = ctx.declare_hidden_temp(PhpType::Mixed);
        store_expr_into_temp(
            ctx,
            &name,
            PhpType::Mixed,
            &Expr::new(ExprKind::Null, span),
            span,
        );
        register_owned_call_operand(ctx, ctx.local_slots[&name], span);
        name
    });
    let header = ctx
        .builder
        .create_named_block("spl_file_info.iter.next", Vec::new());
    let body = ctx
        .builder
        .create_named_block("spl_file_info.iter.body", Vec::new());
    let exit = ctx
        .builder
        .create_named_block("spl_file_info.iter.exit", Vec::new());
    branch_to(ctx, header);

    ctx.builder.position_at_end(header);
    let next = ctx.emit_value(
        Op::IterNext,
        vec![iterator.value],
        None,
        PhpType::Bool,
        Op::IterNext.default_effects(),
        Some(span),
    );
    ctx.builder.terminate(Terminator::CondBr {
        cond: next.value,
        then_target: body,
        then_args: Vec::new(),
        else_target: exit,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(body);
    if let (Some(first_slot), Some(key_slot)) = (captured_first, key_slot.as_deref()) {
        let current = ctx.load_local(total_slot, Some(span));
        let zero = emit_i64_at_span(ctx, 0, span);
        let is_first = ctx.emit_value(
            Op::ICmp,
            vec![current.value, zero.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
            PhpType::Bool,
            Op::ICmp.default_effects(),
            Some(span),
        );
        let capture = ctx
            .builder
            .create_named_block("spl_file_info.iter.capture", Vec::new());
        let after_capture = ctx
            .builder
            .create_named_block("spl_file_info.iter.after_capture", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_first.value,
            then_target: capture,
            then_args: Vec::new(),
            else_target: after_capture,
            else_args: Vec::new(),
        });

        ctx.builder.position_at_end(capture);
        let key_value = ctx.emit_value(
            Op::IterCurrentKey,
            vec![iterator.value],
            None,
            PhpType::Mixed,
            Op::IterCurrentKey.default_effects(),
            Some(span),
        );
        ctx.store_local(key_slot, key_value, PhpType::Mixed, Some(span));
        let key_expr = Expr::new(ExprKind::Variable(key_slot.to_string()), span);
        let is_string_expr = Expr::new(
            ExprKind::FunctionCall {
                name: Name::unqualified("is_string"),
                args: vec![key_expr.clone()],
            },
            span,
        );
        let is_string = lower_expr(ctx, &is_string_expr);
        let check_name = ctx
            .builder
            .create_named_block("spl_file_info.iter.check_name", Vec::new());
        let store_value = ctx
            .builder
            .create_named_block("spl_file_info.iter.store_value", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_string.value,
            then_target: check_name,
            then_args: Vec::new(),
            else_target: store_value,
            else_args: Vec::new(),
        });

        ctx.builder.position_at_end(check_name);
        let matches_filename_expr = Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(key_expr.clone()),
                op: BinOp::StrictEq,
                right: Box::new(Expr::new(
                    ExprKind::StringLiteral("filename".to_string()),
                    span,
                )),
            },
            span,
        );
        let matches_filename = lower_expr(ctx, &matches_filename_expr);
        let unknown_name = ctx
            .builder
            .create_named_block("spl_file_info.iter.unknown_name", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: matches_filename.value,
            then_target: store_value,
            then_args: Vec::new(),
            else_target: unknown_name,
            else_args: Vec::new(),
        });

        ctx.builder.position_at_end(unknown_name);
        let unknown_msg = Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(Expr::new(
                    ExprKind::StringLiteral("Unknown named parameter $".to_string()),
                    span,
                )),
                op: BinOp::Concat,
                right: Box::new(key_expr),
            },
            span,
        );
        let exc_expr = Expr::new(
            ExprKind::NewObject {
                class_name: Name::unqualified("Error"),
                args: vec![unknown_msg],
            },
            span,
        );
        let exc = lower_expr(ctx, &exc_expr);
        ctx.builder
            .terminate(Terminator::Throw { value: exc.value });

        ctx.builder.position_at_end(store_value);
        let current_value = ctx.emit_value(
            Op::IterCurrentValue,
            vec![iterator.value],
            None,
            PhpType::Mixed,
            Op::IterCurrentValue.default_effects(),
            Some(span),
        );
        ctx.store_local(first_slot, current_value, PhpType::Mixed, Some(span));
        branch_to(ctx, after_capture);
        ctx.builder.position_at_end(after_capture);
    }

    let current = ctx.load_local(total_slot, Some(span));
    let one = emit_i64_at_span(ctx, 1, span);
    let incremented = ctx.emit_value(
        Op::IAdd,
        vec![current.value, one.value],
        None,
        PhpType::Int,
        Op::IAdd.default_effects(),
        Some(span),
    );
    ctx.store_local(total_slot, incremented, PhpType::Int, Some(span));
    branch_to(ctx, header);

    ctx.builder.position_at_end(exit);
    if let Some(key_slot) = key_slot {
        retire_owned_call_operand(ctx, ctx.local_slots[&key_slot], span);
    }
    if let Some(slot) = iterator_owner {
        ctx.retire_iter_start_owner(slot, span);
    }
}

/// Emits a `Borrow` view of an already rooted operand so reads do not claim or release its owner.
fn borrow_rooted_value(
    ctx: &mut LoweringContext<'_, '_>,
    value_id: ValueId,
    span: Span,
) -> LoweredValue {
    let php_type = ctx.builder.value_php_type(value_id);
    let ir_type = ctx.builder.value_type(value_id);
    if matches!(Ownership::for_php_type(&php_type), Ownership::NonHeap) {
        return LoweredValue { value: value_id, ir_type };
    }
    let borrowed = ctx
        .builder
        .emit_with_effects(
            Op::Borrow,
            vec![value_id],
            None,
            ir_type,
            php_type,
            Ownership::Borrowed,
            Op::Borrow.default_effects(),
            Some(span),
        )
        .expect("borrow produces a value");
    LoweredValue {
        value: borrowed,
        ir_type,
    }
}

/// Reads element 0 from a rooted indexed spread without releasing the spread container.
fn extract_indexed_first_element(
    ctx: &mut LoweringContext<'_, '_>,
    spread_id: ValueId,
    span: Span,
) -> LoweredValue {
    let borrowed = borrow_rooted_value(ctx, spread_id, span);
    let zero = Expr::new(ExprKind::IntLiteral(0), span);
    let access = Expr::new(
        ExprKind::ArrayAccess {
            array: Box::new(Expr::new(ExprKind::Null, span)),
            index: Box::new(zero.clone()),
        },
        span,
    );
    lower_array_access_from_value(ctx, borrowed, &zero, &access, false)
}

/// Boxes non-string concrete operands as `Mixed` so `coerce_operands_to_params_guarded` enforces
/// PHP's runtime `string` parameter binding (including `Stringable` and `TypeError`) for any type.
fn prepare_spl_file_info_filename_operand(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    let ty = ctx.builder.value_php_type(value.value).codegen_repr();
    if matches!(ty, PhpType::Str | PhpType::Mixed | PhpType::Union(_)) {
        return value;
    }
    let boxed = ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span));
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
    boxed
}

/// Builds the runtime `ArgumentCountError` expression for `SplFileInfo::__construct()`.
fn build_spl_file_info_arity_exception_expr(
    ctx: &mut LoweringContext<'_, '_>,
    total: LoweredValue,
    span: Span,
) -> Expr {
    let count_temp = ctx.declare_hidden_temp(PhpType::Int);
    ctx.store_local(&count_temp, total, PhpType::Int, Some(span));
    let message = Expr::new(
        ExprKind::BinaryOp {
            left: Box::new(Expr::new(
                ExprKind::BinaryOp {
                    left: Box::new(Expr::new(
                        ExprKind::StringLiteral(
                            "SplFileInfo::__construct() expects exactly 1 argument, ".to_string(),
                        ),
                        span,
                    )),
                    op: BinOp::Concat,
                    right: Box::new(Expr::new(ExprKind::Variable(count_temp), span)),
                },
                span,
            )),
            op: BinOp::Concat,
            right: Box::new(Expr::new(
                ExprKind::StringLiteral(" given".to_string()),
                span,
            )),
        },
        span,
    );
    Expr::new(
        ExprKind::NewObject {
            class_name: Name::unqualified("ArgumentCountError"),
            args: vec![message],
        },
        span,
    )
}

/// Throws `ArgumentCountError` with the runtime unpacked argument count and terminates the block.
fn emit_spl_file_info_dynamic_arity_throw_terminator(
    ctx: &mut LoweringContext<'_, '_>,
    total: LoweredValue,
    span: Span,
) {
    let exception_expr = build_spl_file_info_arity_exception_expr(ctx, total, span);
    let exception = lower_expr(ctx, &exception_expr);
    ctx.builder
        .terminate(Terminator::Throw { value: exception.value });
}

/// Throws `ArgumentCountError` with the runtime unpacked argument count in expression position,
/// returning a typed null placeholder so surrounding lowering stays well-formed.
fn emit_spl_file_info_dynamic_arity_throw_expr(
    ctx: &mut LoweringContext<'_, '_>,
    total: LoweredValue,
    span: Span,
    php_type: PhpType,
) -> LoweredValue {
    let exception_expr = build_spl_file_info_arity_exception_expr(ctx, total, span);
    let exception = lower_expr(ctx, &exception_expr);
    ctx.emit_void(
        Op::ThrowException,
        vec![exception.value],
        None,
        Op::ThrowException.default_effects(),
        Some(span),
    );
    let ir_type = value_ir_type(&php_type);
    let ownership = if matches!(Ownership::for_php_type(&php_type), Ownership::NonHeap) {
        Ownership::NonHeap
    } else {
        Ownership::Borrowed
    };
    LoweredValue {
        value: ctx
            .builder
            .emit_with_effects(
                Op::ConstNull,
                Vec::new(),
                None,
                ir_type,
                php_type,
                ownership,
                Op::ConstNull.default_effects(),
                Some(span),
            )
            .expect("const_null produces a value"),
        ir_type,
    }
}
