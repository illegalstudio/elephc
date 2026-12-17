//! Purpose:
//! Break, continue, return, throw exits, and finally cleanup.
//!
//! Called from:
//! - `crate::ir_lower::stmt`.
//!
//! Key details:
//! - Preserves statement ordering, CFG shape, EIR effects, and ownership contracts.

use super::*;

/// Lowers a `break` terminator.
pub(super) fn lower_break(ctx: &mut LoweringContext<'_, '_>, level: usize) {
    let Some((_target_loop_index, frame)) = loop_target(ctx, level) else {
        ctx.builder.terminate(Terminator::Unreachable);
        return;
    };
    terminate_branch(
        ctx,
        frame.break_block,
        loop_cleanup_count_for_branch(level),
    );
}

/// Releases the exceptions a finalizer took that a jump leaves behind, at the point in the exit
/// sequence where reference PHP discards them.
///
/// Leaving a `finally` copy DISCARDS the exception it took, and reference destroys it right
/// there, unwinding strictly innermost first: the loops opened INSIDE the copy, then the
/// discard, then the loops and `finally` blocks around it. MEASURED on PHP 8.5.10 —
/// `finally { foreach (new It() as $v) { return $v; } }` prints `[It][E]`, a `foreach` around the
/// `try` prints `[E][It]`, an enclosing `finally` runs after the discard (`[E][outer]`), and an
/// included file's `finally { return 9; }` destructs before the caller's next statement.
///
/// So an entry is released once every finally frame inside its copy has run (`finally_depth`
/// reached) and only if the jump leaves its copy's loops (`target_loop_depth`, `None` for a
/// `return`); the loops inside its copy are cleaned first and recorded in `exit_cleaned_loops`,
/// so no later cleanup on this path repeats them. Released and cleared, so the frame's cleanup
/// finds nothing left; each released entry is dropped for the REST of this exit path, which the
/// caller restores.
fn release_taken_exceptions(ctx: &mut LoweringContext<'_, '_>, target_loop_depth: Option<usize>) {
    let finally_depth = ctx.finally_stack.len();
    let mut kept = Vec::new();
    let mut released = Vec::new();
    for entry in std::mem::take(&mut ctx.taken_finally_exceptions) {
        let (_, loop_depth, entry_finally_depth) = &entry;
        let leaves = target_loop_depth.is_none_or(|target| target < *loop_depth);
        if leaves && *entry_finally_depth >= finally_depth {
            released.push(entry);
        } else {
            kept.push(entry);
        }
    }
    ctx.taken_finally_exceptions = kept;
    // Innermost first. Entries on the list at once are always nested — an inner take happens
    // only while an outer copy is being lowered — so reverse push order IS nesting order, and
    // the stable sort by loop depth keeps it for ties. Sorting by loop depth alone left two
    // takes with no loop between them in push order, outermost first: `[x][y]` where reference
    // destroys `[y][x]` (MEASURED on PHP 8.5.10).
    released.reverse();
    released.sort_by_key(|(_, loop_depth, _)| std::cmp::Reverse(*loop_depth));
    for (temp, loop_depth, _) in released {
        let open = ctx.loop_stack.len();
        emit_innermost_loop_cleanups(ctx, open.saturating_sub(loop_depth));
        ctx.exit_cleaned_loops.extend(loop_depth..open);
        let discarded = ctx.load_local(&temp, None);
        ctx.emit_void(
            Op::RuntimeCall,
            vec![discarded.value],
            Some(Immediate::RuntimeCall(RuntimeCallTarget::ExceptionDiscard)),
            crate::ir::Effects::all(),
            None,
        );
        ctx.release_owned_hidden_temp(&temp, None);
    }
}

/// Lowers a `continue` terminator.
pub(super) fn lower_continue(ctx: &mut LoweringContext<'_, '_>, level: usize) {
    let Some((_target_loop_index, frame)) = loop_target(ctx, level) else {
        ctx.builder.terminate(Terminator::Unreachable);
        return;
    };
    terminate_branch(
        ctx,
        frame.continue_block,
        loop_cleanup_count_for_branch(level),
    );
}

/// Lowers a return statement using the current function return contract.
pub(super) fn lower_return(ctx: &mut LoweringContext<'_, '_>, value_expr: Option<&Expr>, span: Span) {
    // A by-reference-returning function hands the caller the ref-cell pointer of the
    // returned place (`function &f() { return $obj->prop; }`), so `$x = &f()` aliases
    // it. Metadata retains the place's declared type for caller dereferencing;
    // the reference-return ABI always transports the raw cell in the integer result register.
    if ctx.by_ref_return && ctx.return_type != IrType::Void {
        lower_reference_return(ctx, value_expr, span);
        return;
    }
    if ctx.return_type == IrType::Void {
        if let Some(value_expr) = value_expr {
            lower_expr(ctx, value_expr);
            if ctx.builder.insertion_block_is_terminated() {
                return;
            }
        }
        terminate_return(ctx, None);
        return;
    }
    let value = if let Some(value_expr) = value_expr {
        lower_return_expr(ctx, value_expr)
    } else {
        emit_null_value(ctx, Some(span))
    };
    if ctx.builder.insertion_block_is_terminated() {
        return;
    }
    let borrowed = value;
    let value = coerce_to_return_type(ctx, value, Some(span), value_expr.map(|expr| expr.span));
    let value = acquire_returned_this(ctx, value_expr, borrowed, value, span);
    // `return $this` has already acquired the borrowed receiver above. Other borrowed
    // loads still need the general retain before their frame storage is cleaned up.
    let value = acquire_borrowed_return_value(ctx, value, span);
    let value = persist_scratch_return_string(ctx, value, span);
    terminate_return(ctx, Some(value.value));
}

/// Lowers the value of a by-reference `return`, which must transport a managed cell.
///
/// The reference-return ABI always places a raw cell pointer in the integer result register, so
/// every accepted source has to hand the caller either a MANAGED cell whose ownership transfers
/// with the pointer, or an EXACT bounded active borrow whose consumer copies the pointee before
/// any cleanup can run. Two shapes qualify for the managed transfer: a reference-bound local
/// whose cell this frame can address, and an object property whose slot already holds a promoted
/// cell. An ordinary addressable local is promoted in place first, which preserves its identity
/// (later writes through the variable are seen through the caller's alias).
///
/// The cell the caller receives is dereferenced with the representation of this function's
/// DECLARED result, so an accepted source must also store a payload that can be read that way.
/// A local that is only being promoted here is widened first; a property slot and a
/// by-reference parameter are storage other aliases already share, so a disagreement there is
/// refused (statically) or raised as a catchable `Error` (when the receiver's class is only
/// known at run time), never relabelled.
///
/// Everything else is refused with a compile diagnostic rather than lowered as a value, because
/// a value-shaped return would put a payload word where the caller expects an address. These are
/// SUBSET limits, not PHP semantics: PHP happily returns a reference to an array element or to
/// the result of another reference-returning call, and this compiler simply has no way yet to
/// transfer an owning cell for those places.
///
/// The refusals here are early diagnostics for provenance this frame can see. Provenance it
/// cannot see, such as an alias relayed in through a by-reference parameter, is caught by
/// the owner-zero guard in `codegen::lower_inst::local_stores::lower_acquire_ref_cell`, which
/// raises a catchable `Error` instead of publishing an interior address. Its one exception is
/// an EXACT active `array_walk()` element borrow, whose ULTIMATE consumer is the descriptor
/// invoker (or the walk itself) and copies the pointee before any cleanup runs. A nested relay
/// of that borrow, one by-reference function handing it to the next, stays valid for the same
/// reason: the borrow is still inside the one active walk lifetime that bounds it. What the
/// guard refuses is an owner-zero address with no such bound, which would escape arbitrarily.
fn lower_reference_return(
    ctx: &mut LoweringContext<'_, '_>,
    value_expr: Option<&Expr>,
    span: Span,
) {
    // Sibling regions cannot execute this return's promotion. A handler can observe it after
    // a throwing finally, so keep that separate recovery case out of this raw-only restoration.
    let sibling_type = match value_expr.map(|expr| &expr.kind) {
        Some(ExprKind::Variable(name)) if ctx.finally_stack.is_empty()
            && !ctx.is_ref_bound_local(name) && needs_concrete_reference_staging(ctx) =>
                Some((name.clone(), ctx.local_type(name))),
        _ => None,
    };
    match value_expr.map(|expr| &expr.kind) {
        Some(ExprKind::Variable(name)) => {
            if ctx.is_borrowed_element_ref_local(name) {
                refuse_reference_return(
                    ctx,
                    span,
                    "Unsupported by-reference return: this compiler cannot transfer an alias \
                     of an array element out of its frame, because that address lies inside the \
                     array's payload and owns no reference cell of its own. PHP supports the \
                     return; this lowering has no cell to hand the caller",
                );
                return;
            }
            if !ctx.is_ref_bound_local(name) {
                if protected_reference_coercion_is_unsupported(ctx, name) {
                    refuse_reference_return(ctx, span,
                        "Unsupported by-reference return: coercing this local to a different \
                         payload representation inside try/finally requires handler recovery");
                    return;
                }
                if !ctx.local_is_promotable_to_ref_cell(name) {
                    refuse_reference_return(
                        ctx,
                        span,
                        "Unsupported by-reference return: this compiler can transfer only a \
                         local it can promote to a managed reference cell in place, which a \
                         global, a static local, an extern global and an eval-scope name are \
                         not",
                    );
                    return;
                }
                promote_local_to_reference_return_payload(ctx, name, span);
            }
            if !reference_return_payload_matches(ctx, name) {
                refuse_reference_return(
                    ctx,
                    span,
                    "Unsupported by-reference return: this variable's reference cell stores a \
                     different payload representation than the declared by-reference result, so \
                     the caller would read the aliased storage with the wrong shape",
                );
                return;
            }
            let value = ctx.load_local(name, Some(span));
            if ctx.builder.value_defining_op(value.value) != Some(Op::LoadRefCell) {
                refuse_reference_return(
                    ctx,
                    span,
                    "Unsupported by-reference return: this variable is not backed by a managed \
                     reference cell on every path reaching the return",
                );
                return;
            }
            crate::ir_lower::object_boundaries::guard_return(ctx, value, Some(span));
            super::return_coercions::guard_declared_callable_return_value(ctx, value, span);
            acquire_and_return_reference_cell(ctx, value, span);
        }
        Some(ExprKind::PropertyAccess { object, property }) => {
            let statically_incompatible = !property_reference_return_payload_matches(ctx, object, property);
            let property_expr = Expr::new(ExprKind::PropertyAccess {
                object: object.clone(),
                property: property.clone(),
            }, span);
            let object = lower_expr(ctx, object);
            // php-src reads a CData field in write context as a storage-sharing view. A
            // by-reference return therefore hands the caller a view whose `FFI::addr()`
            // addresses the C field itself, which is what `addr_in_lval.phpt` writes through.
            let object_ty = ctx.builder.value_php_type(object.value).codegen_repr();
            if matches!(
                &object_ty,
                PhpType::Object(name) if name.trim_start_matches('\\').eq_ignore_ascii_case("FFI\\CData")
            ) {
                lower_ffi_cdata_reference_return(ctx, object, property, span);
                return;
            }
            // An untyped constructor parameter or property stays `Mixed`, but the runtime
            // receiver may still be CData. Probe before the generic ref-cell lookup so the
            // field view path is chosen for CData and ordinary objects keep their slot.
            if matches!(object_ty, PhpType::Mixed) && ctx.classes.contains_key("FFI\\CData") {
                let class = ctx.intern_class_name("FFI\\CData");
                let condition = ctx.emit_value(
                    Op::InstanceOf,
                    vec![object.value],
                    Some(Immediate::Data(class)),
                    PhpType::Bool,
                    Op::InstanceOf.default_effects(),
                    Some(span),
                );
                let native = ctx.builder.create_named_block("ffi.cdata_ref_return", Vec::new());
                let regular = ctx.builder.create_named_block("ffi.ref_return.regular", Vec::new());
                ctx.builder.terminate(Terminator::CondBr {
                    cond: condition.value,
                    then_target: native,
                    then_args: Vec::new(),
                    else_target: regular,
                    else_args: Vec::new(),
                });
                ctx.builder.position_at_end(native);
                lower_ffi_cdata_reference_return(ctx, object, property, span);
                ctx.builder.position_at_end(regular);
                let value = crate::ir_lower::expr::lower_property_get_from_value(
                    ctx, object, property, Op::PropGet, &property_expr,
                );
                publish_reference_return_value(ctx, value, span);
                return;
            }
            if statically_incompatible {
                refuse_reference_return(
                    ctx,
                    span,
                    "Unsupported by-reference return: this property's slot stores a different \
                     payload representation than the declared by-reference result, so the caller \
                     would read the shared storage with the wrong shape. The property is aliased \
                     by every other holder of the object, so this lowering cannot widen it",
                );
                return;
            }
            let data = ctx.intern_string(property);
            let result_ty = ctx.return_php_type.clone();
            // The payload guard and the lease acquisition can both throw, and a same-frame catch
            // has to find an owning receiver temporary through the operand-owner chain rather
            // than only in SSA. A borrowed receiver is not rooted at all, so a caller's object is
            // never released here.
            let (object, receiver_owner) =
                crate::ir_lower::expr::root_owned_call_operand(ctx, object, span);
            if ctx.return_type_is_declared && ctx.return_php_type.declares_callable() {
                // A `callable` result is checked on the value the cell holds, read through a
                // temporary copy of the receiver so the object expression runs only once.
                let receiver_ty = ctx.builder.value_php_type(object.value);
                let receiver = ctx.declare_hidden_temp(receiver_ty.clone());
                let copy = crate::ir_lower::ownership::acquire_if_refcounted(ctx, object, Some(span));
                ctx.store_local(&receiver, copy, receiver_ty, Some(span));
                let read = lower_expr(ctx, &Expr::new(
                    ExprKind::PropertyAccess {
                        object: Box::new(Expr::new(ExprKind::Variable(receiver), span)),
                        property: property.clone(),
                    },
                    span,
                ));
                super::return_coercions::guard_declared_callable_return_value(ctx, read, span);
                crate::ir_lower::ownership::release_if_owned(ctx, read, Some(span));
            }
            let cell_ptr = ctx.emit_value(
                Op::LoadPropRefCellChecked,
                vec![object.value],
                Some(Immediate::Data(data)),
                result_ty,
                Op::LoadPropRefCellChecked.default_effects(),
                Some(span),
            );
            let captured = acquire_reference_return_owner(ctx, cell_ptr, span);
            if let Some(slot) = receiver_owner {
                crate::ir_lower::expr::retire_owned_call_operand(ctx, slot, span);
            }
            terminate_return(ctx, Some(captured.value));
        }
        Some(ExprKind::ArrayAccess { .. }) => {
            // `return $out[$k]` (Symfony's `FormDataCollector::buildPreliminaryFormTree` over a
            // by-reference `$out`): a hash entry is promoted to a managed reference cell in place,
            // so the caller shares it exactly as php does. The element is bound to a hidden alias
            // first; only when that alias owns such a cell of the declared payload is the cell
            // transferred. An inline indexed slot owns none, so it keeps the copy below, read
            // from the alias so the index is evaluated once.
            let Some(value_expr) = value_expr else { return };
            let alias = ctx.next_synthetic_place_local_name();
            crate::ir_lower::expr::lower_ref_assign_array_elem(ctx, &alias, value_expr, span);
            if ctx.builder.insertion_block_is_terminated() {
                return;
            }
            if ctx.is_ref_bound_local(&alias)
                && !ctx.is_borrowed_element_ref_local(&alias)
                && reference_return_payload_matches(ctx, &alias)
            {
                let value = ctx.load_local(&alias, Some(span));
                if ctx.builder.value_defining_op(value.value) == Some(Op::LoadRefCell) {
                    acquire_and_return_reference_cell(ctx, value, span);
                    return;
                }
            }
            let value = ctx.load_local(&alias, Some(span));
            let result_ty = ctx.return_php_type.clone();
            let temp = ctx.declare_synthetic_php_local(result_ty.clone());
            ctx.store_local(&temp, value, result_ty, Some(span));
            let temp_expr = Expr::new(ExprKind::Variable(temp), span);
            lower_reference_return(ctx, Some(&temp_expr), span);
        }
        Some(ExprKind::StaticPropertyAccess { receiver, property })
            if value_expr.is_some_and(|expr| {
                crate::ir_lower::expr::static_property_result_type(ctx, receiver, property, expr)
                    .reference_payload_compatible(&ctx.return_php_type)
            }) =>
        {
            // `function &f() { return A::$p; }`: the caller aliases the static slot itself, which
            // lives for the whole process. The slot is not a managed cell, so no lease is taken
            // (`AcquireRefCell` publishes a zero one for a static-slot address). What the caller
            // reads through it is the slot's own representation, so only a slot whose payload
            // shape matches the declared result is shared; any other slot keeps the copying arm
            // below until untyped statics are stored as boxed Mixed slots.
            let data = crate::ir_lower::stmt::static_property_ref_data(ctx, receiver, property);
            let cell_ptr = ctx.emit_value(
                Op::LoadStaticPropertyRefCell,
                Vec::new(),
                Some(Immediate::Data(data)),
                PhpType::Pointer(None),
                Op::LoadStaticPropertyRefCell.default_effects(),
                Some(span),
            );
            acquire_and_return_reference_cell(ctx, cell_ptr, span);
        }
        Some(_) => {
            // No owning cell can be transferred from this place yet (a dynamic property, an
            // array element, another call), so the caller receives a fresh reference to a COPY
            // of the value: the call works and reads correctly, only writes through the returned
            // reference stay local. Refusing instead failed whole programs on Monolog's
            // `LogRecord::&offsetGet()`, which returns `$this->{$offset}`.
            let Some(value_expr) = value_expr else { return };
            let value = lower_expr(ctx, value_expr);
            if ctx.builder.insertion_block_is_terminated() {
                return;
            }
            let result_ty = ctx.return_php_type.clone();
            let temp = ctx.declare_synthetic_php_local(result_ty.clone());
            ctx.store_local(&temp, value, result_ty, Some(span));
            let temp_expr = Expr::new(ExprKind::Variable(temp), span);
            lower_reference_return(ctx, Some(&temp_expr), span);
        }
        None => refuse_reference_return(
            ctx,
            span,
            "Unsupported by-reference return: a by-reference function with a declared result \
             must return a reference",
        ),
    }
    if let Some((name, ty)) = sibling_type {
        ctx.set_local_logical_type(&name, ty);
        ctx.unmark_ref_bound_local(&name);
    }
}

/// Records an unsupported by-reference return and terminates the block without a value.
///
/// `Terminator::Unreachable` keeps the lowered function well formed without inventing a cell
/// pointer; the recorded refusal makes `lower_program` fail before the module reaches codegen.
fn refuse_reference_return(ctx: &mut LoweringContext<'_, '_>, span: Span, message: &str) {
    crate::ir_lower::diagnostics::refuse(span, message);
    ctx.builder.terminate(Terminator::Unreachable);
}

/// Promotes an ordinary local to a cell whose payload matches the declared by-reference result.
///
/// The caller dereferences the transferred cell with the representation of the callee's DECLARED
/// result, so a local whose inferred storage is narrower than that (a concretely typed array
/// local inside a `: array` function, whose declared payload representation is `Mixed`) has to be
/// widened BEFORE the cell is created. Widening afterwards would rewrite the local's storage
/// without the caller's alias following it, and returning the narrow cell would make the caller
/// read the aliased storage with the wrong shape.
fn promote_local_to_reference_return_payload(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    span: Span,
) {
    if needs_concrete_reference_staging(ctx) {
        // The frame slot can widen even after this return has been lowered. A synthetic
        // slot written only here keeps the declared payload shape independent of that
        // final frame layout. Attach the source name so finally writes reach the same cell.
        let value = ctx.load_local(name, Some(span));
        let value = if matches!(ctx.builder.value_php_type(value.value).codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. })
            && matches!(ctx.return_php_type.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
        {
            // Container conversions consume their input. The source slot still owns its
            // payload until alias publication, so lend the conversion a separate owner.
            let retained = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
            retained
        } else { value };
        let value = coerce_to_return_type(ctx, value, Some(span), None);
        let result_type = ctx.return_php_type.clone();
        let staged = ctx.declare_synthetic_php_local(result_type.clone());
        ctx.store_local(&staged, value, result_type, Some(span));
        ctx.mark_local_initialized(&staged);
        ctx.promote_local_ref_cell(&staged, Some(span));
        ctx.alias_local_ref_cell(name, &staged, Some(span));
        ctx.release_ref_cell_owner(&staged, Some(span));
        return;
    }
    if ctx.return_php_type.codegen_repr() == PhpType::Mixed
        && ctx.local_type(name).codegen_repr() != PhpType::Mixed
    {
        ctx.promote_local_mixed_ref_cell(name, Some(span));
        return;
    }
    ctx.promote_local_ref_cell(name, Some(span));
}

/// Returns a reference cell holding a CData field's storage-sharing view.
///
/// php-src's `zend_ffi_cdata_read_property()` skips the pointer-copy path when the read is
/// in write context, so a by-reference return of `$struct->field` is a view over the field
/// address. `__elephc_field_view()` builds that same bridge view; publishing it through a
/// managed cell keeps the by-reference ABI while letting `FFI::addr()` address the C field.
fn lower_ffi_cdata_reference_return(
    ctx: &mut LoweringContext<'_, '_>,
    object: LoweredValue,
    property: &str,
    span: Span,
) {
    let boxed = ctx.box_value_as_mixed(object, PhpType::Mixed, Some(span));
    let name_data = ctx.intern_string(property);
    let name = ctx.emit_value(
        Op::ConstStr,
        Vec::new(),
        Some(Immediate::Data(name_data)),
        PhpType::Str,
        Op::ConstStr.default_effects(),
        Some(span),
    );
    let method = ctx.intern_string("FFI::__elephc_field_view");
    let mut operands = vec![boxed.value, name.value];
    // Once the interpreter is linked the helper carries a hidden `func_get_args()` collector
    // (and count) after its two declared parameters; the ordinary call path appends them.
    let signature = ctx
        .classes
        .get("FFI")
        .and_then(|class| class.static_methods.get("__elephc_field_view"))
        .cloned();
    if let Some(signature) = signature {
        operands.extend(crate::ir_lower::expr::lower_omitted_variadic_operands(ctx, &signature, 2));
    }
    let view = ctx.emit_value(
        Op::StaticMethodCall,
        operands,
        Some(Immediate::Data(method)),
        PhpType::Mixed,
        Op::StaticMethodCall.default_effects(),
        Some(span),
    );
    publish_reference_return_value(ctx, view, span);
}

/// Publishes a value as a managed reference cell and returns it to the caller.
///
/// Used by the CData field-view path and by the mixed-receiver fallback, where no property
/// reference cell exists and the value is staged in a synthetic cell instead.
fn publish_reference_return_value(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) {
    let staged = ctx.declare_synthetic_php_local(PhpType::Mixed);
    ctx.store_local(&staged, value, PhpType::Mixed, Some(span));
    ctx.mark_local_initialized(&staged);
    ctx.promote_local_ref_cell(&staged, Some(span));
    let loaded = ctx.load_local(&staged, Some(span));
    acquire_and_return_reference_cell(ctx, loaded, span);
}

/// Keeps concrete returned payloads separate from a source slot's eventual frame-wide widening.
fn needs_concrete_reference_staging(ctx: &LoweringContext<'_, '_>) -> bool {
    !matches!(ctx.return_php_type.codegen_repr(), PhpType::Mixed | PhpType::Void | PhpType::Never)
}

/// Keeps new scalar/container coercions out of protected paths until their handlers can recover.
fn protected_reference_coercion_is_unsupported(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    let load_type = ctx.local_load_php_type(name).unwrap_or_else(|| ctx.local_type(name));
    if ctx.finally_stack.is_empty() || !needs_concrete_reference_staging(ctx)
        || load_type.reference_payload_compatible(&ctx.return_php_type)
    { return false; }
    let object_staging = matches!(ctx.return_php_type.codegen_repr(), PhpType::Object(_))
        && match load_type {
            PhpType::Mixed | PhpType::Object(_) => true,
            PhpType::Union(members) => members.iter().any(|ty| matches!(ty, PhpType::Object(_)))
                && members.iter().all(|ty| {
                    matches!(ty, PhpType::Object(_) | PhpType::Void | PhpType::Never)
                }),
            _ => false,
        };
    // Object staging performs its throwing null/class guard before promotion. Loads and stores
    // lowered for a same-frame catch or copied finalizer use the slot's runtime representation
    // flag, so the guard-failure path reads the still-raw nullable slot while the successful path
    // follows the promoted cell. Scalar and string coercions remain refused above because their
    // conversions can run user code and need a stronger recovery contract.
    !object_staging
}

/// Returns whether a local's cell payload agrees with the declared by-reference result shape.
///
/// A by-reference parameter aliases storage this frame does not own, so it cannot be widened:
/// when its payload representation disagrees with the declared result, the only sound outcome is
/// a refusal. Alias writes through the returned reference keep their meaning precisely because
/// both sides now agree on one representation.
fn reference_return_payload_matches(ctx: &LoweringContext<'_, '_>, name: &str) -> bool {
    ctx.local_type(name).reference_payload_compatible(&ctx.return_php_type)
}

/// Returns whether a returned property's slot can be read with the declared by-reference result.
///
/// Answers TRUE whenever the receiver's class is not statically known, because a `Mixed` or
/// union receiver reaches several candidate classes and only some of them may disagree. Refusing
/// the whole function there would reject the compatible classes too, so that case is decided per
/// candidate at run time by the backend's `LoadPropRefCellChecked` guard instead. This early
/// diagnostic covers only the fully decided shape, where the disagreement is a property of the
/// source rather than of the value that happens to arrive.
fn property_reference_return_payload_matches(
    ctx: &LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
) -> bool {
    if !receiver_class_is_statically_decided(ctx, object) {
        return true;
    }
    let Some(class_name) = crate::ir_lower::expr::instance_object_class_for_ir(ctx, object)
    else {
        return true;
    };
    if !matches!(
        crate::types::resolve_property_name(
            ctx.classes,
            class_name.trim_start_matches('\\'),
            property,
            ctx.current_class.as_deref(),
        ),
        crate::types::PropertyNameResolution::Visible
            | crate::types::PropertyNameResolution::ScopePrivate { .. }
    ) {
        // A dynamic, missing, magic or inaccessible name does not address the physical slot
        // whose inferred payload type the expression helper can still see. Leave it to the
        // checked backend operation, which diagnoses the actual runtime property resolution.
        return true;
    }
    let Some(property_ty) = crate::ir_lower::expr::property_access_expr_type_for_ir(ctx, object, property)
    else {
        return true;
    };
    property_ty.reference_payload_compatible(&ctx.return_php_type)
}

/// Returns whether the receiver's CLASS is settled by this frame's own storage.
///
/// `$this` is the case that needs asking. Inside a `Closure::bind` closure the receiver arrives
/// as a boxed `Mixed` capture, and the enclosing lexical class (which the syntactic type lookup
/// still reports) is not the class the body will run against. Deciding the payload from that
/// lexical class would refuse a perfectly compatible bound receiver, so the decision is left to
/// the per-candidate backend guard whenever the `this` slot is not a concrete object.
fn receiver_class_is_statically_decided(ctx: &LoweringContext<'_, '_>, object: &Expr) -> bool {
    if !matches!(object.kind, ExprKind::This) {
        return true;
    }
    ctx.has_local_slot("this")
        && matches!(ctx.local_type("this").codegen_repr(), PhpType::Object(_))
}

/// Retains the returned cell in the frame's lease slot and yields the address it captured.
///
/// `AcquireRefCell` materializes the cell address ONCE and publishes it as a typed `Pointer`
/// SSA result, which the return terminator transports. Reading that snapshot, instead of
/// rematerializing the returned variable's CURRENT cell, is what keeps the acquisition and the
/// returned reference identical when a fallthrough `finally` rebinds that variable in between
/// (PHP snapshots the same way, with `MAKE_REF` before the finally).
///
/// The `ReturnRefCell` slot it also writes is only the optional managed LEASE: it holds the
/// retained owner so cleanup can retire it, and a lease left by an earlier execution of this site is
/// retired after the replacement is published, because that retirement can run a throwing
/// destructor. An accepted address that owns no managed cell, which is the active
/// `array_walk()` element borrow the descriptor invoker copies out immediately, publishes a
/// zero lease and is still returned through the snapshot.
fn acquire_reference_return_owner(
    ctx: &mut LoweringContext<'_, '_>,
    cell_ptr: LoweredValue,
    span: Span,
) -> LoweredValue {
    let owner_name = ctx.next_synthetic_place_local_name();
    let owner = ctx.declare_local_with_kind(
        &owner_name,
        PhpType::Pointer(None),
        crate::ir::LocalKind::ReturnRefCell,
    );
    let captured = ctx.emit_value(
        Op::AcquireRefCell,
        vec![cell_ptr.value],
        Some(Immediate::LocalSlot(owner)),
        PhpType::Pointer(None),
        Op::AcquireRefCell.default_effects(),
        Some(span),
    );
    if !ctx.finally_stack.is_empty() || !ctx.try_loop_depths.is_empty() {
        // Same-frame catches leave the function activation alive. Publish the lease separately
        // so an exception that cancels this return clears it before entering that catch. A stable
        // record in the frame coexists with temporary receiver and foreach owner records.
        ctx.emit_void(
            Op::PushCallOperandOwner,
            Vec::new(),
            Some(Immediate::LocalSlot(owner)),
            Op::PushCallOperandOwner.default_effects(),
            Some(span),
        );
    }
    captured
}

/// Acquires this return site's independent lease and terminates with the address it captured.
fn acquire_and_return_reference_cell(
    ctx: &mut LoweringContext<'_, '_>,
    cell_ptr: LoweredValue,
    span: Span,
) {
    let captured = acquire_reference_return_owner(ctx, cell_ptr, span);
    terminate_return(ctx, Some(captured.value));
}

/// Lowers a return expression with contextual array-literal element storage when available.
pub(super) fn lower_return_expr(ctx: &mut LoweringContext<'_, '_>, value_expr: &Expr) -> LoweredValue {
    // A pointer-array return keeps pointer words whatever the returned expression builds.
    if !ctx.by_ref_return
        && crate::ir_lower::expr::is_pointer_array_destination(&ctx.return_php_type)
    {
        let return_ty = ctx.return_php_type.clone();
        return crate::ir_lower::expr::lower_expr_for_destination(ctx, value_expr, &return_ty);
    }
    if matches!(value_expr.kind, ExprKind::ArrayLiteral(_)) {
        if let PhpType::Array(elem_ty) = ctx.return_php_type.codegen_repr() {
            return lower_array_literal_with_expected_type(ctx, value_expr, *elem_ty);
        }
    }
    lower_expr(ctx, value_expr)
}

/// Acquires the receiver when a method does `return $this`.
///
/// `$this` is a borrowed reference to the receiver the caller still owns. A return
/// value is handed to the caller as owned, so without an extra reference the
/// caller's release of the (often discarded, as in fluent `$obj->setX(...)->setY()`)
/// result drops the object's refcount to zero and runs its destructor while the
/// original binding is still live — a use-after-free for any class with a
/// destructor. Incrementing the refcount here balances that release.
///
/// That reasoning holds only while the returned value still IS the borrowed receiver.
/// A declared return type that cannot carry a bare object pointer — a nullable object,
/// `mixed`, or an object union — makes `coerce_to_return_type` box the receiver into a
/// freshly allocated Mixed cell first. That cell already owns its reference to the
/// receiver and is itself handed to the caller as owned, so acquiring it again leaves a
/// reference nobody drops: the caller's single release cannot free the cell, the object
/// never reaches zero, and `__destruct()` never runs for a discarded fluent temporary
/// (`$obj->args([]);` on a method declared `: static|null`). `borrowed` is the value
/// before coercion, so an unchanged value still takes the retain it needs.
pub(super) fn acquire_returned_this(
    ctx: &mut LoweringContext<'_, '_>,
    value_expr: Option<&Expr>,
    borrowed: LoweredValue,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    if !matches!(value_expr.map(|expr| &expr.kind), Some(ExprKind::This))
        || ctx.value_is_owning_temporary(value)
    {
        return value;
    }
    if value.value != borrowed.value && ctx.value_is_owning_temporary(value) {
        return value;
    }
    crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span))
}

/// Copies scratch-backed string results before they cross a function boundary.
/// Already-owned results transfer directly instead of leaking an unnecessary duplicate.
pub(super) fn persist_scratch_return_string(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    if value.ir_type != IrType::Str || ctx.builder.value_ownership(value.value) == Ownership::Owned {
        return value;
    }
    // Views over scratch storage (and Mixed casts) are copied by `persist_pending_string`, which
    // also retires the detached owner of a Mixed cast. Anything else falls through to the
    // slot-aware check below.
    if string_value_needs_persistence(ctx, value) {
        return persist_pending_string(ctx, value, span);
    }
    // Asking the CONTEXT, not just this value's defining opcode: `return $v;` loads a slot, so
    // the load is what defines the returned value. A slot that received `$v .= ...` still holds
    // bytes in the shared concat scratch buffer, and handing that pointer to the caller lets the
    // next string operation overwrite the returned string in place.
    if !ctx.value_is_scratch_backed(value) {
        return value;
    }
    // A string `Acquire` IS a persist (`__rt_str_persist` copies it to an owned heap block), so a
    // value it defines left the scratch already. `value_is_scratch_backed` looks through it for
    // the slot a store wrote, but persisting the acquired copy again left that copy unreleased:
    // `return substr($mixed, 1);` leaked one block per call.
    if ctx.builder.value_defining_op(value.value) == Some(Op::Acquire) {
        return value;
    }
    let persisted = ctx.emit_value(
        Op::StrPersist,
        vec![value.value],
        None,
        PhpType::Str,
        Op::StrPersist.default_effects(),
        Some(span),
    );
    // `return $local;` over a slot that eval (or a later widening) turned into a boxed Mixed reads
    // a DETACHED copy. The persisted duplicate is what leaves, so the read's own copy has to go;
    // builder finalization prunes this release when the slot turns out to lend a plain string.
    if ctx.builder.value_defining_op(value.value) == Some(Op::LoadLocal)
        && ctx.value_needs_release_after_use(value)
    {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
    persisted
}

/// Gives typed object returns an independent owner and stabilizes borrowed heap reads.
///
/// A borrowed string-to-string cast is persisted too. It aliases its operand except
/// when that operand is the missing-entry sentinel, which the cast turns into the
/// canonical empty string. The caller must receive storage it can release on its own.
///
/// Function-static slots are included: the slot keeps owning its boxed value across
/// calls, so `return $static_local` must hand the caller an extra reference, since the
/// caller releases call results after consuming them, and without the retain that
/// release frees the box the slot still points to.
///
/// Class static properties are included for the same reason, and their owner outlives the
/// call even further: the property symbol holds the value for the whole process. Symfony's
/// `Request::getTrustedProxies()` — `return self::$trustedProxies;` over an `array`-defaulted
/// private static — is the case that found this. Its caller writes
/// `if ($request::getTrustedProxies())`, releases the call result once the condition is
/// consumed, and the property is left pointing at storage the arena immediately re-hands out.
/// `scratchpad/staticret/index.php` reduces it; the dynamic-name and reflection reads are the
/// same borrow reached through a different selector.
pub(super) fn acquire_borrowed_return_value(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    // A function-static container load reads as a movable owner (`value_is_owned_unboxed_local_load`),
    // which is right for a frame local the return consumes and wrong for a static: its slot keeps
    // the container for the next call. `static $h = [...]; ...; return $h;` handed the caller the
    // static's only reference, the caller freed it, and the next call wrote into freed storage.
    if ctx.builder.value_defining_op(value.value) == Some(Op::LoadStaticLocal) {
        return crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
    }
    // A nominal-object return guard over a boxed gradual source hands back that very box, so a
    // static's box reaches the caller unretained the same way: `static $c; return $c;` under `?C`
    // freed the cache once the caller released the result.
    if ctx.builder.value_defining_op(value.value) == Some(Op::RuntimeCall)
        && ctx
            .builder
            .value_defining_instruction(value.value)
            .is_some_and(|inst| {
                matches!(inst.immediate, Some(Immediate::NominalObject { .. }))
                    && inst.operands.first().is_some_and(|source| {
                        ctx.builder.value_defining_op(*source) == Some(Op::LoadStaticLocal)
                    })
            })
        && ctx.builder.value_type(value.value) == IrType::Heap(crate::ir::IrHeapKind::Mixed)
    {
        return crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
    }
    let temporary = ctx.value_is_owning_temporary(value);
    let php_type = ctx.builder.value_php_type(value.value);
    if !ctx.by_ref_return && matches!(php_type.codegen_repr(), PhpType::Object(_)) {
        // Concrete local loads are provisional owners until final slot widening is known.
        // Acquire the return independently, then release a possible owned Mixed unbox.
        // Builder finalization removes that release when the local remains concrete.
        if !temporary || ctx.value_is_owned_unboxed_local_load(value.value) {
            let acquired = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
            if temporary {
                crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
            }
            return acquired;
        }
    }
    if temporary {
        return value;
    }
    // A string-to-string cast normalizes a missing-entry sentinel but otherwise
    // aliases its operand. Returning that alias would either free the operand
    // before the caller reads it or hand the caller storage it must not release.
    // Persist the normalized view so the caller owns an independent string.
    if value.ir_type == IrType::Str
        && ctx.builder.value_defining_op(value.value) == Some(Op::Cast)
        && ctx
            .builder
            .value_defining_instruction(value.value)
            .and_then(|inst| inst.operands.first().copied())
            .is_some_and(|source| ctx.builder.value_type(source) == IrType::Str)
    {
        return ctx.emit_owned_value(
            Op::StrPersist,
            vec![value.value],
            None,
            PhpType::Str,
            Op::StrPersist.default_effects(),
            Some(span),
        );
    }
    if !Ownership::php_type_needs_lifetime_tracking(&php_type) {
        return value;
    }
    // `Op::Move` only relabels a container for the return contract (a hash property returned
    // under a bare `array` return type). It owns nothing, so the question is asked of the value
    // it relabels: `return $this->items;` with `$items` holding string keys reached the caller
    // unretained, the caller released it, and the property was freed under the object. Symfony's
    // `MergeExtensionConfigurationParameterBag` then fed the freed hash to `+=`, and
    // `__rt_hash_new` wrote 117 MB past the heap.
    let mut source = value.value;
    while ctx.builder.value_defining_op(source) == Some(Op::Move) {
        let Some(operand) = ctx
            .builder
            .value_defining_instruction(source)
            .and_then(|inst| inst.operands.first().copied())
        else {
            break;
        };
        source = operand;
    }
    // The relabelled value may itself be an owning load -- a frame local whose reference the
    // return moves out (the epilogue then skips that slot, `return_cleanup_skip_slot`).
    // Acquiring it as well left one reference nobody drops: `$r = []; foreach (...) { if (...)
    // {...} $r[$k] = 1; } return $r;` under `: array` leaked the whole hash on every call.
    if source != value.value {
        let source_type = ctx.builder.value_php_type(source);
        if ctx.value_is_owning_temporary(LoweredValue {
            value: source,
            ir_type: crate::ir_lower::context::value_ir_type(&source_type),
        }) {
            return value;
        }
    }
    if !ctx.by_ref_return && matches!(ctx.builder.value_defining_op(value.value), Some(Op::LoadRefCell | Op::LoadGlobal)) {
        // A by-value return cannot transfer the caller's mutable reference owner.
        // Detach Mixed cells so native reference writeback cannot invalidate the result.
        if matches!(php_type.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
            return ctx.emit_owned_value(
                Op::MixedClone, vec![value.value], None, php_type,
                Op::MixedClone.default_effects(), Some(span),
            );
        }
        return crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
    }
    if !matches!(
        ctx.builder.value_defining_op(source),
        Some(
            Op::ArrayGet
                | Op::HashGet
                | Op::HashGetSilent
                | Op::LoadLocal
                | Op::LoadRefCell
                | Op::PropGet
                | Op::DynamicPropGet
                | Op::NullsafePropGet
                | Op::LoadStaticLocal
                | Op::LoadStaticProperty
                | Op::LoadDynamicStaticProperty
                | Op::LoadReflectionStaticProperty
                // `return $s[8];` is a view of one byte inside `$s`. The string it points into
                // dies with the frame (a parameter, a local) or with its object
                // (`(new R($p))->at()` returning `$this->bytes[8]`), so the caller read freed
                // bytes. The acquire copies the byte while its string is still alive.
                | Op::StrCharAt
                // `return eval($code);` hands back the fragment's value cell, which the eval
                // scope still owns and tears down on the way out; `$r = eval($code)` retains it
                // in the store, a bare return has to do the same.
                | Op::LanguageConstructCall
        )
    ) {
        return value;
    }
    crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span))
}

/// Identifies local-backed values whose return transfers the frame's existing reference.
fn pending_return_uses_local_owner(ctx: &LoweringContext<'_, '_>, mut value: crate::ir::ValueId) -> bool {
    while let Some(inst) = ctx.builder.value_defining_instruction(value) {
        match inst.op {
            Op::Move | Op::Borrow | Op::ArrayToMixed | Op::HashToMixed => {
                let Some(source) = inst.operands.first() else { return false; };
                value = *source;
            }
            Op::LoadLocal | Op::LoadStaticLocal => {
                let Some(Immediate::LocalSlot(slot)) = inst.immediate else { return false; };
                return matches!(ctx.builder.local_kind(slot), LocalKind::PhpLocal | LocalKind::StaticLocal);
            }
            _ => return false,
        }
    }
    false
}

/// Runs one exit's lowering, then puts back the finally and handler frames it consumed.
///
/// An exit inlines the finalizers it crosses by popping their frames, but the protected body
/// goes on after that exit in its other branches: `try { if ($a) continue; if ($b) break; }
/// finally { ... }` must run the finalizer on BOTH jumps. With the pop left in place the second
/// exit found no frame and skipped the `finally` entirely.
fn with_exit_frames_restored(
    ctx: &mut LoweringContext<'_, '_>,
    lower_exit: impl FnOnce(&mut LoweringContext<'_, '_>),
) {
    let finally_stack = ctx.finally_stack.clone();
    let try_handler_stack = ctx.try_handler_stack.clone();
    lower_exit(ctx);
    ctx.finally_stack = finally_stack;
    ctx.try_handler_stack = try_handler_stack;
}

/// Terminates with a return after running active finally bodies from inner to outer.
pub(crate) fn terminate_return(ctx: &mut LoweringContext<'_, '_>, value: Option<crate::ir::ValueId>) {
    let pending = value.filter(|value| {
        !ctx.finally_stack.is_empty()
            && Ownership::php_type_needs_lifetime_tracking(&ctx.builder.value_php_type(*value))
            && ctx.value_is_owning_temporary(LoweredValue {
                value: *value,
                ir_type: ctx.builder.value_type(*value),
            })
            // Concrete local container reads are only provisional owners. Their
            // final return transfers the local reference; parking it a second
            // time would let unwind cleanup release that reference twice.
            && !pending_return_uses_local_owner(ctx, *value)
    }).map(|value| {
        let ty = ctx.builder.value_php_type(value);
        let name = ctx.declare_owned_hidden_temp(ty.clone());
        let slot = ctx.local_slots[&name];
        // A caught throw can revisit this return site in the same activation.
        // Retire that abandoned return before publishing its replacement.
        ctx.emit_void(
            Op::ReleaseLocalSlot, Vec::new(), Some(Immediate::LocalSlot(slot)),
            Op::ReleaseLocalSlot.default_effects(), None,
        );
        ctx.store_local(&name, LoweredValue {
            value, ir_type: ctx.builder.value_type(value),
        }, ty, None);
        name
    });
    with_exit_frames_restored(ctx, |ctx| {
        terminate_return_consuming_frames(ctx, value, pending.as_deref())
    });
}

/// Keeps a pending return frame-owned across every copied finalizer until its final transfer.
fn terminate_return_consuming_frames(
    ctx: &mut LoweringContext<'_, '_>,
    value: Option<crate::ir::ValueId>,
    pending: Option<&str>,
) {
    let saved_finally_stack = ctx.finally_stack.clone();
    let saved_try_loop_depths = ctx.try_loop_depths.clone();
    let saved_taken = ctx.taken_finally_exceptions.clone();
    let saved_cleaned = ctx.exit_cleaned_loops.clone();
    let saved_types = ctx.local_types_snapshot();
    let saved_initialized = ctx.initialized_slots_snapshot();
    release_taken_exceptions(ctx, None);
    if run_innermost_finally(ctx, false, None) {
        if !ctx.builder.insertion_block_is_terminated() {
            terminate_return_consuming_frames(ctx, value, pending);
        }
        // Finalizer frames are consumed only on the emitted control-flow path.
        // Restore the lexical lowering state for sibling and fallthrough blocks.
        ctx.finally_stack = saved_finally_stack;
        ctx.try_loop_depths = saved_try_loop_depths;
        ctx.taken_finally_exceptions = saved_taken;
        ctx.exit_cleaned_loops = saved_cleaned;
        ctx.restore_local_types(saved_types);
        ctx.restore_initialized_slots(saved_initialized);
        return;
    }
    emit_try_handler_pops_for_return(ctx);
    emit_innermost_loop_cleanups(ctx, ctx.loop_stack.len());
    ctx.taken_finally_exceptions = saved_taken;
    ctx.exit_cleaned_loops = saved_cleaned;
    ctx.emit_eval_scope_finalizer(None);
    if let Some(pending) = pending {
        // A normal return transfers this exact SSA owner to the caller. Throws
        // and superseding returns instead leave it to activation cleanup.
        ctx.clear_owned_hidden_temp(pending, None);
    }
    ctx.builder.terminate(Terminator::Return { value });
}

/// Terminates with a branch after running active finally bodies from inner to outer.
///
/// A branch to a join point being lowered (a `switch` exit, or the exit or latch of a loop whose
/// body jumps) is deferred instead (see `record_join_edge`), so the join can reconcile the facts
/// of every `break`/`continue` that reaches it.
pub(super) fn terminate_branch(ctx: &mut LoweringContext<'_, '_>, target: BlockId, loop_cleanup_count: usize) {
    with_exit_frames_restored(ctx, |ctx| {
        terminate_branch_consuming_frames(ctx, target, loop_cleanup_count)
    });
}

fn terminate_branch_consuming_frames(
    ctx: &mut LoweringContext<'_, '_>,
    target: BlockId,
    loop_cleanup_count: usize,
) {
    let saved_finally_stack = ctx.finally_stack.clone();
    let saved_try_loop_depths = ctx.try_loop_depths.clone();
    let saved_taken = ctx.taken_finally_exceptions.clone();
    let saved_cleaned = ctx.exit_cleaned_loops.clone();
    let saved_types = ctx.local_types_snapshot();
    let saved_initialized = ctx.initialized_slots_snapshot();
    // `break N` / `continue N` target the loop at this depth: `loop_cleanup_count` is N - 1.
    let target_loop_depth = ctx.loop_stack.len().saturating_sub(loop_cleanup_count + 1);
    release_taken_exceptions(ctx, Some(target_loop_depth));
    if run_innermost_finally(ctx, false, Some(target_loop_depth)) {
        if !ctx.builder.insertion_block_is_terminated() {
            terminate_branch_consuming_frames(ctx, target, loop_cleanup_count);
        }
        ctx.finally_stack = saved_finally_stack;
        ctx.try_loop_depths = saved_try_loop_depths;
        ctx.taken_finally_exceptions = saved_taken;
        ctx.exit_cleaned_loops = saved_cleaned;
        ctx.restore_local_types(saved_types);
        ctx.restore_initialized_slots(saved_initialized);
        return;
    }
    emit_try_handler_pops_for_branch(ctx, target_loop_depth);
    emit_innermost_loop_cleanups(ctx, loop_cleanup_count);
    ctx.taken_finally_exceptions = saved_taken;
    ctx.exit_cleaned_loops = saved_cleaned;
    if record_join_edge(ctx, target) {
        return;
    }
    ctx.builder.terminate(Terminator::Br {
        target,
        args: Vec::new(),
    });
}

/// Terminates with a throw after running finally bodies that apply to uncaught throws.
pub(super) fn terminate_throw(ctx: &mut LoweringContext<'_, '_>, value: crate::ir::ValueId) {
    with_exit_frames_restored(ctx, |ctx| terminate_throw_consuming_frames(ctx, value));
}

fn terminate_throw_consuming_frames(ctx: &mut LoweringContext<'_, '_>, value: crate::ir::ValueId) {
    let saved_finally_stack = ctx.finally_stack.clone();
    let saved_try_loop_depths = ctx.try_loop_depths.clone();
    let saved_types = ctx.local_types_snapshot();
    let saved_initialized = ctx.initialized_slots_snapshot();
    if run_innermost_finally(ctx, true, None) {
        if !ctx.builder.insertion_block_is_terminated() {
            terminate_throw_consuming_frames(ctx, value);
        }
        ctx.finally_stack = saved_finally_stack;
        ctx.try_loop_depths = saved_try_loop_depths;
        ctx.restore_local_types(saved_types);
        ctx.restore_initialized_slots(saved_initialized);
        return;
    }
    // NOT every active loop: a `try` inside one catches without leaving it. See
    // `loops_a_throw_would_leave` (issue #690).
    emit_innermost_loop_cleanups(ctx, ctx.loops_a_throw_would_leave());
    ctx.builder.terminate(Terminator::Throw { value });
}

/// Lowers a statically-decided access violation as a catchable `Error` throw.
///
/// Builds a synthetic `new Error($message)` expression at `span`, lowers it to an
/// EIR object value, then terminates the current block with a throw. Mirrors PHP,
/// which raises these conditions as catchable `Error` exceptions instead of fatal
/// compile-time rejections. Used in statement positions where no value is needed.
pub(crate) fn lower_throw_access_error(
    ctx: &mut LoweringContext<'_, '_>,
    message: &str,
    span: Span,
) {
    lower_throw_access_exception(ctx, "Error", message, span);
}

/// Throws a catchable access Error whose message uses already captured runtime strings.
pub(crate) fn lower_throw_access_error_message(
    ctx: &mut LoweringContext<'_, '_>, message: &Expr, span: Span,
) {
    if ctx.builder.insertion_block_is_terminated() { return; }
    let error = Expr::new(ExprKind::NewObject {
        class_name: crate::names::Name::unqualified("Error"), args: vec![message.clone()],
    }, span);
    let value = crate::ir_lower::expr::lower_expr(ctx, &error);
    terminate_throw(ctx, value.value);
}

/// Throws an already-lowered exception object, running the finally bodies an uncaught throw
/// applies to. Callers that rooted message operands retire them before calling this.
pub(crate) fn throw_lowered_exception(ctx: &mut LoweringContext<'_, '_>, value: crate::ir::ValueId) {
    if ctx.builder.insertion_block_is_terminated() { return; }
    terminate_throw(ctx, value);
}

/// Lowers a statically-decided access violation as a named catchable exception.
pub(crate) fn lower_throw_access_exception(
    ctx: &mut LoweringContext<'_, '_>,
    exception_class: &str,
    message: &str,
    span: Span,
) {
    if ctx.builder.insertion_block_is_terminated() {
        return;
    }
    let error_expr = Expr::new(
        ExprKind::NewObject {
            class_name: crate::names::Name::unqualified(exception_class),
            args: vec![Expr::new(ExprKind::StringLiteral(message.to_string()), span)],
        },
        span,
    );
    // The exception is a fresh owner of its own, never the borrowed right-hand side of the container
    // write (`receiver()->ro ??= f()`) that is rejecting: classified as borrowed, its defaulted
    // `previous` box was neither rooted nor released and leaked once per rejection.
    let error_value = ctx.with_independent_write_receiver(|ctx| {
        crate::ir_lower::expr::lower_expr(ctx, &error_expr)
    });
    terminate_throw(ctx, error_value.value);
}

/// Lowers a statically-decided access violation as a catchable `Error` throw in
/// expression position and returns a placeholder null value.
///
/// Builds a synthetic `new Error($message)` expression at `span`, lowers it to an
/// EIR object value, emits `Op::ThrowException`, then returns a null placeholder so
/// the surrounding expression lowering keeps producing well-formed EIR after the
/// (unreachable) throw.
pub(crate) fn lower_throw_access_error_expr(
    ctx: &mut LoweringContext<'_, '_>,
    message: &str,
    span: Span,
) -> LoweredValue {
    lower_throw_access_error_expr_as(ctx, message, span, PhpType::Void)
}

/// Lowers a statically-decided access violation while preserving the surrounding result type.
///
/// The returned value is unreachable at runtime, but later expression lowering still inspects its
/// PHP and EIR types. Keeping the expected type prevents a chained operation after the throwing
/// expression from being rejected as an operation on `Void` before the exception can be caught.
pub(crate) fn lower_throw_access_error_expr_as(
    ctx: &mut LoweringContext<'_, '_>,
    message: &str,
    span: Span,
    php_type: PhpType,
) -> LoweredValue {
    lower_throw_access_class_expr_as(ctx, "Error", message, span, php_type)
}

/// Lowers a statically-decided violation as a throw of `class_name`, in expression position.
///
/// The access violations raise `Error`; a proven argument-type mismatch raises `TypeError`, which
/// is what php throws when the same call runs. Both are catchable, so the class has to be the one
/// php uses or a `catch (TypeError $e)` around the call stops matching.
pub(crate) fn lower_throw_access_class_expr(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    message: &str,
    span: Span,
) -> LoweredValue {
    lower_throw_access_class_expr_as(ctx, class_name, message, span, PhpType::Void)
}

/// Lowers a statically-decided violation as a catchable exception of `class_name` in expression
/// position and returns a placeholder of `php_type`; the same lowering as
/// `lower_throw_access_class_expr_as`, kept under the name the call-guard lowerings use.
pub(crate) fn lower_throw_access_exception_expr_as(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    message: &str,
    span: Span,
    php_type: PhpType,
) -> LoweredValue {
    lower_throw_access_class_expr_as(ctx, class_name, message, span, php_type)
}

/// Throws `class_name` in expression position and yields a placeholder of `php_type`.
pub(crate) fn lower_throw_access_class_expr_as(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    message: &str,
    span: Span,
    php_type: PhpType,
) -> LoweredValue {
    let error_expr = Expr::new(
        ExprKind::NewObject {
            class_name: crate::names::Name::unqualified(class_name),
            args: vec![Expr::new(ExprKind::StringLiteral(message.to_string()), span)],
        },
        span,
    );
    // The exception is a fresh owner of its own, never the borrowed right-hand side of the container
    // write (`receiver()->ro ??= f()`) that is rejecting: classified as borrowed, its defaulted
    // `previous` box was neither rooted nor released and leaked once per rejection.
    let error_value = ctx.with_independent_write_receiver(|ctx| {
        crate::ir_lower::expr::lower_expr(ctx, &error_expr)
    });
    ctx.emit_void(
        Op::ThrowException,
        vec![error_value.value],
        None,
        Op::ThrowException.default_effects(),
        Some(span),
    );
    let ir_type = crate::ir_lower::context::value_ir_type(&php_type);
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

/// Returns how many inner loop cleanups a multi-level branch skips.
pub(super) fn loop_cleanup_count_for_branch(level: usize) -> usize {
    level.max(1).saturating_sub(1)
}

/// Emits cleanup for the innermost active loops that will not reach their exit block.
pub(super) fn emit_innermost_loop_cleanups(ctx: &mut LoweringContext<'_, '_>, count: usize) {
    // Skips the loops this exit path already cleaned before discarding a `finally` copy's
    // exception (`release_taken_exceptions`, the only writer of `exit_cleaned_loops`).
    let frames = ctx
        .loop_stack
        .iter()
        .copied()
        .enumerate()
        .rev()
        .take(count)
        .filter(|(index, _)| !ctx.exit_cleaned_loops.contains(index))
        .map(|(_, frame)| frame)
        .collect::<Vec<_>>();
    for frame in frames {
        if let Some((state, span)) = frame.iterator_cleanup {
            ctx.emit_void(
                Op::IterEnd,
                Vec::new(),
                Some(Immediate::LocalSlot(state)),
                Op::IterEnd.default_effects(),
                Some(span),
            );
        }
        // After retiring the iterator's private anchors, retire the getIterator Mixed owner so a
        // destructor on that iterator still observes the loop's aggregate retain.
        if let Some((slot, span)) = frame.iterator_owner {
            ctx.retire_iter_start_owner(slot, span);
        }
        if let Some((slot, span)) = frame.source_owner {
            crate::ir_lower::expr::retire_owned_call_operand(ctx, slot, span);
        }
        if let Some(cleanup) = frame.cleanup {
            crate::ir_lower::ownership::release_if_owned(ctx, cleanup.value, Some(cleanup.span));
        }
        // A by-reference `foreach` over an element source holds a lifetime reference on the
        // element for the whole loop; leaving through `break N`, `return`, or `throw` never
        // reaches the exit block that would drop it, so drop it here (issue #580).
        if let Some(pin) = frame.source_pin {
            crate::ir_lower::ownership::release_if_owned(ctx, pin.value, Some(pin.span));
        }
        // Same reasoning for the receiver the borrowed property source was read through: the
        // loop holds the object so its slot keeps owning the container being written, and an
        // exit that skips the loop's own exit block has to drop it here (issue #690).
        if let Some(pin) = frame.receiver_pin {
            crate::ir_lower::ownership::release_if_owned(ctx, pin.value, Some(pin.span));
        }
    }
}

/// Runs and removes the innermost applicable finally frame.
///
/// `target_loop_depth` is the loop a `break`/`continue` lands in, `None` for a `return` or a
/// throw. A frame pushed at or below that depth protects a region the jump never leaves — the
/// loop was opened INSIDE the `try` — so it is not run, and neither is anything under it. It
/// used to run anyway: `try { while (…) { break; } throw … } catch …` ran the `finally` early,
/// popped the try's handler, and the later throw escaped its own `catch` as "Uncaught"; inside a
/// `finally` entered with an exception pending, the same `break` dropped the chaining handler
/// (MEASURED on reference PHP 8.5.10: `caught t F`, and `new|old`).
pub(super) fn run_innermost_finally(
    ctx: &mut LoweringContext<'_, '_>,
    is_throw: bool,
    target_loop_depth: Option<usize>,
) -> bool {
    let Some(frame) = ctx.finally_stack.last() else {
        return false;
    };
    if is_throw && !frame.run_on_throw {
        return false;
    }
    if target_loop_depth.is_some_and(|target| frame.loop_depth <= target) {
        return false;
    }
    let frame = ctx
        .finally_stack
        .pop()
        .expect("finally frame disappeared after last() check");
    if let Some((handler_token, span)) = frame.handler_cleanup {
        emit_try_pop_handler(ctx, handler_token, span);
        ctx.pop_try_loop_depth();
    }
    lower_block(ctx, &frame.body);
    true
}

/// Pushes a finalizer and returns the stack depth before the push.
pub(super) fn push_finally_frame(
    ctx: &mut LoweringContext<'_, '_>,
    body: &[Stmt],
    run_on_throw: bool,
    handler_cleanup: Option<(i64, Span)>,
) -> usize {
    let depth = ctx.finally_stack.len();
    let loop_depth = ctx.loop_stack.len();
    ctx.finally_stack.push(FinallyFrame {
        loop_depth,
        body: body.to_vec(),
        run_on_throw,
        handler_cleanup,
    });
    depth
}

/// Removes a finalizer when the protected body fell through normally.
pub(super) fn pop_finally_frame_if_active(ctx: &mut LoweringContext<'_, '_>, depth: usize) {
    if ctx.finally_stack.len() > depth {
        ctx.finally_stack.pop();
    }
}
