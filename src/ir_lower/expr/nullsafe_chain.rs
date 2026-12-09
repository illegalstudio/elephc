//! Purpose:
//! Lowers postfix chains containing PHP nullsafe member access as one lazy unit.
//! Keeps the short-circuit path separate from real null values observed later in
//! ordinary chain segments.
//!
//! Called from:
//! - `crate::ir_lower::expr::lower_expr()`.
//!
//! Key details:
//! - `?->` null receivers branch to a shared boxed-null result without lowering
//!   later array indexes, callable arguments, or method arguments.
//! - Ordinary `->` method calls on real null receivers fatal before arguments,
//!   matching PHP's observable evaluation order.

use crate::ir::{BlockId, Immediate, Op, PropertyFetchMode, Terminator};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::parser::ast::{Expr, ExprKind};
use crate::types::PhpType;
use super::nullable_method_calls::terminate_method_call_on_null;

mod local_views;

use super::{
    branch_to, callable_receiver_nullability, lower_array_access_from_value, lower_boxed_null,
    lower_dynamic_property_fetch_from_value, lower_expr,
    lower_expr_call_from_value, lower_method_call_with_receiver, lower_property_get_from_value,
    property_can_be_uninitialized,
    property_probe_needs_runtime_name_form_for_type, store_value_into_temp, take_owned_temp,
    try_static_only_method_through_receiver, value_is_definitely_null, value_is_nullable,
    refine_member_receiver,
};

/// Lowers `expr` when it is a postfix chain containing `?->`.
pub(super) fn lower(ctx: &mut LoweringContext<'_, '_>, expr: &Expr) -> Option<LoweredValue> {
    lower_with_missing_warning(ctx, expr, true)
}

/// Reports the boxed representation shared by successful and short-circuited postfix chains.
pub(in crate::ir_lower) fn result_storage_type(expr: &Expr) -> Option<PhpType> {
    flatten_nullsafe_postfix_chain(expr).map(|_| PhpType::Mixed)
}

/// Lowers a nullsafe postfix chain while configuring native array-miss warnings.
///
/// `warn_on_missing == false` is exactly php's SILENT-probe context: the chain is the left operand
/// of `??` / `??=`, or an `isset()` / `empty()` operand. The property segments below take their
/// fetch mode from it, so a chain probe answers `null` for a name php refuses instead of raising,
/// the same way the non-chain forms do.
pub(super) fn lower_with_missing_warning(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
    warn_on_missing: bool,
) -> Option<LoweredValue> {
    let chain = flatten_nullsafe_postfix_chain(expr)?;
    Some(lower_nullsafe_postfix_chain(
        ctx,
        chain,
        expr,
        warn_on_missing,
    ))
}

/// Keeps a terminal empty probe inside the complete nullsafe chain's continuation.
pub(super) fn lower_empty(ctx: &mut LoweringContext<'_, '_>, expr: &Expr) -> Option<LoweredValue> {
    let mut chain = flatten_nullsafe_postfix_chain(expr)?;
    let tail = chain.segments.pop()?;
    let (key, dimension, nullsafe, named_property) = match tail {
        PostfixSegment::Property { property, nullsafe, .. } => {
            if property.starts_with("__elephc_") { return None; }
            (Expr::new(ExprKind::StringLiteral(property.into()), expr.span),
                false, nullsafe, Some(property))
        }
        PostfixSegment::DynamicProperty { property, nullsafe, .. } => {
            (property.clone(), false, nullsafe, None)
        }
        PostfixSegment::Array { index, .. } => (index.clone(), true, false, None),
        _ => return None,
    };
    let temp = ctx.declare_hidden_temp(PhpType::Bool);
    let absent = ctx.builder.create_named_block("empty.chain.short_circuit", vec![]);
    let done = ctx.builder.create_named_block("empty.chain.done", vec![]);
    let initial = ctx.initialized_slots_snapshot();
    let mut current = Some(lower_expr(ctx, chain.base));
    for segment in chain.segments {
        let Some(value) = current.take() else { break; };
        if ctx.builder.insertion_block_is_terminated() { break; }
        current = lower_nullsafe_postfix_segment(ctx, value, segment, absent, false);
    }
    let mut present_reachable = false;
    if let Some(value) = current {
        if !ctx.builder.insertion_block_is_terminated()
            && (!nullsafe || guard_nullsafe_chain_receiver(ctx, value, absent, expr))
        {
            let result = super::native_xml_empty::lower_from_receiver(
                ctx, value, &key, dimension, named_property, expr,
            );
            store_value_into_temp(ctx, &temp, PhpType::Bool, result, expr.span);
            branch_to(ctx, done);
            present_reachable = true;
        }
    }
    let present_slots = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(absent);
    ctx.restore_initialized_slots(initial.clone());
    let result = super::emit_bool_literal(ctx, true, Some(expr.span));
    store_value_into_temp(ctx, &temp, PhpType::Bool, result, expr.span);
    branch_to(ctx, done);
    let absent_slots = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(done);
    ctx.restore_initialized_slots(super::merge_initialized_slots_for_expr(&initial,
        present_slots, present_reachable, absent_slots, true));
    Some(take_owned_temp(ctx, &temp, expr.span))
}

/// Flattened left-to-right postfix chain rooted at a base expression.
struct PostfixChain<'a> {
    base: &'a Expr,
    segments: Vec<PostfixSegment<'a>>,
}

/// One property, method, index, or callable segment in a postfix chain.
enum PostfixSegment<'a> {
    Property {
        expr: &'a Expr,
        property: &'a str,
        nullsafe: bool,
    },
    DynamicProperty {
        expr: &'a Expr,
        property: &'a Expr,
        nullsafe: bool,
    },
    Method {
        expr: &'a Expr,
        method: &'a str,
        args: &'a [Expr],
        nullsafe: bool,
    },
    DynamicMethod {
        expr: &'a Expr,
        method: &'a Expr,
        args: &'a [Expr],
        nullsafe: bool,
    },
    Array {
        expr: &'a Expr,
        index: &'a Expr,
    },
    ExprCall {
        expr: &'a Expr,
        args: &'a [Expr],
    },
}

impl PostfixSegment<'_> {
    /// Returns true for `?->` member segments that can short-circuit the chain.
    fn is_nullsafe_member(&self) -> bool {
        matches!(
            self,
            PostfixSegment::Property {
                nullsafe: true,
                ..
            } | PostfixSegment::DynamicProperty {
                nullsafe: true,
                ..
            } | PostfixSegment::Method {
                nullsafe: true,
                ..
            } | PostfixSegment::DynamicMethod {
                nullsafe: true,
                ..
            }
        )
    }
}

/// Flattens a postfix expression when any member segment uses `?->`.
fn flatten_nullsafe_postfix_chain(expr: &Expr) -> Option<PostfixChain<'_>> {
    let mut base = expr;
    let mut segments = Vec::new();

    loop {
        match &base.kind {
            ExprKind::PropertyAccess { object, property } => {
                segments.push(PostfixSegment::Property {
                    expr: base,
                    property,
                    nullsafe: false,
                });
                base = object;
            }
            ExprKind::NullsafePropertyAccess { object, property } => {
                segments.push(PostfixSegment::Property {
                    expr: base,
                    property,
                    nullsafe: true,
                });
                base = object;
            }
            ExprKind::DynamicPropertyAccess { object, property } => {
                segments.push(PostfixSegment::DynamicProperty {
                    expr: base,
                    property,
                    nullsafe: false,
                });
                base = object;
            }
            ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
                segments.push(PostfixSegment::DynamicProperty {
                    expr: base,
                    property,
                    nullsafe: true,
                });
                base = object;
            }
            ExprKind::MethodCall {
                object,
                method,
                args,
            } => {
                segments.push(PostfixSegment::Method {
                    expr: base,
                    method,
                    args,
                    nullsafe: false,
                });
                base = object;
            }
            ExprKind::NullsafeMethodCall {
                object,
                method,
                args,
            } => {
                segments.push(PostfixSegment::Method {
                    expr: base,
                    method,
                    args,
                    nullsafe: true,
                });
                base = object;
            }
            ExprKind::NullsafeDynamicMethodCall {
                object,
                method,
                args,
            } => {
                segments.push(PostfixSegment::DynamicMethod {
                    expr: base,
                    method,
                    args,
                    nullsafe: true,
                });
                base = object;
            }
            ExprKind::ArrayAccess { array, index } => {
                segments.push(PostfixSegment::Array { expr: base, index });
                base = array;
            }
            ExprKind::ExprCall { callee, args } => {
                segments.push(PostfixSegment::ExprCall { expr: base, args });
                base = callee;
            }
            _ => break,
        }
    }

    if !segments.iter().any(PostfixSegment::is_nullsafe_member) {
        return None;
    }

    segments.reverse();
    Some(PostfixChain { base, segments })
}

/// Lowers a postfix chain containing `?->` as one lazy short-circuiting unit.
fn lower_nullsafe_postfix_chain(
    ctx: &mut LoweringContext<'_, '_>,
    chain: PostfixChain<'_>,
    expr: &Expr,
    warn_on_missing: bool,
) -> LoweredValue {
    let result_type = PhpType::Mixed;
    let temp_name = ctx.declare_owned_hidden_temp(result_type.clone());
    let null_block = ctx.builder.create_named_block("nullsafe.chain.null", Vec::new());
    let done = ctx.builder.create_named_block("nullsafe.chain.done", Vec::new());
    let mut current = Some(lower_expr(ctx, chain.base));
    let mut local_views = local_views::LocalViews::new(ctx);

    for segment in chain.segments {
        let Some(value) = current.take() else {
            break;
        };
        if ctx.builder.insertion_block_is_terminated() {
            break;
        }
        local_views.observe(ctx);
        current = lower_nullsafe_postfix_segment(
            ctx,
            value,
            segment,
            null_block,
            warn_on_missing,
        );
    }
    local_views.observe(ctx);

    if let Some(value) = current {
        if !ctx.builder.insertion_block_is_terminated() {
            store_value_into_temp(ctx, &temp_name, result_type.clone(), value, expr.span);
            branch_to(ctx, done);
        }
    }

    ctx.builder.position_at_end(null_block);
    let null_value = lower_boxed_null(ctx, expr);
    store_value_into_temp(ctx, &temp_name, result_type, null_value, expr.span);
    branch_to(ctx, done);

    ctx.builder.position_at_end(done);
    local_views.publish(ctx);
    take_owned_temp(ctx, &temp_name, expr.span)
}

/// Lowers one segment of an already flattened nullsafe postfix chain.
fn lower_nullsafe_postfix_segment(
    ctx: &mut LoweringContext<'_, '_>,
    current: LoweredValue,
    segment: PostfixSegment<'_>,
    null_block: BlockId,
    warn_on_missing: bool,
) -> Option<LoweredValue> {
    match segment {
        PostfixSegment::Property {
            expr,
            property,
            nullsafe,
        } => {
            let current = refine_member_receiver(ctx, current, expr);
            if nullsafe && !guard_nullsafe_chain_receiver(ctx, current, null_block, expr) {
                return None;
            }
            // Under `??` (`warn_on_missing == false`) a typed property with no default must
            // read as null rather than raise, exactly as `isset()` reads it. The chain already
            // owns a "the answer is null" block for its nullsafe hops, so this reuses that
            // rather than building a second merge: an uninitialized slot short-circuits the
            // whole chain, which is what `$o?->p?->q ?? "d"` means.
            if !warn_on_missing
                && !guard_initialized_chain_property(ctx, current, null_block, property, expr)
            {
                return None;
            }
            // A receiver whose class is only known at run time has no compile-time visibility
            // answer, so a probe has to reach the ladder through the runtime-name form to keep
            // php's silence. Every other receiver keeps the ordinary named read.
            // A class answering undeclared names from its dynamic hash (stdClass, a class allowing
            // dynamic properties) must not warn `Undefined property` for a name nothing created.
            let dynamic_hash_receiver = !warn_on_missing
                && super::property_access::singular_object_class(
                    &ctx.builder.value_php_type(current.value),
                )
                .is_some_and(|(class, _)| {
                    crate::types::checker::builtin_stdclass::is_stdclass(class)
                        || ctx.classes.get(class).is_some_and(|info| {
                            info.allow_dynamic_properties
                                || (info.dynamic_property_hash_is_name_addressable()
                                    && info.visible_property(property).is_none())
                        })
                });
            if !warn_on_missing
                && (dynamic_hash_receiver
                    || property_probe_needs_runtime_name_form_for_type(
                        &ctx.builder.value_php_type(current.value),
                    ))
            {
                // A chain segment's value is read on (the next link) or is the `??` answer, so
                // the fetch is `??`'s: `__isset` and then `__get`.
                return Some(super::property_access::lower_property_fetch_mode_from_value(
                    ctx,
                    current,
                    property,
                    PropertyFetchMode::Coalesce,
                    expr,
                ));
            }
            Some(lower_property_get_from_value(
                ctx,
                current,
                property,
                Op::PropGet,
                expr,
            ))
        }
        PostfixSegment::DynamicProperty {
            expr,
            property,
            nullsafe,
        } => {
            let current = refine_member_receiver(ctx, current, expr);
            if nullsafe && !guard_nullsafe_chain_receiver(ctx, current, null_block, expr) {
                return None;
            }
            let mode = if warn_on_missing {
                PropertyFetchMode::Read
            } else {
                PropertyFetchMode::Coalesce
            };
            Some(lower_dynamic_property_fetch_from_value(
                ctx, current, property, mode, expr,
            ))
        }
        PostfixSegment::Method {
            expr,
            method,
            args,
            nullsafe,
        } => {
            if nullsafe {
                if !guard_nullsafe_chain_receiver(ctx, current, null_block, expr) {
                    return None;
                }
            } else if !guard_regular_method_receiver(ctx, current, method, expr) {
                return None;
            }
            // An FFI context's `new`/`type`/`cast` must use the instance helper even on the
            // nullsafe chain path; the static-only reroute cannot see the receiver's cdef.
            let method = super::method_calls::ffi_instance_method_name(ctx, current.value, method);
            // `$this->disabled?->__invoke()` reaches here as a chain segment: the null guard has
            // already run, so what is left is the closure call itself, which has no instance
            // dispatch to go through.
            if method == "__invoke"
                && callable_receiver_nullability(&ctx.builder.value_php_type(current.value))
                    .is_some()
            {
                return Some(lower_expr_call_from_value(ctx, current, args, expr));
            }
            if let Some(result) = try_static_only_method_through_receiver(
                ctx, current, method, args, expr,
            ) {
                return Some(result);
            }
            if let Some(value) =
                super::nullable_method_calls::reject_ffi_cdata_method_call(
                    ctx,
                    current,
                    Op::MethodCall,
                    expr,
                )
            {
                return Some(value);
            }
            // The null arm is split off above, so a nullable receiver is non-null here and the
            // call takes the class-id ladder a plain `->` call on it takes (see
            // `lower_nullable_regular_method_call`).
            if let Some(object_ty) =
                super::override_arity::nullable_receiver_ladder_type(ctx, current, method, args)
            {
                return Some(super::lower_call_on_unboxed_receiver(
                    ctx, current, object_ty, method, args, expr,
                ));
            }
            Some(lower_method_call_with_receiver(
                ctx,
                current,
                method,
                args,
                Op::MethodCall,
                expr,
            ))
        }
        PostfixSegment::DynamicMethod {
            expr,
            method,
            args,
            nullsafe,
        } => {
            if nullsafe && !guard_nullsafe_chain_receiver(ctx, current, null_block, expr) {
                return None;
            }
            if let Some(value) =
                super::nullable_method_calls::reject_ffi_cdata_dynamic_method_call(
                    ctx, current, method, expr,
                )
            {
                return Some(value);
            }
            Some(super::lower_dynamic_method_call_with_receiver(
                ctx, current, method, args, expr,
            ))
        }
        PostfixSegment::Array { expr, index } => {
            Some(lower_array_access_from_value(
                ctx,
                current,
                index,
                expr,
                warn_on_missing,
            ))
        }
        PostfixSegment::ExprCall { expr, args } => {
            Some(lower_expr_call_from_value(ctx, current, args, expr))
        }
    }
}

/// Branches to the chain-null block when a `?->` receiver is null.
/// Sends the chain to its null block when `property` is a typed slot that is still
/// uninitialized, instead of letting the read raise.
///
/// Always returns `true`: the divert is a CONDITIONAL branch, so the caller must go on lowering
/// the segment for the initialized path. That differs from `guard_nullsafe_chain_receiver`, which
/// returns `false` when it diverts UNCONDITIONALLY on a provably-null receiver. Only an UNTYPED
/// property is left unprobed — it is plain null from the start and keeps its exact previous
/// lowering. A default does not exempt a typed property, because `unset()` returns it to the
/// uninitialized state whatever its default.
fn guard_initialized_chain_property(
    ctx: &mut LoweringContext<'_, '_>,
    current: LoweredValue,
    null_block: BlockId,
    property: &str,
    expr: &Expr,
) -> bool {
    if !property_can_be_uninitialized(ctx, current.value, property) {
        return true;
    }
    let data = ctx.intern_string(property);
    let initialized = ctx.emit_value(
        Op::PropInitialized,
        vec![current.value],
        Some(Immediate::Data(data)),
        PhpType::Bool,
        Op::PropInitialized.default_effects(),
        Some(expr.span),
    );
    let continue_block = ctx
        .builder
        .create_named_block("nullsafe.chain.initialized", Vec::new());
    // Diverting to the chain's null block skips every later segment, including whatever would
    // have consumed this receiver — so an OWNING receiver has to be released on the way out,
    // exactly as the null-receiver guard below does. `mk()?->p?->c ?? "none"` leaked one object
    // per call without this.
    let cleanup_block = ctx
        .value_is_owning_temporary(current)
        .then(|| ctx.builder.create_named_block("nullsafe.chain.uninit_cleanup", Vec::new()));
    ctx.builder.terminate(Terminator::CondBr {
        cond: initialized.value,
        then_target: continue_block,
        then_args: Vec::new(),
        else_target: cleanup_block.unwrap_or(null_block),
        else_args: Vec::new(),
    });
    if let Some(cleanup_block) = cleanup_block {
        ctx.builder.position_at_end(cleanup_block);
        crate::ir_lower::ownership::release_if_owned(ctx, current, Some(expr.span));
        branch_to(ctx, null_block);
    }
    ctx.builder.position_at_end(continue_block);
    true
}

/// Branches null receivers to the chain exit and releases an owning temporary on that path.
fn guard_nullsafe_chain_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    current: LoweredValue,
    null_block: BlockId,
    expr: &Expr,
) -> bool {
    if value_is_definitely_null(ctx, current.value) {
        branch_to(ctx, null_block);
        return false;
    }
    // An object or callable is a POINTER, and a pointer holds null whatever the static type says.
    // `$typed[0] ?? null` over an `array<Foo>` comes out typed `Foo` -- the merge folds the null
    // default into the object representation -- and trusting that type deleted the very test the
    // `?->` was written for. MEASURED against php 8.5.10:
    //     $arr = [new U()]; array_pop($arr); ($arr[0] ?? null)?->foo();
    //     php NULL     elephc Error: Call to a member function foo() on null
    // Symfony's console reads every command's `#[AsCommand]` as
    // `($r->getAttributes(AsCommand::class)[0] ?? null)?->newInstance()`, and every command
    // without the attribute failed that way. The test costs one comparison, and only on `?->`.
    let current_repr = ctx.builder.value_php_type(current.value).codegen_repr();
    let pointer_may_be_null = matches!(current_repr, PhpType::Object(_) | PhpType::Callable);
    if !value_is_nullable(ctx, current.value)
        && !pointer_may_be_null
        && !matches!(current_repr, PhpType::Mixed | PhpType::Union(_)) {
        return true;
    }
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![current.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(expr.span),
    );
    let continue_block = ctx.builder.create_named_block("nullsafe.chain.cont", Vec::new());
    let cleanup_block = ctx
        .value_is_owning_temporary(current)
        .then(|| ctx.builder.create_named_block("nullsafe.chain.cleanup", Vec::new()));
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: cleanup_block.unwrap_or(null_block),
        then_args: Vec::new(),
        else_target: continue_block,
        else_args: Vec::new(),
    });
    if let Some(cleanup_block) = cleanup_block {
        ctx.builder.position_at_end(cleanup_block);
        crate::ir_lower::ownership::release_if_owned(ctx, current, Some(expr.span));
        branch_to(ctx, null_block);
    }
    ctx.builder.position_at_end(continue_block);
    true
}

/// Fatals before argument lowering when an ordinary method call receives null.
fn guard_regular_method_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    current: LoweredValue,
    method: &str,
    expr: &Expr,
) -> bool {
    if value_is_definitely_null(ctx, current.value) {
        terminate_method_call_on_null(ctx, method, expr.span);
        return false;
    }
    if !value_is_nullable(ctx, current.value)
        && !matches!(ctx.builder.value_php_type(current.value).codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return true;
    }
    let is_null = ctx.emit_value(
        Op::IsNull,
        vec![current.value],
        None,
        PhpType::Bool,
        Op::IsNull.default_effects(),
        Some(expr.span),
    );
    let fatal_block = ctx.builder.create_named_block("method.null.fatal", Vec::new());
    let call_block = ctx.builder.create_named_block("method.non_null.call", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_null.value,
        then_target: fatal_block,
        then_args: Vec::new(),
        else_target: call_block,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(fatal_block);
    terminate_method_call_on_null(ctx, method, expr.span);

    ctx.builder.position_at_end(call_block);
    true
}
