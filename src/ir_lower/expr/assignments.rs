//! Purpose:
//! Assignment-expression, non-local write, and increment/decrement lowering.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Lowers an assignment expression.
pub(super) fn lower_assignment_expr(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    value: &Expr,
    result_target: Option<&Expr>,
    prelude: &[crate::parser::ast::Stmt],
    conditional_value_temp: Option<&str>,
    expr: &Expr,
) -> LoweredValue {
    if !matches!(target.kind, ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. }) {
        return lower_assignment_expr_marked(ctx, target, value, result_target, prelude, conditional_value_temp, expr);
    }
    let previous = ctx.compound_self_read.replace(target.clone());
    let result = lower_assignment_expr_marked(ctx, target, value, result_target, prelude, conditional_value_temp, expr);
    ctx.compound_self_read = previous;
    result
}

/// Lowers an assignment expression once the target's self-read is registered.
fn lower_assignment_expr_marked(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    value: &Expr,
    result_target: Option<&Expr>,
    prelude: &[crate::parser::ast::Stmt],
    conditional_value_temp: Option<&str>,
    expr: &Expr,
) -> LoweredValue {
    if let Some(result) = super::static_dimension_incdec::lower(
        ctx, target, value, result_target, prelude, conditional_value_temp, expr,
        |ctx, prelude| {
            let mut capture = None;
            let result = lower_ordinary_assignment_expr(
                ctx, target, value, result_target, prelude, conditional_value_temp, expr, &mut capture,
            );
            super::ordinary_property_incdec::finish_old_capture(ctx, capture, result, expr.span)
        },
    ) { return result; }
    if let Some(result) = super::instance_dimension_incdec::lower(
        ctx, target, value, result_target, prelude, conditional_value_temp, expr,
    ) { return result; }
    if let Some(result) = native_xml_updates::lower_assignment(
        ctx, target, value, result_target, prelude, conditional_value_temp, expr,
    ) { return result; }
    if let Some(result) = crate::ir_lower::stmt::lower_nested_property_compound_expression(
        ctx, target, value, result_target, prelude, conditional_value_temp, expr.span,
    ) { return result; }
    let mut old_capture = None;
    let result = lower_ordinary_assignment_expr(
        ctx, target, value, result_target, prelude, conditional_value_temp, expr, &mut old_capture,
    );
    super::ordinary_property_incdec::finish_old_capture(ctx, old_capture, result, expr.span)
}

/// Lowers an ordinary write while keeping a boxed scalar snapshot alive through every return.
fn lower_ordinary_assignment_expr(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    value: &Expr,
    result_target: Option<&Expr>,
    prelude: &[Stmt],
    conditional_value_temp: Option<&str>,
    expr: &Expr,
    old_capture: &mut Option<crate::ir::LocalSlotId>,
) -> LoweredValue {
    let incdec = super::ordinary_property_incdec::captured_arithmetic(
        target, value, result_target, prelude, conditional_value_temp,
    );
    let kernel_step = incdec.and_then(|(operation, old)|
        super::ordinary_property_incdec::captured_step_call(operation, old, target));
    let mut value = value;
    let mut prefix_readback = false;
    if let Some(result) = super::append_updates::lower(ctx, value, prelude) {
        return result;
    }
    if let Some(result) = lower_weak_map_incdec_expression(ctx, target, value, result_target, prelude, expr) {
        return result;
    }
    let terminated_prelude_result = (!prelude.is_empty()).then(|| lower_null(ctx, expr));
    let key_already_diagnosed = compound_array_key_diagnosed_in_prelude(target, value, prelude, expr.span);
    // A `++`/`--` of a scalar buffer element takes over after the prelude has stabilized its
    // receiver and key, at the element read; any other container continues below as written.
    let buffer_update = crate::ir_lower::stmt::BufferExpressionUpdate::recognize(
        target, value, result_target, prelude, conditional_value_temp, expr.span,
    );
    let mut compound_receiver = None;
    for (position, stmt) in prelude.iter().enumerate() {
        // A read-modify-write of `$v->p[k]` throws on a null receiver before its element read.
        if conditional_value_temp.is_none() {
            crate::ir_lower::stmt::reject_null_receiver_before_element_read(ctx, target, stmt, expr.span);
        }
        if position + 1 == prelude.len() {
            if let Some((operation, old)) = incdec {
                // A property (named, static or runtime-named) steps a string, a null or a boxed capture through the kernel
                // below; only an int or a float takes this plain `old ± 1` path.
                if (super::ordinary_property_incdec::numeric_operand(ctx, old)
                    || (!matches!(target.kind, ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. })
                        && super::ordinary_property_incdec::scalar_operand(ctx, old)))
                    && (result_target.is_some()
                        || super::ordinary_property_incdec::plain_prefix_readback(ctx, target)) {
                    // An integer-typed property at the end of the integer range throws php's
                    // "past its maximal value" TypeError: the step call carries that check.
                    value = match kernel_step.as_ref() {
                        Some(step) if super::ordinary_property_incdec::overflow_is_rejected(ctx, target, operation) => step,
                        _ => operation,
                    };
                    prefix_readback = result_target.is_none();
                    continue;
                }
            }
        }
        if let Some(update) = buffer_update.as_ref() {
            if compound_receiver.is_none() && update.read_position() == position {
                crate::ir_lower::stmt::guard_property_expression_update(ctx, update, expr.span);
            }
        }
        if let Some(receiver) = guard_static_compound_property_read(ctx, target, value, stmt, expr.span) {
            compound_receiver = Some(receiver);
            continue;
        }
        if let Some((_, old)) = incdec {
            if let Some(slot) = super::ordinary_property_incdec::lower_old_capture(
                ctx, target, stmt, old, expr.span,
            ) {
                *old_capture = Some(slot);
                continue;
            }
        }
        if conditional_value_temp.is_none() && lower_property_write_prelude(ctx, target, stmt, expr.span) {
            continue;
        }
        if let Some(update) = buffer_update.as_ref() {
            if compound_receiver.is_none() && update.read_position() == position {
                if let Some(result) = crate::ir_lower::stmt::lower_buffer_expression_update(
                    ctx, update, expr.span,
                ) {
                    return result;
                }
            }
        }
        // The captured step of a property `++`/`--` runs php's kernel when `old` may hold a string,
        // a null or anything boxed; an int or a float took the plain `old ± 1` fast path above.
        if let (Some((operation, old)), StmtKind::Assign { name, .. }) = (incdec, &stmt.kind) {
            let is_property = matches!(target.kind, ExprKind::PropertyAccess { .. } | ExprKind::StaticPropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. });
            let applies = position + 1 == prelude.len() && is_property
                && super::ordinary_property_incdec::kernel_step_applies(ctx, old);
            // The kernel result feeds the write directly, like the numeric `old ± 1` above, when
            // the write evaluates its value once: the result is the old capture, a re-read of
            // the target, or a re-read of ordinary storage.
            // An opaque or object-holding capture keeps its owner capture (`new`), as before.
            let direct = (result_target.is_some() || super::ordinary_property_incdec::plain_prefix_readback(ctx, target))
                && super::ordinary_property_incdec::scalar_operand(ctx, old);
            if let (true, true, Some(step)) = (applies, direct, kernel_step.as_ref()) {
                value = step;
                prefix_readback = result_target.is_none();
                continue;
            }
            if applies && super::ordinary_property_incdec::lower_kernel_step(ctx, operation, old, name, expr) {
                // A prefix result re-reads ordinary storage after weak property coercion (a
                // `string` property stepped to `6` reads back `"6"`), as the fast path does.
                prefix_readback = result_target.is_none()
                    && super::ordinary_property_incdec::plain_prefix_readback(ctx, target);
                continue;
            }
        }
        let checked = super::ordinary_property_incdec::overflow_checked_new_stmt(ctx, target, stmt);
        crate::ir_lower::stmt::lower_stmt(ctx, checked.as_ref().unwrap_or(stmt));
        if ctx.builder.insertion_block_is_terminated() {
            return terminated_prelude_result
                .expect("non-empty assignment prelude has an unreachable result placeholder");
        }
    }
    if let (
        ExprKind::Variable(target_name),
        ExprKind::Variable(value_name),
        [Stmt {
            kind: StmtKind::RefAssign {
                target: ref_target,
                ..
            },
            ..
        }],
    ) = (&target.kind, &value.kind, prelude)
    {
        if target_name == value_name && target_name == ref_target {
            return ctx.load_local(target_name, Some(expr.span));
        }
    }
    // `$object->$name = &$value` (the parser's desugar) is a statement: its marker value is only
    // ever lowered by the property write itself.
    if let (ExprKind::DynamicPropertyAccess { object, property }, ExprKind::ArrayReference(_)) =
        (&target.kind, &value.kind)
    {
        lower_dynamic_property_assign(ctx, object, property, value, expr.span);
        return lower_null(ctx, expr);
    }
    let target = compound_receiver.as_ref().map(|receiver| &receiver.target).unwrap_or(target);
    let result_target = result_target.or_else(|| prefix_readback.then_some(target));
    if let Some(temp_name) = conditional_value_temp {
        if let Some(result) = lower_conditional_non_local_null_coalesce_assignment(
            ctx,
            Some(temp_name),
            target,
            value,
            result_target,
            expr,
        ) {
            return result;
        }
    }
    let assigned_name = match &target.kind {
        ExprKind::Variable(name) => Some(name.as_str()),
        _ => None,
    };
    // A declared scalar local binds a literal the parameter rule decides as that literal.
    let bound_literal = assigned_name
        .and_then(|name| ctx.declared_scalar_store(name, value.span))
        .and_then(|declared| super::declared_scalar_literal(&declared, value));
    let value = bound_literal.as_ref().unwrap_or(value);
    if let Some(name) = assigned_name {
        crate::ir_lower::entry_locals::prepare_process_local_for_write(ctx, name);
        if is_compound_assignment_self_read(value, name, expr.span) && !ctx.has_local_slot(name) {
            let null_value = ctx.builder.emit_const_null();
            let null_lowered = LoweredValue { value: null_value, ir_type: IrType::I64 };
            ctx.store_local(name, null_lowered, PhpType::Void, Some(expr.span));
            ctx.mark_local_initialized(name);
        }
    }
    if assigned_name.is_none() {
        // A function-scope `$GLOBALS['name'] = ...` is an assignment expression, not the
        // statement form `lower_array_assign` owns. Route the literal key to program storage
        // directly and read the stored value back as the expression result.
        if !ctx.in_main {
            if let ExprKind::ArrayAccess { array, index } = &target.kind {
                if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
                    if let ExprKind::StringLiteral(name) = &index.kind {
                        if ctx.global_write_names.contains(name) {
                            let lowered = lower_expr(ctx, value);
                            ctx.store_program_global(name, lowered, Some(expr.span));
                            return ctx.load_program_global(name, expr.span);
                        }
                    }
                }
            }
        }
        // PHP's `($s[$i] = $v)` on a string evaluates to the byte it stored (or `null`), not to
        // `$v`, so the string write produces its own result. The checker refuses the compound
        // and increment forms, so only a plain `=` reaches here.
        if let Some(result) = lower_string_offset_assignment_expr(
            ctx, target, value, result_target, prelude, expr.span, key_already_diagnosed,
        ) {
            return result;
        }
        if let Some(result_target) = result_target {
            let rhs_owner = if compound_receiver.is_none() {
                super::assignment_rhs_capture::publish_assignment_rhs(
                    ctx, target, value, result_target, prelude, expr.span,
                )
            } else { None };
            // The non-local write evaluates the value itself. Lowering it beforehand leaves
            // an unused read (or repeats a side effect) before the target is written.
            lower_non_local_assignment_write_with_diagnosed_key(
                ctx, target, value, expr.span, key_already_diagnosed,
            );
            let result = lower_expr(ctx, result_target);
            finish_static_compound_receiver(ctx, compound_receiver, expr.span);
            return super::assignment_rhs_capture::finish_assignment_rhs(
                ctx, rhs_owner, result, expr.span,
            );
        }
    }
    let static_callable = assigned_name.and_then(|_| static_callable_binding_for_expr(ctx, value));
    let reflected_class = assigned_name.and_then(|_| reflection_class_binding_for_expr(ctx, value));
    let reflected_function =
        assigned_name.and_then(|_| reflection_function_binding_for_expr(ctx, value));
    let reflected_property =
        assigned_name.and_then(|_| reflection_property_binding_for_expr(ctx, value));
    let reflected_method =
        assigned_name.and_then(|_| reflection_method_binding_for_expr(ctx, value));
    let reflected_args = assigned_name.and_then(|_| reflection_arg_array_binding_for_expr(value));
    let fiber_start_sig =
        assigned_name.and_then(|_| crate::ir_lower::fibers::start_sig_for_expr(ctx, value));
    let callable_array = assigned_name
        .and_then(|_| lower_callable_array_for_assignment(ctx, value, static_callable.as_ref()));
    let lowered = assigned_name
        .and_then(|_| callable_array.as_ref().map(|assignment| assignment.value))
        .or_else(|| assigned_name.and_then(|name| lower_closure_for_assignment(ctx, name, value)))
        .unwrap_or_else(|| lower_expr(ctx, value));
    if ctx.builder.insertion_block_is_terminated() {
        return lowered;
    }
    let mut result = lowered;
    if let ExprKind::Variable(name) = &target.kind {
        let lowered = if ctx.integer_local_declarations.contains(name) {
            crate::ir_lower::expr::narrow_checked_integer_for_int_local(ctx, name, lowered, expr.span)
        } else {
            lowered
        };
        let declared_scalar = ctx.declared_scalar_store(name, value.span);
        let lowered = match &declared_scalar {
            Some(declared) => super::bind_declared_scalar_local(
                ctx, name, declared, value.span, lowered, expr.span,
            ),
            None => lowered,
        };
        let lowered = crate::ir_lower::ownership::copy_assignment_value(ctx, lowered, Some(expr.span));
        // For static locals and ref-bound locals, keep the declared type to
        // avoid widening Int→Mixed. The codegen narrows Mixed→Int when the slot
        // is Int-typed. Without this, ref cells would hold Mixed boxes instead
        // of raw ints, breaking the ref cell ownership model.
        let value_php_type = ctx.builder.value_php_type(lowered.value);
        let is_static = matches!(
            ctx.local_kinds.get(name).copied(),
            Some(crate::ir::LocalKind::StaticLocal)
        );
        let is_ref_bound = ctx.is_ref_bound_local(name);
        let existing_type = ctx.local_types.get(name).cloned();
        let php_type = if let Some(declared) = declared_scalar {
            declared
        } else if let Some(storage) = crate::ir_lower::stmt::union_local_storage_type(ctx, name, value, &value_php_type) {
            storage
        } else if is_static || is_ref_bound {
            existing_type.unwrap_or(value_php_type)
        } else {
            value_php_type
        };
        // `($p = null)` into a pointer-word local stores address 0, as the statement form does.
        let (lowered, php_type) =
            crate::ir_lower::stmt::retype_value_for_pointer_local(ctx, name, lowered, expr.span)
                .unwrap_or((lowered, php_type));
        // The expression form of the boxed store site `lower_assign` honours: a regex output the
        // checker made `mixed` here (`($m = [7])` in a loop condition).
        let (lowered, php_type) = if ctx.is_recorded_mixed_storage_site(expr.span, name) {
            let boxed = crate::ir_lower::stmt::box_value_for_mixed_store_site(ctx, name, lowered, expr.span);
            (boxed, PhpType::Mixed)
        } else {
            (lowered, php_type)
        };
        ctx.store_local(name, lowered, php_type, Some(expr.span));
        result = ctx.load_local(name, Some(expr.span));
        let static_callable = callable_array
            .map(|assignment| assignment.target)
            .or(static_callable);
        if let Some(target) = static_callable {
            ctx.bind_static_callable_local(name, target);
        }
        if let Some(reflected_class) = reflected_class {
            ctx.bind_reflection_class_local(name, reflected_class);
        }
        if let Some(reflected_function) = reflected_function {
            ctx.bind_reflection_function_local(name, reflected_function);
        }
        if let Some((reflected_class, reflected_property)) = reflected_property {
            ctx.bind_reflection_property_local(name, reflected_class, reflected_property);
        }
        if let Some((reflected_class, reflected_method)) = reflected_method {
            ctx.bind_reflection_method_local(name, reflected_class, reflected_method);
        }
        if let Some(reflected_args) = reflected_args {
            ctx.bind_reflection_arg_array_local(name, reflected_args);
        }
        if let Some(sig) = fiber_start_sig {
            ctx.bind_fiber_start_sig(name, sig);
        }
    } else {
        lower_non_local_assignment_write_with_diagnosed_key(ctx, target, value, expr.span, key_already_diagnosed);
    }
    if ctx.builder.insertion_block_is_terminated() {
        return result;
    }
    if let Some(result_target) = result_target {
        let result = lower_expr(ctx, result_target);
        finish_static_compound_receiver(ctx, compound_receiver, expr.span);
        return result;
    }
    finish_static_compound_receiver(ctx, compound_receiver, expr.span);
    result
}

/// Lowers a non-local `??=` assignment expression with lazy RHS evaluation.
pub(in crate::ir_lower) fn lower_conditional_non_local_null_coalesce_assignment(
    ctx: &mut LoweringContext<'_, '_>,
    temp_name: Option<&str>,
    target: &Expr,
    value: &Expr,
    _result_target: Option<&Expr>,
    expr: &Expr,
) -> Option<LoweredValue> {
    let ExprKind::NullCoalesce {
        value: current,
        default,
    } = &value.kind
    else {
        return None;
    };
    // `??=` reads its target the way `??` does — the whole point of the operator is that the
    // target is allowed to be absent — so this must go through the suppressing read rather than
    // a plain one. `$a[$k] ??= 5` on an absent key warned `Undefined array key`, which reference
    // PHP does not, and `$o->p ??= 5` on an uninitialized typed property would fatal.
    let current = lower_null_coalesce_value(ctx, current);
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![current.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(expr.span),
    );
    let result_type = non_local_null_coalesce_result_type(ctx, target, current.value, default);
    // The result must remain live independently of the target write. In particular, boxing a
    // refcounted result for a gradual property consumes its source reference, so a one-shot owned
    // temp would leave the later assignment-expression result dangling. An ordinary retaining
    // local gives the target store and the expression result distinct references.
    let temp_name = temp_name
        .map(str::to_owned)
        .unwrap_or_else(|| ctx.declare_synthetic_php_local(result_type.clone()));
    ctx.declare_local_with_kind(
        &temp_name,
        result_type.clone(),
        crate::ir::LocalKind::PhpLocal,
    );
    let assign_block = ctx.builder.create_named_block("coalesce_assign.default", Vec::new());
    let keep_block = ctx.builder.create_named_block("coalesce_assign.value", Vec::new());
    let merge = ctx.builder.create_named_block("coalesce_assign.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: assign_block,
        then_args: Vec::new(),
        else_target: keep_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(assign_block);
    // NO release of `current` here, deliberately. Upstream released it on this path, paired with
    // its own one-shot `take_owned_temp` result storage: under that design the pre-branch read
    // owned a reference this path discards, and dropping the release leaked a block per
    // execution. This branch replaced that storage with an ordinary retaining local (see the
    // comment above `temp_name`), and under THAT design the read is not an owned temporary —
    // adding the release over-releases it. Measured, not reasoned: with the release in place
    // `return $box->name ??= 'fallback';` on a `?Box` receiver returned eight poison bytes
    // (`codegen::objects::property_access::mutations::test_null_coalesce_assignment_on_nullable_object_receiver`),
    // and removing it makes that test pass with the `runtime_gc` coalesce heap tests still clean.
    //
    // The exception is a read that IS an owned temporary (the boxed null a quiet element-property
    // probe hands back, `$rows[$k]->p ??= 1`): nothing else owns it, so this path frees it.
    if ctx.value_is_owning_temporary(current) {
        crate::ir_lower::ownership::release_if_owned(ctx, current, Some(expr.span));
    }
    super::lazy_branches::store_branch_expr_into_temp(
        ctx,
        &temp_name,
        result_type.clone(),
        default,
        expr.span,
    );
    // A `throw` default of a buffer target (`$o->buf ??= throw ...`) ends the branch inside
    // `store_expr_into_temp`: nothing is left to write, and nothing may be emitted after it.
    if !ctx.builder.insertion_block_is_terminated() {
        let temp_value = Expr::new(ExprKind::Variable(temp_name.clone()), expr.span);
        // The write BORROWS the temporary: `array_set` takes its own reference by retaining, and
        // the slot keeps hers for the merge below to hand to the consumer. One store, one owned
        // load — the merge's — per execution.
        //
        // Narrowing this to element writes only was tried and MEASURED not to matter: the poison
        // bytes the nullable-receiver test saw came from the release above, not from this scope.
        // The insert converts a float key again: PHP's probe and its insert are separate
        // accesses, and each reports the deprecation.
        ctx.with_borrowed_write_operand(|ctx| {
            lower_non_local_assignment_write(ctx, target, &temp_value, expr.span);
        });
    }
    branch_to(ctx, merge);

    ctx.builder.position_at_end(keep_block);
    store_value_into_temp(ctx, &temp_name, result_type, current, expr.span);
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    Some(ctx.load_local(&temp_name, Some(expr.span)))
}

/// Chooses storage for a non-local `??=` expression while preserving a concrete property ABI.
///
/// An uninitialized typed property first materializes as boxed null so its lazy read can avoid a
/// typed-property error. When the assignment target itself has concrete object storage, keeping
/// the merge in that storage lets both branches cross the same property and fluent-call boundary
/// without reinterpreting a Mixed cell as an object pointer.
fn non_local_null_coalesce_result_type(
    ctx: &LoweringContext<'_, '_>,
    target: &Expr,
    current: crate::ir::ValueId,
    default: &Expr,
) -> PhpType {
    let merged = null_coalesce_result_type(ctx, current, default);
    let ExprKind::PropertyAccess { object, property } = &target.kind else {
        return merged;
    };
    let Some(property_type) = property_access_expr_type_for_ir(ctx, object, property) else {
        return merged;
    };
    let property_type = property_type.codegen_repr();
    if matches!(property_type, PhpType::Object(_)) {
        property_type
    } else {
        merged
    }
}

/// Lowers a statement-level `$place[$key] ??= $default` the way PHP executes it.
///
/// PHP probes the element once and inserts `$default` only when that probe produced null: a
/// present element is never written back, and an inserted float key is converted twice, once
/// by the probe and once by the insert, each reporting its deprecation. A statement has no
/// result, so the probed value is dead as soon as the null test has consumed it.
pub(crate) fn lower_null_coalesce_update_stmt(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    default: &Expr,
    span: Span,
) {
    lower_null_coalesce_update_stmt_to(ctx, target, target, default, span);
}

/// Reuses dimensions captured during a coalescing probe for its lazy insertion.
pub(crate) fn lower_null_coalesce_update_stmt_to(
    ctx: &mut LoweringContext<'_, '_>, target: &Expr, write_target: &Expr,
    default: &Expr, span: Span,
) {
    let current = lower_null_coalesce_value(ctx, target);
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![current.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(span),
    );
    crate::ir_lower::ownership::release_if_owned(ctx, current, Some(span));
    let split_initialized = ctx.initialized_slots_snapshot();
    let insert_block = ctx.builder.create_named_block("coalesce_assign.default", Vec::new());
    let merge = ctx.builder.create_named_block("coalesce_assign.merge", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: insert_block,
        then_args: Vec::new(),
        else_target: merge,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(insert_block);
    lower_non_local_assignment_write(ctx, write_target, default, span);
    let insert_reachable = !ctx.builder.insertion_block_is_terminated();
    let insert_initialized = ctx.initialized_slots_snapshot();
    branch_to(ctx, merge);

    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(
        &split_initialized,
        insert_initialized,
        insert_reachable,
        split_initialized.clone(),
        true,
    ));
    // The probe answers non-null only when a local receiver already holds its array, and the
    // insert stores into it, so that local is initialized on both paths. Without this fact the
    // next store into it would skip releasing the array it replaces.
    if let ExprKind::ArrayAccess { array, .. } = &target.kind {
        if let ExprKind::Variable(name) = &array.kind {
            ctx.mark_local_initialized(name);
        }
    }
}

/// Emits the write side of an assignment expression whose target is not a local variable.
pub(super) fn lower_non_local_assignment_write(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    value: &Expr,
    span: Span,
) {
    lower_non_local_assignment_write_with_diagnosed_key(ctx, target, value, span, false);
}

/// Writes an assignment target whose key may already have been diagnosed by its read half.
///
/// An element write creates its root variable, so a root with a run-time definedness flag is
/// defined once the write has run.
pub(super) fn lower_non_local_assignment_write_with_diagnosed_key(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    value: &Expr,
    span: Span,
    key_already_diagnosed: bool,
) {
    write_non_local_assignment_target(ctx, target, value, span, key_already_diagnosed);
    if let Some(root) = crate::ir_lower::local_definedness::element_write_root(target) {
        crate::ir_lower::local_definedness::define_element_write_root(ctx, root);
    }
}

/// Emits the write of `lower_non_local_assignment_write_with_diagnosed_key`.
fn write_non_local_assignment_target(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    value: &Expr,
    span: Span,
    key_already_diagnosed: bool,
) {
    if let ExprKind::DynamicPropertyAccess { object, property } = &target.kind {
        lower_dynamic_property_assign(ctx, object, property, value, span);
        return;
    }
    if key_already_diagnosed {
        if let ExprKind::ArrayAccess { array, index } = &target.kind {
            match &array.kind {
                ExprKind::Variable(name) => {
                    crate::ir_lower::stmt::lower_array_assign_with_diagnosed_key(
                        ctx, name, index, value, span, true,
                    );
                    return;
                }
                ExprKind::PropertyAccess { object, property } => {
                    crate::ir_lower::stmt::lower_property_array_assign_with_diagnosed_key(
                        ctx, object, property, index, value, span, true,
                    );
                    return;
                }
                ExprKind::StaticPropertyAccess { receiver, property } => {
                    crate::ir_lower::stmt::lower_static_property_array_assign_with_diagnosed_key(
                        ctx, receiver, property, index, value, span, true,
                    );
                    return;
                }
                ExprKind::DynamicPropertyAccess { .. } | ExprKind::ArrayAccess { .. } => {
                    crate::ir_lower::stmt::lower_nested_array_assign_after_read(
                        ctx, target, value, span,
                    );
                    return;
                }
                _ => {}
            }
        }
    }
    let Some(kind) = non_local_assignment_stmt_kind(target, value) else {
        lower_expr(ctx, value);
        return;
    };
    crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(kind, span));
}

/// Finds a compound array read bound to the value temp before its write half runs.
///
/// Local, property and static-property array chains reuse every captured read dimension.
fn compound_array_key_diagnosed_in_prelude(
    target: &Expr,
    value: &Expr,
    prelude: &[Stmt],
    span: Span,
) -> bool {
    let ExprKind::ArrayAccess { array, .. } = &target.kind else {
        return false;
    };
    let mut root = array.as_ref();
    while let ExprKind::ArrayAccess { array, .. } = &root.kind {
        root = array;
    }
    if !matches!(
        &root.kind,
        ExprKind::Variable(_)
            | ExprKind::PropertyAccess { .. }
            | ExprKind::DynamicPropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. }
    ) {
        return false;
    }
    let ExprKind::Variable(value_name) = &value.kind else {
        return false;
    };
    if prelude.iter().any(|stmt| {
        if let StmtKind::Assign { name, value: read_value } = &stmt.kind {
            name == value_name
                && crate::ir_lower::stmt::desugared_element_update(read_value, span, |read| {
                    read == target
                })
                .is_some()
        } else {
            false
        }
    }) {
        return true;
    }
    // Increment and decrement first capture the old dimension, then calculate a new value.
    prelude.iter().any(|stmt| {
        let StmtKind::Assign { name: old_name, value: read_value } = &stmt.kind else {
            return false;
        };
        if read_value != target {
            return false;
        }
        if old_name == value_name && prelude.iter().any(|next| {
            matches!(&next.kind, StmtKind::Assign { value, .. }
                if matches!(&value.kind,
                    ExprKind::PreIncrement(name) | ExprKind::PostIncrement(name)
                        | ExprKind::PreDecrement(name) | ExprKind::PostDecrement(name)
                        if name == old_name))
        }) {
            return true;
        }
        prelude.iter().any(|next| {
            matches!(
                &next.kind,
                StmtKind::Assign {
                    name,
                    value: Expr {
                        kind: ExprKind::BinaryOp { left, .. },
                        ..
                    }
                } if name == value_name
                    && matches!(&left.kind, ExprKind::Variable(read_name) if read_name == old_name)
            )
        })
    })
}

/// Builds the statement form that already owns lowering for non-local writes.
pub(super) fn non_local_assignment_stmt_kind(target: &Expr, value: &Expr) -> Option<StmtKind> {
    match &target.kind {
        ExprKind::ArrayAccess { array, index } => match &array.kind {
            ExprKind::Variable(array) => Some(StmtKind::ArrayAssign {
                array: array.clone(),
                index: (**index).clone(),
                value: value.clone(),
            }),
            ExprKind::PropertyAccess { object, property } => Some(StmtKind::PropertyArrayAssign {
                object: object.clone(),
                property: property.clone(),
                index: (**index).clone(),
                value: value.clone(),
            }),
            ExprKind::StaticPropertyAccess { receiver, property } => {
                Some(StmtKind::StaticPropertyArrayAssign {
                    receiver: receiver.clone(),
                    property: property.clone(),
                    index: (**index).clone(),
                    value: value.clone(),
                })
            }
            _ => Some(StmtKind::NestedArrayAssign {
                target: target.clone(),
                value: value.clone(),
            }),
        },
        ExprKind::PropertyAccess { object, property } => Some(StmtKind::PropertyAssign {
            object: object.clone(),
            property: property.clone(),
            value: value.clone(),
        }),
        ExprKind::StaticPropertyAccess { receiver, property } => {
            Some(StmtKind::StaticPropertyAssign {
                receiver: receiver.clone(),
                property: property.clone(),
                value: value.clone(),
            })
        }
        _ => None,
    }
}

/// Lowers a runtime-name property write (`$object->{$property} = $value`).
pub(crate) fn lower_dynamic_property_assign(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &Expr,
    value: &Expr,
    span: Span,
) {
    if native_xml_updates::lower_plain_dynamic(ctx, object, property, value, span) { return; }
    lower_dynamic_property_assign_prepared(ctx, object, property, value, span);
}

/// Emits a dynamic property assignment after any source-order receiver staging.
pub(super) fn lower_dynamic_property_assign_prepared(
    ctx: &mut LoweringContext<'_, '_>, object: &Expr, property: &Expr, value: &Expr, span: Span,
) {
    lower_dynamic_property_assign_with(ctx, object, property, value, span, false);
}

/// Lowers `$object->property = $value` whose property only a class EXTENDING the receiver's static
/// class declares: the receiver is boxed so the store resolves the name against the run-time class.
pub(crate) fn lower_descendant_property_assign(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &Expr,
    value: &Expr,
    span: Span,
) {
    lower_dynamic_property_assign_with(ctx, object, property, value, span, true);
}

/// The shared body of [`lower_dynamic_property_assign`] and [`lower_descendant_property_assign`].
fn lower_dynamic_property_assign_with(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &Expr,
    value: &Expr,
    span: Span,
    box_receiver: bool,
) {
    let (receiver, property, value) = if is_static_property_write_chain(object)
        || defer_native_property_write_receiver(ctx, object) {
        let property = lower_expr(ctx, property);
        let property = property_access::coerce_runtime_property_name(ctx, property, span);
        let property = crate::ir_lower::ownership::persist_string_byte_view(ctx, property, Some(span));
        let property = lease_provisional_property_name(ctx, property, span);
        let property_pins = pin_in_flight_owners(ctx, &[property.value], span);
        // The traversal must not pin this same lease again at a nullable hop. Its
        // borrowed guard view remains protected by the earlier name record below it.
        let guarded_property = ctx.emit_value(Op::Borrow, vec![property.value], None, PhpType::Str,
            Op::Borrow.default_effects(), Some(span));
        ctx.builder.set_value_ownership(guarded_property.value, Ownership::Borrowed);
        // `$object->$name = &$value` stores the marker over `$value`'s reference cell, as an
        // array element does; any other value lowers exactly as `lower_expr` would.
        let value = assoc_array_literals::lower_array_reference_or_value(ctx, value);
        let value = ctx.borrow_write_operand_if_needed(value, span);
        let mut receiver = lower_static_property_write_chain_with_operands(
            ctx, object, &[guarded_property.value, value.value], span);
        receiver.finish_operand_window(ctx, property_pins, span);
        (receiver, property, value)
    } else {
        let object = crate::ir_lower::expr::lower_property_write_receiver(ctx, object);
        let object = refine_member_receiver_at_span(ctx, object, span);
        // A property only a class EXTENDING the receiver's static class declares is stored
        // through the boxed receiver, so the store resolves the name against the run-time class;
        // a bare `object`, an interface or an uncompiled class needs the same box.
        let object = if box_receiver {
            ctx.box_value_as_mixed(object, PhpType::Mixed, Some(span))
        } else {
            property_access::box_generic_object_for_dynamic_property(ctx, object, span)
        };
        let receiver = crate::ir_lower::stmt::property_write_receiver::PropertyWriteReceiver::new(ctx, object, span);
        let property = lower_expr(ctx, property);
        let property = property_access::coerce_runtime_property_name(ctx, property, span);
        let property = crate::ir_lower::ownership::persist_string_byte_view(ctx, property, Some(span));
        let property = if name_survives_leaf_value(ctx, property, value) {
            property
        } else {
            lease_provisional_property_name(ctx, property, span)
        };
        let property_pins = pin_in_flight_owners(ctx, &[property.value], span);
        let value = assoc_array_literals::lower_array_reference_or_value(ctx, value);
        unpin_in_flight_owners(ctx, property_pins, span);
        (receiver, property, ctx.borrow_write_operand_if_needed(value, span))
    };
    lower_dynamic_property_assign_with_values(ctx, receiver, property, value, span);
}

/// Whether a runtime property name read from a plain string local stays valid while the write runs.
///
/// The name is leased (copied) before the right-hand side so that a side effect of that expression
/// cannot free it. A right-hand side that is a variable or a literal has no side effect, and without
/// `eval` or other run-time code no other code can reassign the local, so the loaded string is
/// alive until the store: the copy and its owner records are pure cost (two heap allocations per
/// write on the Symfony hot path).
fn name_survives_leaf_value(ctx: &LoweringContext<'_, '_>, name: LoweredValue, value: &Expr) -> bool {
    matches!(
        value.kind,
        ExprKind::Variable(_)
            | ExprKind::StringLiteral(_)
            | ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_)
            | ExprKind::BoolLiteral(_)
            | ExprKind::Null
    ) && string_local_stays_put(ctx, name)
}

/// Whether `name` is a load of an ordinary string local in a program with no run-time code loading.
fn string_local_stays_put(ctx: &LoweringContext<'_, '_>, name: LoweredValue) -> bool {
    if ctx.program_loads_code_at_run_time() || ctx.has_eval_barrier() || ctx.eval_executed() {
        return false;
    }
    if ctx.builder.value_php_type(name.value).codegen_repr() != PhpType::Str {
        return false;
    }
    let Some(inst) = ctx.builder.value_defining_instruction(name.value) else {
        return false;
    };
    let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
        return false;
    };
    inst.op == Op::LoadLocal
        && ctx.builder.local_kind(slot) == LocalKind::PhpLocal
        && ctx.builder.local_php_type(slot).codegen_repr() == PhpType::Str
}

/// Turns a possibly detached local string read into an independently pinnable name before the RHS.
fn lease_provisional_property_name(
    ctx: &mut LoweringContext<'_, '_>, property: LoweredValue, span: Span,
) -> LoweredValue {
    ctx.with_independent_write_receiver(|ctx| {
        if !matches!(ctx.builder.value_defining_op(property.value), Some(Op::LoadLocal | Op::LoadStaticLocal))
            || !ctx.value_needs_release_after_use(property) { return property; }
        let leased = crate::ir_lower::ownership::acquire_lifetime_pin_if_refcounted(ctx, property, Some(span));
        crate::ir_lower::ownership::release_if_owned(ctx, property, Some(span));
        leased
    })
}

/// Writes a runtime-name property from operands whose name was already coerced once.
pub(super) fn lower_dynamic_property_assign_from_values(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: LoweredValue,
    value: LoweredValue,
    span: Span,
) {
    let object = refine_member_receiver_at_span(ctx, object, span);
    let receiver = crate::ir_lower::stmt::property_write_receiver::PropertyWriteReceiver::new(
        ctx, object, span,
    );
    lower_dynamic_property_assign_with_values(ctx, receiver, property, value, span);
}

/// Completes a dynamic property write without replaying any prepared operand expression.
fn lower_dynamic_property_assign_with_values(
    ctx: &mut LoweringContext<'_, '_>,
    mut receiver: crate::ir_lower::stmt::property_write_receiver::PropertyWriteReceiver,
    property: LoweredValue,
    value: LoweredValue,
    span: Span,
) {
    // A name captured in a hidden temp can come back boxed (a prepared compound update reloads
    // it through a Mixed slot); the store ladders only take a string operand, so cast it once
    // here. An already-string name is returned untouched.
    let property = property_access::coerce_runtime_property_name(ctx, property, span);
    // A later eval can widen the name's local after this read was lowered, making the
    // read detach an owned string. Publish its lifetime before any write guard can throw.
    // Nothing between the name's load and the store can change a plain string local when the value
    // is a leaf (a load or a constant) and no run-time code can run, so the name needs no root.
    let leaf_value = matches!(
        ctx.builder.value_defining_op(value.value),
        Some(Op::LoadLocal | Op::ConstI64 | Op::ConstF64 | Op::ConstStr | Op::ConstNull | Op::ConstBool)
    );
    let (property, property_owner) = if leaf_value && string_local_stays_put(ctx, property) {
        (property, None)
    } else {
        ctx.with_independent_write_receiver(|ctx| root_owned_call_operand(ctx, property, span))
    };
    let property = if property_owner.is_some() {
        let ty = ctx.builder.value_php_type(property.value);
        let borrowed = ctx.emit_value(Op::Borrow, vec![property.value], None, ty,
            Op::Borrow.default_effects(), Some(span));
        ctx.builder.set_value_ownership(borrowed.value, Ownership::Borrowed);
        borrowed
    } else { property };
    receiver.narrow_for_dynamic_assignment(ctx, property, value, span);
    let object = receiver.value;
    // The NAME is only known at run time, so a statically known receiver can still land this
    // value on any slot in its runtime-class subtree. Typed or representation-incompatible
    // slots need the boxed runtime guard. An all-untyped subtree whose refined slots already
    // share this concrete representation must keep that representation, because replacing a
    // refined raw slot with a Mixed cell is not representation-safe.
    let value = if matches!(ctx.builder.value_php_type(value.value).codegen_repr(), PhpType::Mixed)
        || !runtime_name_value_needs_boxing(ctx, object.value, value.value)
    {
        value
    } else {
        ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span))
    };
    // The store CAN THROW now: a name this scope may not write raises php's catchable access
    // `Error`, and a runtime class whose typed slot refuses the value raises a `TypeError`.
    // Leaving all three owned temporaries as plain SSA across it meant a caught refusal skipped
    // every release. Pinning parks them for the window the throwing instruction occupies, so the
    // unwind path retires them through the record and the normal path unpins and retires them
    // exactly once, which is the contract call lowering already applies.
    let pins = crate::ir_lower::expr::pin_in_flight_owners(
        ctx,
        &[property.value, value.value],
        span,
    );
    // Runtime names can select either a consuming Mixed slot or a scalar slot that only reads
    // the box. Lend the store an owned temporary, so both choices leave one owner to retire here.
    let owns_value = ctx.value_is_owning_temporary(value);
    let store_value = if owns_value {
        let borrowed = ctx.emit_value(Op::Borrow, vec![value.value], None,
            ctx.builder.value_php_type(value.value), Op::Borrow.default_effects(), Some(span));
        ctx.builder.set_value_ownership(borrowed.value, Ownership::Borrowed);
        borrowed
    } else { value };
    // A name `unset()` emptied on a class with `__set` goes to `__set`, as for a literal name.
    let unset_guard = crate::ir_lower::stmt::begin_runtime_name_unset_guard(ctx, object, property, store_value, span);
    if !crate::ir_lower::stmt::lower_native_dynamic_property_set(ctx, object, property, store_value, span) {
        ctx.emit_void(
            Op::DynamicPropSet,
            vec![object.value, property.value, store_value.value],
            None,
            Op::DynamicPropSet.default_effects(),
            Some(span),
        );
    }
    if let Some(merge) = unset_guard {
        branch_to(ctx, merge);
        ctx.builder.position_at_end(merge);
    }
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, pins, span);
    if owns_value { crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span)); }
    // The name is a string cast out of a boxed `Mixed` name (`coerce_runtime_property_name`): an
    // owning temporary nobody else retires. A read and an `unset` release it after their
    // instruction; the write leaked the name's string copy on every `$o->{$mixedName} = $v`.
    if let Some(owner) = property_owner {
        retire_owned_call_operand(ctx, owner, span);
    } else if ctx.value_needs_release_after_use(property) {
        crate::ir_lower::ownership::release_if_owned(ctx, property, Some(span));
    }
    receiver.finish(ctx, span);
}

/// Returns whether a runtime-name write needs a boxed value for a reachable fixed slot.
fn runtime_name_value_needs_boxing(
    ctx: &LoweringContext<'_, '_>,
    object: ValueId,
    value: ValueId,
) -> bool {
    let value_ty = ctx.builder.value_php_type(value).codegen_repr();
    let PhpType::Object(class_name) = ctx.builder.value_php_type(object).codegen_repr() else {
        return true;
    };
    let normalized = class_name.trim_start_matches('\\');
    if !ctx.classes.contains_key(normalized) {
        return true;
    }
    ctx.classes.iter().any(|(candidate, class_info)| {
        (candidate == normalized
            || crate::types::class_inherits_from(ctx.classes, candidate, normalized))
            && class_info.properties.iter().enumerate().any(|(index, (property, slot_ty))| {
                class_info.property_slot_is_declared(index, property)
                    || slot_ty.codegen_repr() != value_ty
            })
    })
}

/// Emits PHP's warning for a step that leaves a `null` (decrement) or `bool` local unchanged.
fn emit_no_effect_step_warning(ctx: &mut LoweringContext<'_, '_>, increment: bool, type_name: &str, span: Span) {
    let step = if increment { "Increment" } else { "Decrement" };
    let message = lower_expr(
        ctx,
        &Expr::new(
            ExprKind::StringLiteral(format!(
                "Warning: {step} on type {type_name} has no effect, this will change in the next major version of PHP\n"
            )),
            span,
        ),
    );
    ctx.emit_void(
        Op::RuntimeCall,
        vec![message.value],
        Some(Immediate::RuntimeCall(
            crate::ir::RuntimeCallTarget::WriteDiagnostic,
        )),
        effects_lookup::runtime_effects(),
        Some(span),
    );
}

/// Lowers pre/post increment and decrement expressions.
///
/// Three paths, all of which can retype the local, so all of them store a boxed Mixed:
/// - a `Str` or boxed `Mixed` local goes through [`lower_str_inc_dec`], which applies PHP's
///   string rules (`"az"++` is `"ba"`, `"9"++` is `int(10)`) to a string payload and keeps
///   every other payload on the existing numeric helper;
/// - a `Float` local adds or subtracts exactly `1.0` and stays a float;
/// - an `Int` local uses the checked helper, so PHP's overflow promotion applies
///   (`PHP_INT_MAX + 1` becomes float).
///
/// The post-forms return the value the local held before the store; the pre-forms re-read
/// the local afterwards. A null decrement and any bool step warn and leave the local
/// unchanged. A declared `string` local binds the string step's result back to `string`, and
/// a declared `int` local binds an overflow like an `int` parameter.
pub(super) fn lower_inc_dec(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    increment: bool,
    post: bool,
    expr: &Expr,
) -> LoweredValue {
    lower_inc_dec_discarding(ctx, name, increment, post, expr, false)
}

/// `lower_inc_dec` for an expression statement whose result is dropped: a boxed local is not
/// re-read afterwards (that read authenticated the cell and was released at once).
pub(crate) fn lower_discarded_inc_dec(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    increment: bool,
    expr: &Expr,
) -> LoweredValue {
    lower_inc_dec_discarding(ctx, name, increment, false, expr, true)
}

fn lower_inc_dec_discarding(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    increment: bool,
    post: bool,
    expr: &Expr,
    discard: bool,
) -> LoweredValue {
    crate::ir_lower::entry_locals::prepare_process_local_for_write(ctx, name);
    crate::ir_lower::local_definedness::define_before_increment(ctx, name, expr.span);
    let old = ctx.load_local(name, Some(expr.span));
    let existing_type = ctx.local_type(name);
    let op = if increment { BinOp::Add } else { BinOp::Sub };
    if let Some(plan) = crate::types::object_operators::binary_plan_with_classes(
        &op, &existing_type, &PhpType::Int, ctx.classes,
    ) {
        let return_old = if post {
            crate::ir_lower::ownership::acquire_if_refcounted(ctx, old, Some(expr.span))
        } else { old };
        let one = lower_int_literal(ctx, 1, expr);
        let new = object_operators::lower_object_binary_values(ctx, old, &op, one, expr)
            .or_else(|| object_operators::lower_dynamic_object_binary(ctx, old, &op, one, expr, true,
                |ctx| lower_str_inc_dec(ctx, old, increment, expr)));
        if let Some(new) = new {
            let stored_type = if plan.result_type(&op).is_int_float_union() { PhpType::Mixed } else { existing_type };
            ctx.store_local(name, new, stored_type, Some(expr.span));
            return if post { return_old } else { ctx.load_local(name, Some(expr.span)) };
        }
    }
    if matches!(existing_type.codegen_repr(), PhpType::Bool | PhpType::False) {
        // php leaves a bool unchanged and warns; the local keeps its value in both forms.
        super::ordinary_property_incdec::bool_incdec_warning(ctx, old, increment, expr);
        return old;
    }
    if matches!(existing_type.codegen_repr(), PhpType::Void) {
        if increment {
            let one = lower_int_literal(ctx, 1, expr);
            ctx.store_local(name, one, PhpType::Int, Some(expr.span));
            return if post { old } else { ctx.load_local(name, Some(expr.span)) };
        }
        emit_no_effect_step_warning(ctx, false, "null", expr.span);
        return old;
    }
    // PHP 8 leaves a bool unchanged and warns (php-src `increment_function`).
    if matches!(existing_type.codegen_repr(), PhpType::Bool) {
        emit_no_effect_step_warning(ctx, increment, "bool", expr.span);
        return old;
    }
    // A declared `string` local binds the step's result like a `string` parameter, so it
    // stays a string (`"9"++` stores `"10"`) or, under `strict_types`, refuses an int.
    if matches!(existing_type.codegen_repr(), PhpType::Str)
        && ctx.declared_scalar_store(name, expr.span) == Some(PhpType::Str)
    {
        let new = lower_str_inc_dec(ctx, old, increment, expr);
        let bound = super::bind_declared_scalar_local(ctx, name, &PhpType::Str, expr.span, new, expr.span);
        // The runtime helper built a new value, so the old string is still the slot's.
        let return_old = post.then(|| {
            crate::ir_lower::ownership::acquire_if_refcounted(ctx, old, Some(expr.span))
        });
        ctx.store_local(name, bound, PhpType::Str, Some(expr.span));
        return return_old.unwrap_or_else(|| ctx.load_local(name, Some(expr.span)));
    }
    if matches!(existing_type.codegen_repr(), PhpType::Mixed | PhpType::Str) {
        let return_old = if post {
            crate::ir_lower::ownership::acquire_if_refcounted(ctx, old, Some(expr.span))
        } else {
            old
        };
        let one = lower_int_literal(ctx, 1, expr);
        let op = if increment { BinOp::Add } else { BinOp::Sub };
        let new = object_operators::lower_dynamic_object_binary(ctx, old, &op, one, expr, true,
            |ctx| lower_str_inc_dec(ctx, old, increment, expr))
            .unwrap_or_else(|| lower_str_inc_dec(ctx, old, increment, expr));
        ctx.store_local(name, new, PhpType::Mixed, Some(expr.span));
        if discard {
            return lower_int_literal(ctx, 0, expr);
        }
        return if post {
            return_old
        } else {
            ctx.load_local(name, Some(expr.span))
        };
    }
    if matches!(existing_type.codegen_repr(), PhpType::Float) {
        return lower_float_inc_dec(ctx, name, increment, post, old, expr);
    }
    let one = lower_int_literal(ctx, 1, expr);
    let operand = coerce_to_int(ctx, old, expr);
    // Guards and coalescing can prove an int read while its slot stays nullable.
    // Accepted updates still need checked arithmetic and a boxed result at overflow.
    let nullable_int = matches!(&existing_type, PhpType::Union(members)
        if members.iter().any(|ty| *ty == PhpType::Int)
            && members.iter().all(|ty| matches!(ty, PhpType::Int | PhpType::Void)));
    let checked_int_local = matches!(existing_type.codegen_repr(), PhpType::Int) || nullable_int;
    // An incoming typed reference addresses the caller's tagged cell, which cannot hold a
    // float. Use the existing checked scalar-storage diagnostic instead of writing float bits.
    let fixed_tagged_reference = nullable_int && ctx.is_ref_bound_local(name);
    let iop = match (increment, checked_int_local, fixed_tagged_reference) {
        (true, _, true) => Op::ICheckedAddToInt,
        (false, _, true) => Op::ICheckedSubToInt,
        (true, true, false) => Op::ICheckedAdd,
        (false, true, false) => Op::ICheckedSub,
        (true, false, false) => Op::IAdd,
        (false, false, false) => Op::ISub,
    };
    let boxed_result = checked_int_local && !fixed_tagged_reference;
    let result_php_type = if boxed_result { PhpType::Mixed } else { PhpType::Int };
    let result_ir_type = if boxed_result {
        IrType::Heap(IrHeapKind::Mixed)
    } else {
        IrType::I64
    };
    let new = ctx
        .builder
        .emit_with_effects(
            iop,
            vec![operand.value, one.value],
            None,
            result_ir_type,
            result_php_type.clone(),
            Ownership::for_php_type(&result_php_type),
            iop.default_effects(),
            Some(expr.span),
        )
        .expect("integer inc/dec produces a value");
    let new = LoweredValue { value: new, ir_type: result_ir_type };
    // A declared `int` local binds an overflowed result like an `int` parameter instead of
    // turning its slot into a float.
    let (new, result_php_type) = if boxed_result
        && ctx.declared_scalar_store(name, expr.span) == Some(PhpType::Int)
    {
        let message = format!("Typed local ${name} expects int");
        let strict = crate::source::current_strict_types();
        let narrowed = super::narrow_to_typed_local_int(ctx, new, &message, strict, expr.span);
        (narrowed, PhpType::Int)
    } else {
        (new, result_php_type)
    };
    ctx.store_local(name, new, result_php_type, Some(expr.span));
    if post {
        old
    } else {
        ctx.load_local(name, Some(expr.span))
    }
}
