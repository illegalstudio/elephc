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
//! - Validates every unpacked spread key (key type, unknown names, duplicate `$filename`, and
//!   positional arguments after named arguments within a spread) and counts unpacked arguments
//!   before binding `$filename` on both direct and dynamic-class construction.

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
/// dynamic `new $class(...)` call with unpacked arguments or direct `SplFileInfo` surplus
/// positional arguments.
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
    if args.iter().any(is_spread_arg) {
        return true;
    }
    if crate::types::call_args::has_named_args(args) {
        return false;
    }
    trimmed == "SplFileInfo" && args.len() > 1
}

/// Lowers `SplFileInfo` (and inheriting subclass) constructions that require runtime key or arity
/// checks before parameter binding, returning `None` when ordinary fixed-arity lowering applies.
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
    let has_spread = args.iter().any(is_spread_arg);
    if !has_spread && crate::types::call_args::has_named_args(args) {
        return None;
    }
    let php_type = PhpType::Object(class_name.as_str().to_string());
    if !has_spread {
        if args.len() == 1 {
            return None;
        }
        return Some(lower_spl_file_info_static_arity_throw(
            ctx,
            args,
            php_type,
            expr.span,
        ));
    }
    let sig = owner
        .and_then(|(_, info)| info.methods.get("__construct"))
        .cloned()?;
    if has_static_call_spread_args(args) {
        let expanded = expand_static_call_spread_args(args);
        if plain_positional_call_args(&expanded) {
            if expanded.len() == 1 {
                return None;
            }
            return Some(lower_spl_file_info_static_arity_throw(
                ctx,
                &expanded,
                php_type,
                expr.span,
            ));
        }
        if !expanded.iter().any(is_spread_arg)
            && crate::types::call_args::plan_call_args(&sig, &expanded, expr.span, false, false)
                .is_ok()
        {
            return None;
        }
    }
    Some(lower_spl_file_info_dynamic_spread(
        ctx,
        class_name,
        &sig,
        args,
        php_type,
        expr.span,
    ))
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

/// Evaluates positional arguments and consumes each spread source once at its argument position
/// before the next argument expression runs, counts the unpacked positional arguments before
/// binding `$filename`, and either throws `ArgumentCountError` or constructs the `SplFileInfo`
/// instance.
fn lower_spl_file_info_dynamic_spread(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &Name,
    sig: &FunctionSig,
    args: &[Expr],
    php_type: PhpType,
    span: Span,
) -> LoweredValue {
    let positional_count = args
        .iter()
        .filter(|arg| !is_spread_arg(arg) && !matches!(arg.kind, ExprKind::NamedArg { .. }))
        .count();
    let can_succeed = positional_count <= 1;
    let result_staging = can_succeed
        .then(|| {
            prepublish_user_call_result(ctx, Some(sig), &ReturnArgAlias::None, &php_type, span)
        })
        .flatten();

    let total_slot = ctx.declare_hidden_temp(PhpType::Int);
    let zero = emit_i64_at_span(ctx, 0, span);
    ctx.store_local(&total_slot, zero, PhpType::Int, Some(span));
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

    begin_call_argument_evaluation(ctx);
    let mut positional_operands = Vec::with_capacity(positional_count);
    for (index, arg) in args.iter().enumerate() {
        match &arg.kind {
            ExprKind::Spread(inner) => {
                consume_spl_file_info_spread_arg(
                    ctx,
                    inner,
                    arg.span,
                    &total_slot,
                    captured_first.as_deref(),
                );
                continue;
            }
            ExprKind::NamedArg { name, value } => {
                consume_spl_file_info_named_arg(
                    ctx,
                    name,
                    value,
                    arg.span,
                    &total_slot,
                    captured_first.as_deref(),
                );
                continue;
            }
            _ => {}
        }
        let value = lower_expr(ctx, arg);
        let value = if index + 1 < args.len() {
            pin_evaluated_call_argument(ctx, value, arg.span).value
        } else {
            value.value
        };
        positional_operands.push(value);
        increment_total_slot(ctx, &total_slot, arg.span);
    }
    let evaluation_intermediates = finish_call_argument_evaluation(ctx, &mut positional_operands);
    let roots = root_user_call_operands(
        ctx,
        &mut positional_operands,
        None,
        &ReturnArgAlias::None,
        &php_type,
        span,
    );
    let total = ctx.load_local(&total_slot, Some(span));

    if !can_succeed {
        let result = emit_spl_file_info_dynamic_arity_throw_expr(ctx, total, span, php_type);
        release_owned_call_arg_temporaries_with_roots(
            ctx,
            &positional_operands,
            None,
            &ReturnArgAlias::None,
            None,
            &roots,
            span,
        );
        retire_call_argument_intermediates(ctx, &evaluation_intermediates);
        if let Some(slot_name) = captured_first {
            retire_owned_call_operand(ctx, ctx.local_slots[&slot_name], span);
        }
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
        borrow_rooted_value(ctx, positional_operands[0], span)
    } else {
        let first_slot = captured_first
            .as_deref()
            .expect("zero-positional call captures first unpacked argument");
        ctx.load_local(first_slot, Some(span))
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
    release_owned_call_arg_temporaries_with_roots(
        ctx,
        &positional_operands,
        None,
        &ReturnArgAlias::None,
        None,
        &roots,
        span,
    );
    retire_call_argument_intermediates(ctx, &evaluation_intermediates);
    if let Some(slot_name) = captured_first {
        retire_owned_call_operand(ctx, ctx.local_slots[&slot_name], span);
    }
    take_prepublished_call_result(ctx, result_staging, object, span)
}

/// Evaluates one explicit named argument at its source position, validates the parameter name and
/// occupancy, and captures `$filename` when unbound.
fn consume_spl_file_info_named_arg(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    value_expr: &Expr,
    arg_span: Span,
    total_slot: &str,
    captured_first: Option<&str>,
) {
    begin_call_argument_evaluation(ctx);
    let value = lower_expr(ctx, value_expr);
    let value = pin_evaluated_call_argument(ctx, value, arg_span);
    let mut named_operands = vec![value.value];
    let named_intermediates = finish_call_argument_evaluation(ctx, &mut named_operands);
    let named_roots = root_user_call_operands(
        ctx,
        &mut named_operands,
        None,
        &ReturnArgAlias::None,
        &PhpType::Void,
        arg_span,
    );

    if name != "filename" {
        let invalid = lower_expr(ctx, &Expr::new(ExprKind::BoolLiteral(false), arg_span));
        super::array_push_spread::require(
            ctx,
            invalid,
            "Error",
            &format!("Unknown named parameter ${name}"),
            true,
            arg_span,
        );
    } else {
        require_spl_file_info_filename_unbound(ctx, total_slot, arg_span);
        if let Some(first_slot) = captured_first {
            let borrowed = borrow_rooted_value(ctx, named_operands[0], arg_span);
            store_value_into_temp(ctx, first_slot, PhpType::Mixed, borrowed, arg_span);
        }
        increment_total_slot(ctx, total_slot, arg_span);
    }

    release_owned_call_arg_temporaries_with_roots(
        ctx,
        &named_operands,
        None,
        &ReturnArgAlias::None,
        None,
        &named_roots,
        arg_span,
    );
    retire_call_argument_intermediates(ctx, &named_intermediates);
}

/// Evaluates, validates, consumes once, and retires one `...$source` argument at its source
/// position before later argument expressions run, updating `total_slot`
/// and optionally capturing the first unpacked element into `captured_first`.
fn consume_spl_file_info_spread_arg(
    ctx: &mut LoweringContext<'_, '_>,
    inner: &Expr,
    arg_span: Span,
    total_slot: &str,
    captured_first: Option<&str>,
) {
    begin_call_argument_evaluation(ctx);
    let value = lower_expr(ctx, inner);
    let value = pin_evaluated_call_argument(ctx, value, arg_span);
    let mut spread_operands = vec![value.value];
    let spread_intermediates = finish_call_argument_evaluation(ctx, &mut spread_operands);
    let spread_roots = root_user_call_operands(
        ctx,
        &mut spread_operands,
        None,
        &ReturnArgAlias::None,
        &PhpType::Void,
        arg_span,
    );
    let spread_id = spread_operands[0];

    if let PhpType::Array(elem_ty) = ctx.builder.value_php_type(spread_id).codegen_repr() {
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
        let zero = emit_i64_at_span(ctx, 0, arg_span);
        let len_positive = ctx.emit_value(
            Op::ICmp,
            vec![len.value, zero.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Sgt)),
            PhpType::Bool,
            Op::ICmp.default_effects(),
            Some(arg_span),
        );
        if !matches!(*elem_ty, PhpType::Void | PhpType::Never) {
            if let Some(first_slot) = captured_first {
                let current = ctx.load_local(total_slot, Some(arg_span));
                let total_is_zero = ctx.emit_value(
                    Op::ICmp,
                    vec![current.value, zero.value],
                    Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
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
        }
        let current = ctx.load_local(total_slot, Some(arg_span));
        let sum = ctx.emit_value(
            Op::IAdd,
            vec![current.value, len.value],
            None,
            PhpType::Int,
            Op::IAdd.default_effects(),
            Some(arg_span),
        );
        ctx.store_local(total_slot, sum, PhpType::Int, Some(arg_span));
    } else {
        count_non_indexed_spl_file_info_spread(
            ctx,
            spread_id,
            total_slot,
            captured_first,
            arg_span,
        );
    }

    release_owned_call_arg_temporaries_with_roots(
        ctx,
        &spread_operands,
        None,
        &ReturnArgAlias::None,
        None,
        &spread_roots,
        arg_span,
    );
    retire_call_argument_intermediates(ctx, &spread_intermediates);
}

/// Iterates one non-indexed spread source once, validating every key (type, unknown names,
/// duplicate `$filename`, and positional arguments after named arguments) before counting
/// entries and optionally capturing the first argument.
fn count_non_indexed_spl_file_info_spread(
    ctx: &mut LoweringContext<'_, '_>,
    spread_id: ValueId,
    total_slot: &str,
    captured_first: Option<&str>,
    span: Span,
) {
    // PHP resets named-key ordering for each unpack, but filename occupancy spans the call.
    let named_seen_slot = ctx.declare_hidden_temp(PhpType::Bool);
    store_expr_into_temp(
        ctx,
        &named_seen_slot,
        PhpType::Bool,
        &Expr::new(ExprKind::BoolLiteral(false), span),
        span,
    );
    let source = borrow_rooted_value(ctx, spread_id, span);
    super::array_push_spread::validate_unpack_source_value(ctx, source, span);
    let (iterator, iterator_owner, _) = ctx.emit_iter_start(source, false, span);
    let value_slot = ctx.declare_hidden_temp(PhpType::Mixed);
    store_expr_into_temp(
        ctx,
        &value_slot,
        PhpType::Mixed,
        &Expr::new(ExprKind::Null, span),
        span,
    );
    register_owned_call_operand(ctx, ctx.local_slots[&value_slot], span);
    let key_slot = ctx.declare_hidden_temp(PhpType::Mixed);
    store_expr_into_temp(
        ctx,
        &key_slot,
        PhpType::Mixed,
        &Expr::new(ExprKind::Null, span),
        span,
    );
    register_owned_call_operand(ctx, ctx.local_slots[&key_slot], span);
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
    let current_value = ctx.emit_value(
        Op::IterCurrentValue,
        vec![iterator.value],
        None,
        PhpType::Mixed,
        Op::IterCurrentValue.default_effects(),
        Some(span),
    );
    ctx.store_local(&value_slot, current_value, PhpType::Mixed, Some(span));
    let current_key = ctx.emit_value(
        Op::IterCurrentKey,
        vec![iterator.value],
        None,
        PhpType::Mixed,
        Op::IterCurrentKey.default_effects(),
        Some(span),
    );
    ctx.store_local(&key_slot, current_key, PhpType::Mixed, Some(span));

    let named_key = ctx
        .builder
        .create_named_block("spl_file_info.iter.named", Vec::new());
    let positional_key = ctx
        .builder
        .create_named_block("spl_file_info.iter.positional", Vec::new());
    let after_key = ctx
        .builder
        .create_named_block("spl_file_info.iter.after_key", Vec::new());
    let key_val = ctx.load_local(&key_slot, Some(span));
    super::array_push_spread::classify_unpack_key(
        ctx,
        key_val,
        named_key,
        positional_key,
        span,
    );

    ctx.builder.position_at_end(named_key);
    let key_expr = Expr::new(ExprKind::Variable(key_slot.clone()), span);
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
    let filename_match = ctx
        .builder
        .create_named_block("spl_file_info.iter.filename", Vec::new());
    let unknown_name = ctx
        .builder
        .create_named_block("spl_file_info.iter.unknown_name", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: matches_filename.value,
        then_target: filename_match,
        then_args: Vec::new(),
        else_target: unknown_name,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(unknown_name);
    let unknown_msg = super::enum_argument_guards::concat(
        Expr::new(
            ExprKind::StringLiteral("Unknown named parameter $".to_string()),
            span,
        ),
        key_expr,
        span,
    );
    super::enum_argument_guards::throw_message(ctx, "Error", unknown_msg, span);

    ctx.builder.position_at_end(filename_match);
    require_spl_file_info_filename_unbound(ctx, total_slot, span);
    store_expr_into_temp(
        ctx,
        &named_seen_slot,
        PhpType::Bool,
        &Expr::new(ExprKind::BoolLiteral(true), span),
        span,
    );
    branch_to(ctx, after_key);

    ctx.builder.position_at_end(positional_key);
    let named_before = ctx.load_local(&named_seen_slot, Some(span));
    super::array_push_spread::require_positional_before_named(ctx, named_before, span);
    branch_to(ctx, after_key);

    ctx.builder.position_at_end(after_key);
    if let Some(first_slot) = captured_first {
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
        let store_value = ctx
            .builder
            .create_named_block("spl_file_info.iter.store_value", Vec::new());
        let after_capture = ctx
            .builder
            .create_named_block("spl_file_info.iter.after_capture", Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_first.value,
            then_target: store_value,
            then_args: Vec::new(),
            else_target: after_capture,
            else_args: Vec::new(),
        });

        ctx.builder.position_at_end(store_value);
        let captured = ctx.load_local(&value_slot, Some(span));
        store_value_into_temp(ctx, first_slot, PhpType::Mixed, captured, span);
        branch_to(ctx, after_capture);
        ctx.builder.position_at_end(after_capture);
    }

    increment_total_slot(ctx, total_slot, span);
    branch_to(ctx, header);

    ctx.builder.position_at_end(exit);
    retire_owned_call_operand(ctx, ctx.local_slots[&key_slot], span);
    retire_owned_call_operand(ctx, ctx.local_slots[&value_slot], span);
    if let Some(slot) = iterator_owner {
        ctx.retire_iter_start_owner(slot, span);
    }
}

/// Rejects binding `$filename` by name when an earlier positional or named argument already bound it.
fn require_spl_file_info_filename_unbound(
    ctx: &mut LoweringContext<'_, '_>,
    total_slot: &str,
    span: Span,
) {
    let current = ctx.load_local(total_slot, Some(span));
    let zero = emit_i64_at_span(ctx, 0, span);
    let unbound = ctx.emit_value(
        Op::ICmp,
        vec![current.value, zero.value],
        Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
        PhpType::Bool,
        Op::ICmp.default_effects(),
        Some(span),
    );
    super::array_push_spread::require(
        ctx,
        unbound,
        "Error",
        "Named parameter $filename overwrites previous argument",
        true,
        span,
    );
}

/// Increments the running unpacked argument counter slot by one.
fn increment_total_slot(ctx: &mut LoweringContext<'_, '_>, total_slot: &str, span: Span) {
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
