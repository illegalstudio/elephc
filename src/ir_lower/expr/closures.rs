//! Purpose:
//! Closure lowering and eval-presence analysis.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.
//! - Class-scope closures implicitly capture the runtime called-class id so
//!   `static::` keeps late-static semantics after the enclosing method returns.

use super::*;
use crate::names::CALLED_CLASS_ID_LOCAL as CALLED_CLASS_ID_CAPTURE;
use crate::names::CLOSURE_SCOPE_LOCAL as CLOSURE_SCOPE_CAPTURE;

/// Returns whether a closure's property accesses depend on a scope that may be bound at run time.
///
/// Two shapes qualify. A body that addresses properties by a runtime name (`$o->$name`) cannot be
/// specialized per scope at compile time: the hydrator shape
/// `Closure::bind(static function ($o, $props) { foreach ($props as $n => $v) { $o->$n = $v; } },
/// null, $class)` is rebound to a class that only exists as a string at run time. And a closure
/// written outside any class that reaches a member of any object, `$this` included
/// (`static function ($o) { $o->secret = 1; }`), borrows whatever scope its `bind` names.
/// Those closures get the hidden scope capture [`CLOSURE_SCOPE_CAPTURE`], which
/// `__rt_closure_set_scope` fills in when `bind`/`bindTo` names a scope and the property-access gate
/// and the eval bridges consult.
///
/// The walk reaches closures nested in the body too, so it over-approximates (a nested closure's
/// access counts for the outer closure as well), which only costs one unused `Int` capture.
fn closure_needs_runtime_scope_capture(
    ctx: &LoweringContext<'_, '_>,
    body: &[crate::parser::ast::Stmt],
) -> bool {
    use crate::parser::ast::visit::{walk_nodes, Node};
    use crate::parser::ast::StmtKind;
    let outside_class = ctx.current_class.is_none();
    // `parent::m()` in a closure whose class has no parent can only mean the parent of the scope
    // a later bind gives it (see `lower_scoped_parent_call`).
    let parentless_class = ctx
        .current_class
        .as_ref()
        .and_then(|class| ctx.classes.get(class))
        .is_some_and(|info| info.parent.is_none());
    // Inside a class, a `$this->p` the class neither declares nor serves can only be meant for
    // the object a later `call()`/`bind()` gives the closure, and php checks its visibility
    // against THAT scope: Laravel's `Signals` reads and writes `$this->signalHandlers` through
    // `(fn () => …)->call($this->registry)`, a private property of Symfony's `SignalRegistry`.
    let foreign_this_member = |object: &Expr, property: &str| {
        matches!(object.kind, ExprKind::This)
            && ctx
                .current_class
                .as_ref()
                .and_then(|class| ctx.classes.get(class))
                .is_some_and(|info| {
                    info.visible_property(property).is_none()
                        && !info.methods.contains_key("__get")
                        && !info.methods.contains_key("__set")
                        && !info.allow_dynamic_properties
                })
    };
    let mut needs = false;
    walk_nodes(body, &mut |node| {
        needs |= match node {
            Node::Expr(expr) => match &expr.kind {
                ExprKind::DynamicPropertyAccess { .. }
                | ExprKind::NullsafeDynamicPropertyAccess { .. } => true,
                ExprKind::PropertyAccess { object, property }
                    if !outside_class && foreign_this_member(object, property) =>
                {
                    true
                }
                // `self::class` is the bound scope and `static::class` the bound `$this`'s class,
                // so both read what a rebind stamps into the scope capture.
                ExprKind::ClassConstant {
                    receiver: StaticReceiver::Self_ | StaticReceiver::Static,
                } => !outside_class,
                ExprKind::StaticMethodCall {
                    receiver: StaticReceiver::Parent,
                    ..
                } => parentless_class,
                // `call_user_func_array([$this, $name], ...)`: php resolves the callback from the
                // scope a later bind gives the closure, so a private method of that scope's
                // class is reachable only through the stamp.
                ExprKind::FunctionCall { name, args } => {
                    name.parts.last().is_some_and(|part| {
                        matches!(
                            php_symbol_key(part.as_str()).as_str(),
                            "call_user_func" | "call_user_func_array" | "is_callable"
                        )
                    }) && args
                        .first()
                        .is_some_and(|arg| matches!(arg.kind, ExprKind::ArrayLiteral(_)))
                }
                // `$this->p` included: outside a class the closure has no lexical scope, so a
                // `$this` member is reachable only through the scope a later bind gives it
                // (Symfony's `RedisTrait` binds `function () { return $this->options; }` to an
                // object), and without a bind php refuses a private one.
                ExprKind::PropertyAccess { .. } | ExprKind::NullsafePropertyAccess { .. } => {
                    outside_class
                }
                _ => false,
            },
            Node::Stmt(stmt) => match &stmt.kind {
                StmtKind::PropertyAssign { object, property, .. }
                    if !outside_class && foreign_this_member(object, property) =>
                {
                    true
                }
                kind => {
                    outside_class
                        && matches!(
                            kind,
                            StmtKind::PropertyAssign { .. }
                                | StmtKind::PropertyArrayPush { .. }
                                | StmtKind::PropertyArrayAssign { .. }
                                | StmtKind::PropertyRefAssign { .. }
                        )
                }
            },
        };
    });
    needs
}

/// Returns whether a closure body reads the receiver it is BOUND to without naming `$this`.
///
/// `static::class` is the class of the bound `$this`, and `parent::m()` in a closure written in a
/// parentless class forwards `$this` to the method of the bound scope's parent. Such a closure
/// needs the receiver captured so a rebind has one to fill.
fn closure_reads_bound_receiver_implicitly(
    ctx: &LoweringContext<'_, '_>,
    body: &[crate::parser::ast::Stmt],
) -> bool {
    use crate::parser::ast::visit::{walk_nodes, Node};
    let Some(info) = ctx
        .local_slots
        .contains_key("this")
        .then(|| ctx.current_class.as_ref().and_then(|class| ctx.classes.get(class)))
        .flatten()
    else {
        return false;
    };
    let parentless = info.parent.is_none();
    let parent_info = info.parent.as_ref().and_then(|parent| ctx.classes.get(parent));
    let mut found = false;
    walk_nodes(body, &mut |node| {
        found |= matches!(
            node,
            Node::Expr(expr) if match &expr.kind {
                ExprKind::ClassConstant { receiver: StaticReceiver::Static } => true,
                ExprKind::StaticMethodCall { receiver: StaticReceiver::Parent, method, .. } => {
                    // `fn () => parent::push($job)` in a subclass forwards `$this` to the parent's
                    // INSTANCE method (illuminate/queue `DeferredQueue::push()`); the closure has to
                    // capture the receiver, or the call has no `this` to forward.
                    parentless
                        || parent_info.is_some_and(|parent| {
                            let key = php_symbol_key(method);
                            parent.methods.contains_key(&key)
                                && !parent.static_methods.contains_key(&key)
                        })
                }
                ExprKind::StaticMethodCall { receiver: StaticReceiver::Self_, method, .. } => {
                    let key = php_symbol_key(method);
                    info.methods.contains_key(&key) && !info.static_methods.contains_key(&key)
                }
                _ => false,
            }
        );
    });
    found
}

/// Lowers a closure expression into a callable descriptor backed by an EIR closure function.
pub(super) fn lower_closure(
    ctx: &mut LoweringContext<'_, '_>,
    params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
    variadic: Option<&str>,
    variadic_by_ref: bool,
    return_type: Option<&TypeExpr>,
    body: &[crate::parser::ast::Stmt],
    captures: &[String],
    capture_refs: &[String],
    expr: &Expr,
    is_static: bool,
) -> LoweredValue {
    lower_closure_with_context(
        ctx,
        params,
        variadic,
        variadic_by_ref,
        return_type,
        body,
        captures,
        capture_refs,
        expr,
        &[],
        None,
        None,
        is_static,
    )
}

/// Lowers a closure assigned to a local and specializes self by-reference captures as callable.
pub(crate) fn lower_closure_for_assignment(
    ctx: &mut LoweringContext<'_, '_>,
    assigned_name: &str,
    value: &Expr,
) -> Option<LoweredValue> {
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
    } = &value.kind
    else {
        return None;
    };
    if !capture_refs.iter().any(|capture| capture == assigned_name) {
        return None;
    }
    Some(lower_closure_with_context(
        ctx,
        params,
        variadic.as_deref(),
        *variadic_by_ref,
        return_type.as_ref(),
        body,
        captures,
        capture_refs,
        value,
        &[],
        None,
        Some(assigned_name),
        *is_static,
    ))
}

/// Lowers the closure literal of the `Closure::bind` by-reference specialization.
///
/// The one caller is `build_bound_closure_binding`, which knows the bound receiver's property
/// type while the closure's own `$this` is whatever the enclosing scope happened to provide.
/// Threading that type in here, rather than re-typing the finished binding, is what keeps the
/// compiled closure body, the runtime descriptor signature and the direct call site describing
/// one payload. It also forces the `$this` capture to the bind's own representation, so the body
/// is never compiled against an enclosing class the bound receiver need not be.
///
/// Returns `None` for a non-closure expression so callers can fall back to ordinary lowering.
pub(super) fn lower_bound_this_closure_literal(
    ctx: &mut LoweringContext<'_, '_>,
    closure_expr: &Expr,
    bound_result_type: &PhpType,
) -> Option<LoweredValue> {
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
    } = &closure_expr.kind
    else {
        return None;
    };
    Some(lower_closure_with_context(
        ctx,
        params,
        variadic.as_deref(),
        *variadic_by_ref,
        return_type.as_ref(),
        body,
        captures,
        capture_refs,
        closure_expr,
        &[],
        Some(bound_result_type),
        None,
        *is_static,
    ))
}

/// Lowers a closure expression, applying contextual types to unannotated parameters and, when the
/// literal is the `Closure::bind` specialization, the bind's own result type and `$this` shape.
///
/// `bound_this_context` carries the bound receiver's property type and decides two things at
/// once, because both follow from the same fact: this closure runs against the bind's receiver
/// rather than against the enclosing scope.
///
/// - The body is lowered against `return_php_type`, so a by-reference `return $this->prop` has to
///   learn the bound property's type BEFORE it is lowered. Retyping the binding afterwards would
///   leave the compiled closure, its descriptor signature and the caller disagreeing about the
///   transported payload. An explicitly declared return type always wins; the context is only a
///   default for an undeclared one.
/// - The `$this` capture is boxed to `Mixed` even inside a method. Keeping the enclosing typed
///   receiver would compile `$this->prop` against the enclosing class's slots, which the bound
///   receiver's class need not share.
pub(super) fn lower_closure_with_context(
    ctx: &mut LoweringContext<'_, '_>,
    params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
    variadic: Option<&str>,
    variadic_by_ref: bool,
    return_type: Option<&TypeExpr>,
    body: &[crate::parser::ast::Stmt],
    captures: &[String],
    capture_refs: &[String],
    expr: &Expr,
    contextual_arg_types: &[PhpType],
    bound_this_context: Option<&PhpType>,
    self_ref_callable_capture: Option<&str>,
    is_static: bool,
) -> LoweredValue {
    // A deprecated constant read in a parameter default deprecates once, whichever call
    // lowers the default; record the defaults before any of those calls is lowered.
    crate::ir_lower::initializer_reads::register_closure_defaults(
        params.iter().filter_map(|(_, _, default, _)| default.as_ref()),
        ctx.current_class.is_some(),
    );
    // PHP auto-binds `$this` to non-static closures (including arrow functions)
    // defined inside an instance method, with no `use($this)` needed. The parser
    // never lists `$this` as a capture, so thread it through the existing capture
    // machinery here: load the enclosing `this` and append it to the captures so
    // the closure body gets a `this` local. Only capture when the body actually
    // references `$this` (directly or in a nested closure) — adding an unused
    // capture would push otherwise capture-free closures through capture-only
    // runtime paths. Nested closures compose: each level captures `this` from the
    // level above.
    // A method-defined closure loads the enclosing `this`; a top-level closure
    // that uses `$this` (bound later via `Closure::bind`) gets a null `this`
    // slot the bind fills, typed `Mixed` for runtime-dispatched member access.
    let with_this;
    let captures: &[String] = if !is_static
        && !captures.iter().any(|name| name == "this")
        && (crate::types::checker::closure_body_uses_this(body)
            || closure_reads_bound_receiver_implicitly(ctx, body))
    {
        with_this = captures
            .iter()
            .cloned()
            .chain(std::iter::once("this".to_string()))
            .collect::<Vec<_>>();
        &with_this
    } else {
        captures
    };
    let body_contains_eval = body_contains_eval_call(body);
    let mut captured_values = Vec::with_capacity(captures.len());
    let mut capture_params = Vec::with_capacity(captures.len());
    let mut logical_capture_params = Vec::with_capacity(captures.len());
    let mut by_value_capture_views = Vec::with_capacity(captures.len());
    for capture in captures {
        let by_ref = capture_refs.iter().any(|name| name == capture);
        // Asked before this capture promotes the name: the promotion itself marks it ref-bound,
        // which would hide that this capture is the one that made the cell. A later capture in
        // an alternative branch (`if (..) { use (&$x) } elseif (..) { use (&$x) }`) still finds
        // the name ref-bound while its own cell is unpublished, and must promote and widen it.
        let capture_made_cell = by_ref
            && (!ctx.is_ref_bound_local(capture) || ctx.is_capture_bound_local(capture));
        let (captured, php_type) = if capture == "this" && !ctx.local_slots.contains_key("this") {
            // Top-level closure, or one written in a STATIC method: no enclosing `$this`. Start
            // with a null receiver that `Closure::bind` overwrites; `Mixed` so members dispatch
            // at runtime against the bound object's class. The null is boxed like any `Mixed`
            // capture: a raw null word read back as a cell pointer crashed
            // `isset($this) ? $this : new static()` in a closure a static method returns
            // (Carbon's `Mixin::loadMixinTrait()`).
            let null = lower_null(ctx, expr);
            (
                ctx.box_value_as_mixed(null, PhpType::Mixed, Some(expr.span)),
                PhpType::Mixed,
            )
        } else if capture == "this" && ctx.local_type("this").codegen_repr() != PhpType::Mixed {
            // Every method-defined closure can later reach `Closure::bind`, including after its
            // descriptor escapes through a handler or another runtime owner. Box `$this` to the
            // same `Mixed` representation a top-level closure uses so member access dispatches
            // against the receiver's runtime class. Signature inference still uses the enclosing
            // receiver type below, preserving the closure's source-level result contract.
            // An enclosing `$this` that is ALREADY `Mixed` (a bound closure nested in another)
            // falls through to the ordinary capture below: boxing it would emit nothing and the
            // descriptor would then consume a reference the no-op box never took.
            let enclosing = ctx.load_local("this", Some(expr.span));
            (
                ctx.box_value_as_mixed(enclosing, PhpType::Mixed, Some(expr.span)),
                PhpType::Mixed,
            )
        } else {
            // A raw by-reference variadic holds its argument array, not a cell (see
            // `is_raw_reference_variadic`). Its slot is part of the ABI, so it cannot be widened
            // to Mixed in place: promote it to a cell that keeps the array payload instead.
            let raw_reference_variadic = by_ref && ctx.is_raw_reference_variadic(capture);
            let preserves_native_reference_layout = by_ref
                && ctx.is_ref_bound_local(capture)
                && ctx.local_load_php_type(capture).is_some_and(|ty|
                    crate::ir_lower::eval_reference_layouts::contains_unboxed_array(&ty));
            // Whether this name's cell, if it has one, is one only closure captures made. A name
            // that already SHARES a cell -- a by-reference `foreach` value, `$a = &$b`, a by-ref
            // parameter, `global` -- had that cell's representation fixed when it was bound, and
            // re-promoting it into a fresh `Mixed` cell detached the closure from the variable
            // it captured: every closure built in `foreach ($l as &$listener)` then saw some other
            // iteration's value (Symfony's `EventDispatcher::optimizeListeners()`), and a write
            // through it never reached the array. Asked before this capture rebinds the name.
            let capture_owned_cell =
                !ctx.is_ref_bound_local(capture) || ctx.is_capture_bound_local(capture);
            // A sibling closure that writes the same reference counts too: a reader captured
            // first would otherwise keep the raw capture-time representation the writer's
            // `Mixed` stores are then reinterpreted through (`$set(null)` read back as `0`).
            let widens_by_ref_capture = by_ref
                && capture_owned_cell
                && self_ref_callable_capture != Some(capture.as_str())
                && (body_contains_eval
                    || body_writes_local(body, capture)
                    || ctx.is_ref_capture_written_local(capture))
                && !preserves_native_reference_layout;
            let shares_existing_cell = by_ref
                && !capture_owned_cell
                && !raw_reference_variadic
                && self_ref_callable_capture != Some(capture.as_str());
            let php_type_override = if by_ref && self_ref_callable_capture == Some(capture.as_str()) {
                // Recursive call resolution is seeded separately in the closure body. The hidden
                // capture parameter must instead keep the backing cell's PHYSICAL representation:
                // a reference stored in an array, or one the body reassigns, owns a Mixed box even
                // though the recursive local is logically callable. Typed `Callable`, the body
                // stored a raw descriptor into that box -- Symfony's
                // `EventDispatcher::optimizeListeners()` (`$closure = &$this->optimized[...][]`,
                // then `($closure = $listener(...))` inside the closure) died on every request.
                Some(ctx.ref_cell_capture_storage_type(capture))
            } else if shares_existing_cell {
                Some(ctx.ref_cell_capture_storage_type(capture))
            } else if widens_by_ref_capture {
                // A PHP reference has no type: whatever the closure stores through it is what
                // the caller reads back. The cell used to carry the type the variable happened
                // to hold at CAPTURE time, so a write of any other type was reinterpreted
                // through it: `$b = 5; (function () use (&$b) { $b = null; })();` left `$b`
                // as 9223372036854775806, the raw null sentinel read as an int, and a string
                // capture came back as garbage bytes. `eval` follows the same rule because the
                // written type cannot be seen at all.
                Some(PhpType::Mixed)
            } else {
                None
            };
            if by_ref && self_ref_callable_capture == Some(capture.as_str()) {
                // The capture is created before the closure descriptor is assigned back to its
                // own variable. Give that shared cell a stable boxed ABI now, while the closure
                // body keeps the narrower callable view used for direct recursive dispatch.
                // A first assignment such as `$f = function () use (&$f) { ... };` has no
                // existing payload to promote. Seed the binding with PHP null so reference-cell
                // construction never reads an uninitialized frame word as a Mixed pointer.
                let initialized = ctx
                    .local_slots
                    .get(capture)
                    .copied()
                    .is_some_and(|slot| ctx.slot_is_initialized(slot));
                if !initialized {
                    let null = lower_boxed_null(ctx, expr);
                    ctx.store_local(capture, null, PhpType::Mixed, Some(expr.span));
                }
                ctx.promote_local_mixed_ref_cell(capture, Some(expr.span));
            } else if raw_reference_variadic {
                ctx.promote_local_ref_cell(capture, Some(expr.span));
            } else if widens_by_ref_capture {
                // Convert the existing payload before changing the slot contract. Merely
                // widening metadata first leaves a raw array, object, or string in storage that
                // `PromoteLocalRefCell` then interprets as a boxed Mixed pointer.
                //
                // A local nothing has bound yet (`use (&$acc)` of a name the enclosing body never
                // assigned) has no payload to convert: its cell must hold PHP null, which is what
                // a reference to a fresh variable reads as, not an absent receiver that
                // `$acc[] = $v` inside the closure could not vivify.
                let initialized = ctx
                    .local_slots
                    .get(capture)
                    .copied()
                    .is_some_and(|slot| ctx.slot_is_initialized(slot));
                if !initialized {
                    let null = lower_boxed_null(ctx, expr);
                    ctx.store_local(capture, null, PhpType::Mixed, Some(expr.span));
                }
                ctx.promote_local_mixed_ref_cell(capture, Some(expr.span));
            } else if by_ref && !ctx.is_ref_bound_local(capture) {
                // Keep a local cell owner independent of the descriptor's capture lease.
                ctx.promote_local_ref_cell(capture, Some(expr.span));
            }
            let captured = if by_ref {
                ctx.load_local(capture, Some(expr.span))
            } else {
                let arrow = matches!(expr.kind, ExprKind::Closure { is_arrow: true, .. });
                crate::ir_lower::local_definedness::lower_capture_read(ctx, capture, arrow, expr.span)
            };
            let php_type = php_type_override
                .unwrap_or_else(|| ctx.builder.value_php_type(captured.value));
            (captured, php_type)
        };
        let immediate = by_ref.then_some(Immediate::I64(1));
        ctx.emit_void(Op::ClosureCapture, vec![captured.value], immediate, Op::ClosureCapture.default_effects(), Some(expr.span));
        if by_ref {
            ctx.mark_ref_bound_local(capture);
            if capture_made_cell {
                ctx.mark_capture_bound_local(capture);
            }
            if ctx.value_is_owning_temporary(captured) {
                by_value_capture_views.push(captured);
            }
        } else {
            by_value_capture_views.push(captured);
        }
        captured_values.push(ClosureCapture {
            value: captured.value,
            by_ref_local: by_ref.then(|| capture.clone()),
        });
        let physical_php_type = if by_ref {
            ctx.local_reference_payload_type(capture)
        } else {
            php_type.clone()
        };
        capture_params.push((capture.clone(), physical_php_type, by_ref));
        logical_capture_params.push((capture.clone(), php_type, by_ref));
    }
    if ctx.current_class.is_some()
        && (ctx.local_slots.contains_key(CALLED_CLASS_ID_CAPTURE)
            || ctx.local_slots.contains_key("this"))
        && !capture_params
            .iter()
            .any(|(name, _, _)| name == CALLED_CLASS_ID_CAPTURE)
    {
        let called_class_id = ctx.emit_value(
            Op::LoadCalledClassId,
            Vec::new(),
            None,
            PhpType::Int,
            Op::LoadCalledClassId.default_effects(),
            Some(expr.span),
        );
        ctx.emit_void(
            Op::ClosureCapture,
            vec![called_class_id.value],
            None,
            Op::ClosureCapture.default_effects(),
            Some(expr.span),
        );
        captured_values.push(ClosureCapture {
            value: called_class_id.value,
            by_ref_local: None,
        });
        capture_params.push((
            CALLED_CLASS_ID_CAPTURE.to_string(),
            PhpType::Int,
            false,
        ));
        logical_capture_params.push((
            CALLED_CLASS_ID_CAPTURE.to_string(),
            PhpType::Int,
            false,
        ));
    }
    // A closure that addresses properties by a runtime name may be rebound to a scope that is only
    // a string at run time. The scope rides along as one more capture, always the LAST one, which
    // `__rt_closure_set_scope` rewrites in a bound copy. `0` means "never rebound at run time".
    if closure_needs_runtime_scope_capture(ctx, body)
        && !capture_params
            .iter()
            .any(|(name, _, _)| name == CLOSURE_SCOPE_CAPTURE)
    {
        let unbound = lower_int_literal(ctx, 0, expr);
        ctx.emit_void(
            Op::ClosureCapture,
            vec![unbound.value],
            None,
            Op::ClosureCapture.default_effects(),
            Some(expr.span),
        );
        captured_values.push(ClosureCapture {
            value: unbound.value,
            by_ref_local: None,
        });
        capture_params.push((CLOSURE_SCOPE_CAPTURE.to_string(), PhpType::Int, false));
        logical_capture_params.push((CLOSURE_SCOPE_CAPTURE.to_string(), PhpType::Int, false));
    }
    let signature_capture_params = logical_capture_params
        .iter()
        .map(|(name, php_type, by_ref)| {
            let signature_type = if name == "this" && ctx.local_slots.contains_key("this") {
                ctx.local_type("this")
            } else {
                php_type.clone()
            };
            (name.clone(), signature_type, *by_ref)
        })
        .collect::<Vec<_>>();
    let name = ctx.next_closure_name();
    ctx.register_closure_display_name(&name, expr.span.line);
    if let Some(display) = ctx.peek_closure_display_name(&name) {
        super::scalar_param_guards::register_closure_param_lines(&display, expr.span);
    }
    let loop_storage_scope =
        crate::types::nested_loop_storage_scope(&ctx.loop_storage_scope, expr.span);
    let by_ref_return = matches!(&expr.kind, ExprKind::Closure { by_ref_return: true, .. });
    let source_is_generator = ctx.closure_generator_spans.contains(&expr.span);
    let hinted_param_types = if contextual_arg_types.is_empty() {
        crate::ir_lower::closure_param_hints::param_hints(expr.span)
    } else {
        None
    };
    let contextual_arg_types = hinted_param_types
        .as_deref()
        .unwrap_or(contextual_arg_types);
    let signature = if contextual_arg_types.is_empty() && bound_this_context.is_none() {
        function::lower_closure_function(
            ctx,
            &name,
            params,
            variadic,
            variadic_by_ref,
            return_type,
            body,
            &capture_params,
            &logical_capture_params,
            &signature_capture_params,
            self_ref_callable_capture,
            by_ref_return,
            is_static,
            loop_storage_scope,
            source_is_generator,
        )
    } else {
        function::lower_closure_function_with_context(
            ctx,
            &name,
            params,
            variadic,
            variadic_by_ref,
            return_type,
            body,
            &capture_params,
            &logical_capture_params,
            &signature_capture_params,
            contextual_arg_types,
            bound_this_context,
            self_ref_callable_capture,
            by_ref_return,
            is_static,
            loop_storage_scope,
            source_is_generator,
        )
    };
    ctx.set_closure_origin(&name, expr.span);
    let data = ctx.intern_string(&name);
    let return_alias = crate::types::summarize_callable_return_alias(
        params
            .iter()
            .map(|(name, hint, _, by_ref)| (name.as_str(), hint.as_ref(), *by_ref)),
        variadic,
        by_ref_return,
        // Closures keep the conservative summary.
        None,
        params.iter().any(|(_, _, _, by_ref)| *by_ref) || variadic_by_ref,
        body,
    );
    let closure_operands = captured_values
        .iter()
        .map(|capture| capture.value)
        .collect::<Vec<_>>();
    ctx.set_pending_static_callable_result(StaticCallableBinding::Closure {
        name,
        signature,
        captures: captured_values,
        return_alias,
        loop_guarded: false,
        numeric_loop_guarded: false,
    });
    let closure = ctx.emit_value(
        Op::ClosureNew,
        closure_operands,
        Some(Immediate::Data(data)),
        PhpType::Callable,
        Op::ClosureNew.default_effects(),
        Some(expr.span),
    );
    // A later store can widen a captured local to Mixed, making its narrower load an owned
    // unbox. Retire that view after the descriptor retains it. Ownership finalization prunes
    // borrowed-load releases, and explicit releases prevent ClosureNew from stealing a view.
    for view in by_value_capture_views {
        crate::ir_lower::ownership::release_if_owned(ctx, view, Some(expr.span));
    }
    if let Some(capture) = self_ref_callable_capture {
        ctx.set_local_logical_type(capture, PhpType::Callable);
    }
    closure
}

/// Returns true when `body` can STORE into the local named `name`.
///
/// Drives whether a by-reference capture's cell is widened to `Mixed`. The cell has to be able
/// to hold anything the closure stores through it, because a PHP reference has no type; a
/// capture the body only READS keeps its exact type, which is what stops the widening from
/// pushing unrelated locals into `Mixed`.
///
/// CONSERVATIVE BY CONSTRUCTION. Every shape this cannot rule out answers true, and both matches
/// below are exhaustive with no wildcard arm, so a new AST node is a compile error here rather
/// than a silent "not written". That polarity is the whole point: a missed write leaves the cell
/// narrowly typed and silently reinterprets whatever is stored through it — the exact defect
/// this gate exists to prevent — while a spurious true only widens a cell that did not need it.
pub(crate) fn body_writes_local(body: &[Stmt], name: &str) -> bool {
    body.iter().any(|stmt| stmt_writes_local(stmt, name))
}

/// Returns true when a statement can store into the local named `name`.
fn stmt_writes_local(stmt: &Stmt, name: &str) -> bool {
    match &stmt.kind {
        // Direct stores to the bare name.
        StmtKind::Assign { name: target, value } | StmtKind::TypedAssign { name: target, value, .. } => {
            target == name || expr_writes_local(value, name)
        }
        StmtKind::ArrayAssign { array, index, value } => {
            array == name || expr_writes_local(index, name) || expr_writes_local(value, name)
        }
        StmtKind::ArrayPush { array, value } => array == name || expr_writes_local(value, name),
        StmtKind::ListUnpack { vars, value } => {
            vars.iter().any(|var| var == name) || expr_writes_local(value, name)
        }
        StmtKind::StaticVar { name: target, init } => target == name || expr_writes_local(init, name),
        StmtKind::Global { vars } => vars.iter().any(|var| var == name),
        // `$name = &$x` rebinds the name; `$x = &$name` aliases it, and the alias can be stored
        // through afterwards, so either side counts.
        StmtKind::RefAssign { target, source } => {
            target == name || expr_is_variable(source, name) || expr_writes_local(source, name)
        }
        StmtKind::Foreach { array, key_var, value_var, body, .. } => {
            value_var == name
                || key_var.as_deref() == Some(name)
                || expr_writes_local(array, name)
                || body_writes_local(body, name)
        }

        // Pure recursion: these carry expressions or bodies but do not name a local themselves.
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. } => expr_writes_local(expr, name),
        StmtKind::Return(expr) => expr.as_ref().is_some_and(|expr| expr_writes_local(expr, name)),
        StmtKind::StaticPropertyArrayAssign { index, value, .. }
        | StmtKind::PropertyArrayAssign { index, value, .. } => {
            expr_writes_local(index, name) || expr_writes_local(value, name)
        }
        StmtKind::StaticPropertyElementRefAssign { index, source, .. } => {
            expr_writes_local(index, name)
                || expr_is_variable(source, name)
                || expr_writes_local(source, name)
        }
        StmtKind::DynamicStaticPropertyWrite {
            property,
            index,
            value,
            ..
        } => {
            expr_writes_local(property, name)
                || index
                    .as_ref()
                    .is_some_and(|index| expr_writes_local(index, name))
                || expr_writes_local(value, name)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_writes_local(target, name) || expr_writes_local(value, name)
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            expr_writes_local(object, name) || expr_writes_local(value, name)
        }
        StmtKind::PropertyRefAssign { object, source, .. } => {
            expr_writes_local(object, name)
                || expr_is_variable(source, name)
                || expr_writes_local(source, name)
        }
        StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
            expr_writes_local(condition, name)
                || body_writes_local(then_body, name)
                || elseif_clauses.iter().any(|(condition, body)| {
                    expr_writes_local(condition, name) || body_writes_local(body, name)
                })
                || else_body.as_ref().is_some_and(|body| body_writes_local(body, name))
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            body_writes_local(then_body, name)
                || else_body.as_ref().is_some_and(|body| body_writes_local(body, name))
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            expr_writes_local(condition, name) || body_writes_local(body, name)
        }
        StmtKind::For { init, condition, update, body } => {
            init.as_deref().is_some_and(|stmt| stmt_writes_local(stmt, name))
                || condition.as_ref().is_some_and(|expr| expr_writes_local(expr, name))
                || update.as_deref().is_some_and(|stmt| stmt_writes_local(stmt, name))
                || body_writes_local(body, name)
        }
        StmtKind::Switch { subject, cases, default } => {
            expr_writes_local(subject, name)
                || cases.iter().any(|(patterns, body)| {
                    patterns.iter().any(|pattern| expr_writes_local(pattern, name))
                        || body_writes_local(body, name)
                })
                || default.as_ref().is_some_and(|body| body_writes_local(body, name))
        }
        StmtKind::Include { path, .. } => expr_writes_local(path, name),
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => body_writes_local(body, name),
        StmtKind::Try { try_body, catches, finally_body } => {
            body_writes_local(try_body, name)
                || catches.iter().any(|catch_clause| body_writes_local(&catch_clause.body, name))
                || finally_body.as_ref().is_some_and(|body| body_writes_local(body, name))
        }

        // A nested function or class body has its own scope: the enclosing local is not visible
        // there unless it is captured, which `ExprKind::Closure` handles on the expression side.
        StmtKind::FunctionDecl { .. }
        | StmtKind::ClassDecl { .. }
        | StmtKind::TraitDecl { .. }
        | StmtKind::InterfaceDecl { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ClassLikeActivate { .. }
        | StmtKind::ExternGlobalDecl { .. } => false,
    }
}

/// Returns true when an expression can store into the local named `name`.
pub(crate) fn expr_writes_local(expr: &Expr, name: &str) -> bool {
    match &expr.kind {
        ExprKind::Runtime(_) => true,
        ExprKind::Reference(inner) => expr_writes_local(inner, name),
        ExprKind::Assignment { target, value, result_target, prelude, .. } => {
            expr_is_variable(target, name)
                || expr_writes_local(target, name)
                || expr_writes_local(value, name)
                || result_target.as_ref().is_some_and(|target| expr_writes_local(target, name))
                || body_writes_local(prelude, name)
        }
        ExprKind::PreIncrement(target)
        | ExprKind::PostIncrement(target)
        | ExprKind::PreDecrement(target)
        | ExprKind::PostDecrement(target) => target == name,
        // A nested closure that takes the same name BY REFERENCE can store through it from
        // anywhere, including after this one returns.
        ExprKind::Closure { params, body, capture_refs, .. } => {
            capture_refs.iter().any(|capture| capture == name)
                || params
                    .iter()
                    .any(|(_, _, default, _)| default.as_ref().is_some_and(|default| expr_writes_local(default, name)))
                || body_writes_local(body, name)
        }

        // Calls: a bare `$name` argument binds to a by-reference parameter for some callees and
        // not others. A BUILTIN says which in its registry entry, so `substr($s, $i)` does not
        // count as writing `$s`; anything this walk cannot resolve does count.
        ExprKind::FunctionCall { name: callee, args } => {
            call_args_write_local(Some(callee.as_str()), args, name)
        }
        ExprKind::ClosureCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. } => call_args_write_local(None, args, name),
        ExprKind::ExprCall { callee, args } => {
            expr_writes_local(callee, name) || call_args_write_local(None, args, name)
        }
        ExprKind::NewDynamic { name_expr, args } => {
            expr_writes_local(name_expr, name) || call_args_write_local(None, args, name)
        }
        ExprKind::NewDynamicObject { class_name, args, .. } => {
            expr_writes_local(class_name, name) || call_args_write_local(None, args, name)
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_writes_local(object, name) || call_args_write_local(None, args, name)
        }
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
            expr_writes_local(object, name)
                || expr_writes_local(method, name)
                || call_args_write_local(None, args, name)
        }

        // Pure recursion.
        ExprKind::BinaryOp { left, right, .. } => {
            expr_writes_local(left, name) || expr_writes_local(right, name)
        }
        ExprKind::InstanceOf { value, target } => {
            expr_writes_local(value, name) || instance_of_target_writes_local(target, name)
        }
        ExprKind::ArrayReference(inner) => {
            expr_is_variable(inner, name) || expr_writes_local(inner, name)
        }
        ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::Clone(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::BufferNew { len: inner, .. }
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::YieldFrom(inner) => expr_writes_local(inner, name),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::Pipe { value, callable: default }
        | ExprKind::ArrayAccess { array: value, index: default } => {
            expr_writes_local(value, name) || expr_writes_local(default, name)
        }
        ExprKind::ArrayLiteral(items) => items.iter().any(|item| expr_writes_local(item, name)),
        ExprKind::ArrayLiteralAssoc(entries) => entries
            .iter()
            .any(|(key, value)| expr_writes_local(key, name) || expr_writes_local(value, name)),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(|expr| expr_writes_local(expr, name)),
        ExprKind::Match { subject, arms, default } => {
            expr_writes_local(subject, name)
                || arms.iter().any(|(patterns, value)| {
                    patterns.iter().any(|pattern| expr_writes_local(pattern, name))
                        || expr_writes_local(value, name)
                })
                || default.as_ref().is_some_and(|default| expr_writes_local(default, name))
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            expr_writes_local(condition, name)
                || expr_writes_local(then_expr, name)
                || expr_writes_local(else_expr, name)
        }
        ExprKind::NamedArg { value, .. } => expr_writes_local(value, name),
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_writes_local(object, name),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_writes_local(object, name) || expr_writes_local(property, name)
        }
        ExprKind::DynamicStaticPropertyAccess { property, .. } => {
            expr_writes_local(property, name)
        }
        ExprKind::DynamicScopedConstantAccess { receiver, .. } => {
            expr_writes_local(receiver, name)
        }
        ExprKind::FirstClassCallable(target) => callable_target_writes_local(target, name),
        ExprKind::Yield { key, value } => {
            key.as_ref().is_some_and(|key| expr_writes_local(key, name))
                || value.as_ref().is_some_and(|value| expr_writes_local(value, name))
        }
        ExprKind::IncludeValue { path, .. } => expr_writes_local(path, name),

        // Leaves. A bare `Variable` READ is the case this whole gate exists to spare.
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::ConstRef(_)
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::This
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_) => false,
    }
}

/// Returns true when a call can store into the local `name` through its arguments.
///
/// A bare `$name` argument is a write only where the callee takes that parameter BY REFERENCE.
/// `callee` names a plain function whose builtin registry entry settles it per position; `None`
/// — a method, a closure, a dynamic target, or a user function the registry does not carry —
/// leaves it unsettled, and unsettled counts as a write.
///
/// Resolving this matters beyond precision. Counting every bare argument as a write widened
/// `$subject` in the synthetic `RegexIterator` body, whose closure only ever passes it to
/// `substr()`, and the `preg_replace_callback` lowering then refused the now-`Mixed` subject —
/// eleven SPL tests failing on a program that had been compiling.
fn call_args_write_local(callee: Option<&str>, args: &[Expr], name: &str) -> bool {
    let ref_params = callee
        .and_then(crate::builtins::registry::lookup)
        .map(|def| def.ref_params.as_slice());
    args.iter().enumerate().any(|(index, arg)| {
        if expr_writes_local(arg, name) {
            return true;
        }
        let passes_bare_local = expr_is_variable(arg, name)
            || matches!(&arg.kind, ExprKind::NamedArg { value, .. } if expr_is_variable(value, name));
        if !passes_bare_local {
            return false;
        }
        match ref_params {
            // A named argument does not sit at its positional index, so its parameter is not
            // identified here; treat it the same way as an unresolved callee.
            Some(_) if matches!(&arg.kind, ExprKind::NamedArg { .. }) => true,
            Some(flags) => flags.get(index).copied().unwrap_or(false),
            None => true,
        }
    })
}

/// Returns true when `expr` is exactly the bare local `name`.
fn expr_is_variable(expr: &Expr, name: &str) -> bool {
    matches!(&expr.kind, ExprKind::Variable(variable) if variable == name)
}

/// Returns true when an `instanceof` target can store into the local named `name`.
fn instance_of_target_writes_local(target: &InstanceOfTarget, name: &str) -> bool {
    match target {
        InstanceOfTarget::Name(_) => false,
        InstanceOfTarget::Generic(_) => false,
        InstanceOfTarget::Expr(expr) => expr_writes_local(expr, name),
    }
}

/// Returns true when a first-class callable target can store into the local named `name`.
fn callable_target_writes_local(target: &CallableTarget, name: &str) -> bool {
    match target {
        CallableTarget::Function(_) | CallableTarget::StaticMethod { .. } => false,
        CallableTarget::Method { object, .. } => expr_writes_local(object, name),
    }
}

/// Returns true when a statement body contains an `eval(...)` call.
pub(crate) fn body_contains_eval_call(body: &[Stmt]) -> bool {
    body.iter().any(stmt_contains_eval_call)
}

/// Returns true when a statement or nested statement body contains an `eval(...)` call.
pub(super) fn stmt_contains_eval_call(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. }
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. } => expr_contains_eval_call(expr),
        StmtKind::Return(expr) => expr.as_ref().is_some_and(expr_contains_eval_call),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. }
        | StmtKind::PropertyArrayAssign { index, value, .. } => {
            expr_contains_eval_call(index) || expr_contains_eval_call(value)
        }
        StmtKind::StaticPropertyElementRefAssign { index, source, .. } => {
            expr_contains_eval_call(index) || expr_contains_eval_call(source)
        }
        StmtKind::DynamicStaticPropertyWrite {
            property,
            index,
            value,
            ..
        } => {
            expr_contains_eval_call(property)
                || index.as_ref().is_some_and(expr_contains_eval_call)
                || expr_contains_eval_call(value)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_contains_eval_call(target) || expr_contains_eval_call(value)
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyRefAssign { object, source: value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            expr_contains_eval_call(object) || expr_contains_eval_call(value)
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_contains_eval_call(condition)
                || body_contains_eval_call(then_body)
                || elseif_clauses.iter().any(|(condition, body)| {
                    expr_contains_eval_call(condition) || body_contains_eval_call(body)
                })
                || else_body.as_ref().is_some_and(|body| body_contains_eval_call(body))
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            body_contains_eval_call(then_body)
                || else_body.as_ref().is_some_and(|body| body_contains_eval_call(body))
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            expr_contains_eval_call(condition) || body_contains_eval_call(body)
        }
        StmtKind::For { init, condition, update, body } => {
            init.as_deref().is_some_and(stmt_contains_eval_call)
                || condition.as_ref().is_some_and(expr_contains_eval_call)
                || update.as_deref().is_some_and(stmt_contains_eval_call)
                || body_contains_eval_call(body)
        }
        StmtKind::Foreach { array, body, .. } => {
            expr_contains_eval_call(array) || body_contains_eval_call(body)
        }
        StmtKind::Switch { subject, cases, default } => {
            expr_contains_eval_call(subject)
                || cases.iter().any(|(patterns, body)| {
                    patterns.iter().any(expr_contains_eval_call) || body_contains_eval_call(body)
                })
                || default.as_ref().is_some_and(|body| body_contains_eval_call(body))
        }
        // A resolver-preserved include/require executes through Magician and may declare PHP
        // functions even when its path expression contains no literal `eval()` call.
        StmtKind::Include { .. } => true,
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => body_contains_eval_call(body),
        StmtKind::FunctionDecl { params, body, .. } => {
            params
                .iter()
                .any(|(_, _, default, _)| default.as_ref().is_some_and(expr_contains_eval_call))
                || body_contains_eval_call(body)
        }
        StmtKind::ClassDecl { properties, methods, constants, .. }
        | StmtKind::TraitDecl { properties, methods, constants, .. }
        | StmtKind::InterfaceDecl { properties, methods, constants, .. } => {
            properties.iter().any(|property| {
                property.default.as_ref().is_some_and(expr_contains_eval_call)
            }) || constants
                .iter()
                .any(|constant| expr_contains_eval_call(&constant.value))
                || methods.iter().any(|method| {
                    method.params.iter().any(|(_, _, default, _)| {
                        default.as_ref().is_some_and(expr_contains_eval_call)
                    }) || body_contains_eval_call(&method.body)
                })
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            body_contains_eval_call(try_body)
                || catches.iter().any(|catch_clause| body_contains_eval_call(&catch_clause.body))
                || finally_body.as_ref().is_some_and(|body| body_contains_eval_call(body))
        }
        StmtKind::EnumDecl { cases, .. } => cases
            .iter()
            .any(|case| case.value.as_ref().is_some_and(expr_contains_eval_call)),
        StmtKind::RefAssign { .. }
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::Global { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ClassLikeActivate { .. }
        | StmtKind::ExternGlobalDecl { .. } => false,
    }
}

/// Returns true when an expression contains an `eval(...)` call.
pub(crate) fn expr_contains_eval_call(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Runtime(runtime) => runtime.exprs().any(expr_contains_eval_call),
        ExprKind::Reference(inner) => expr_contains_eval_call(inner),
        ExprKind::FunctionCall { name, args } => {
            is_eval_call_name(name)
                || name.as_str() == crate::names::DYNAMIC_INCLUDE_FUNCTION
                || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::BinaryOp { left, right, .. } => {
            expr_contains_eval_call(left) || expr_contains_eval_call(right)
        }
        ExprKind::InstanceOf { value, target } => {
            expr_contains_eval_call(value) || instance_of_target_contains_eval_call(target)
        }
        ExprKind::Negate(expr)
        | ExprKind::ArrayReference(expr)
        | ExprKind::Not(expr)
        | ExprKind::BitNot(expr)
        | ExprKind::Throw(expr)
        | ExprKind::Clone(expr)
        | ExprKind::ErrorSuppress(expr)
        | ExprKind::Print(expr)
        | ExprKind::Spread(expr)
        | ExprKind::Cast { expr, .. }
        | ExprKind::PtrCast { expr, .. }
        | ExprKind::BufferNew { len: expr, .. }
        | ExprKind::ObjectClassName { object: expr }
        | ExprKind::YieldFrom(expr) => expr_contains_eval_call(expr),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::Pipe { value, callable: default }
        | ExprKind::ArrayAccess { array: value, index: default } => {
            expr_contains_eval_call(value) || expr_contains_eval_call(default)
        }
        ExprKind::Assignment { target, value, result_target, prelude, .. } => {
            expr_contains_eval_call(target)
                || expr_contains_eval_call(value)
                || result_target.as_ref().is_some_and(|target| expr_contains_eval_call(target))
                || body_contains_eval_call(prelude)
        }
        ExprKind::ArrayLiteral(items) => items.iter().any(expr_contains_eval_call),
        ExprKind::ArrayLiteralAssoc(entries) => entries
            .iter()
            .any(|(key, value)| expr_contains_eval_call(key) || expr_contains_eval_call(value)),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(expr_contains_eval_call),
        ExprKind::Match { subject, arms, default } => {
            expr_contains_eval_call(subject)
                || arms.iter().any(|(patterns, value)| {
                    patterns.iter().any(expr_contains_eval_call) || expr_contains_eval_call(value)
                })
                || default.as_ref().is_some_and(|default| expr_contains_eval_call(default))
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            expr_contains_eval_call(condition)
                || expr_contains_eval_call(then_expr)
                || expr_contains_eval_call(else_expr)
        }
        ExprKind::Closure { params, body, .. } => {
            params
                .iter()
                .any(|(_, _, default, _)| default.as_ref().is_some_and(expr_contains_eval_call))
                || body_contains_eval_call(body)
        }
        ExprKind::NamedArg { value, .. } => expr_contains_eval_call(value),
        ExprKind::ClosureCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. } => args.iter().any(expr_contains_eval_call),
        ExprKind::ExprCall { callee, args } => {
            expr_contains_eval_call(callee) || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::NewDynamic { name_expr, args } => {
            expr_contains_eval_call(name_expr) || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::NewDynamicObject { class_name, args, .. } => {
            expr_contains_eval_call(class_name) || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_contains_eval_call(object),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_contains_eval_call(object) || expr_contains_eval_call(property)
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_contains_eval_call(object) || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            expr_contains_eval_call(object)
                || expr_contains_eval_call(method)
                || args.iter().any(expr_contains_eval_call)
        }
        ExprKind::FirstClassCallable(target) => callable_target_contains_eval_call(target),
        ExprKind::Yield { key, value } => {
            key.as_ref().is_some_and(|key| expr_contains_eval_call(key))
                || value.as_ref().is_some_and(|value| expr_contains_eval_call(value))
        }
        ExprKind::IncludeValue { path, .. } => expr_contains_eval_call(path),
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::ConstRef(_)
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::This
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_) => false,
        ExprKind::DynamicStaticPropertyAccess { property, .. } => {
            expr_contains_eval_call(property)
        }
        ExprKind::DynamicScopedConstantAccess { receiver, .. } => {
            expr_contains_eval_call(receiver)
        }
    }
}

/// Returns true when an `instanceof` target expression contains an `eval(...)` call.
pub(super) fn instance_of_target_contains_eval_call(target: &InstanceOfTarget) -> bool {
    match target {
        InstanceOfTarget::Name(_) => false,
        InstanceOfTarget::Generic(_) => false,
        InstanceOfTarget::Expr(expr) => expr_contains_eval_call(expr),
    }
}

/// Returns true when a first-class callable target contains an `eval(...)` call.
pub(super) fn callable_target_contains_eval_call(target: &CallableTarget) -> bool {
    match target {
        CallableTarget::Function(_) | CallableTarget::StaticMethod { .. } => false,
        CallableTarget::Method { object, .. } => expr_contains_eval_call(object),
    }
}

/// Returns true when a function call name resolves to PHP's `eval` construct.
pub(super) fn is_eval_call_name(name: &Name) -> bool {
    php_symbol_key(name.as_str().trim_start_matches('\\')) == "eval"
}
