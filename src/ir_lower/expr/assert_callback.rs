//! Purpose:
//! Binds the `assert.callback` callback to a callable descriptor, so the runtime `assert()` can
//! call it when an assertion fails: in the scope of the code that called `assert()`, and where
//! compiled code installs it.
//!
//! Called from:
//! - `crate::ir_lower::function`, as the body of an `assert_resolvers` resolver.
//! - `crate::ir_lower::expr::function_calls::lower_function_call`, after a direct
//!   `assert_options()` call and after the ini wrappers' `__elephc_ini_assert_set()` calls.
//! - `crate::ir_lower::function` when `{main}` starts, for the startup `assert.callback`.
//!
//! Key details:
//! - php-src resolves the callback each time `assert()` calls it, in the scope of `assert()`'s
//!   caller. elephc resolves callables in compiled code built for one scope: `is_callable()`
//!   decides in that scope, and the descriptor `Op::NormalizeCallable` builds is bound. A value
//!   that cannot be called records php-src's `Invalid callback NAME, REASON` text instead, which
//!   `assert()` raises as an `Error`.
//! - A direct `assert()` that fails calls the resolver of its scope, which binds the callback in
//!   use (`AssertCallbackCurrent`) into the failure entry, however it was stored: a dynamic
//!   `assert_options()` call or `eval()` included.
//! - A callable wrapper's `assert()` keeps the binding the installing code made: the runtime
//!   keeps a newly stored callback pending until the code that stored it binds it, and
//!   `AssertCallbackTake` answers it once. The ini wrappers are prelude functions, so a callback
//!   `ini_set()`, `ini_alter()` or `ini_restore()` stores is bound in the wrapper's global scope,
//!   whoever calls them (#2824). A callback nothing bound is resolved by the global resolver.
//! - An error handler can throw for the `ini_set()` deprecation. php-src stores the callback
//!   anyway, so the runtime keeps that exception and `AssertCallbackSettle` rethrows it after
//!   the binding.
//! - The startup `assert.callback` is a compile-time string, bound to its own entry when
//!   `{main}` starts, in the global scope.

use super::*;

/// The functions whose direct calls can change the stored callback.
const SYNCED_FUNCTIONS: [&str; 2] = ["assert_options", "__elephc_ini_assert_set"];

/// Binds the callback a direct call to `assert_options()` or `__elephc_ini_assert_set()` may have
/// just stored, and answers the call's `result`. Other calls are left alone.
///
/// After `__elephc_ini_assert_set()` the deprecation's exception, if an error handler threw
/// one, leaves through `AssertCallbackSettle`; the result stays published in a frame slot
/// until then, so the unwinder releases it.
pub(super) fn bind_after_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    result: LoweredValue,
    span: Span,
) -> LoweredValue {
    let key = php_symbol_key(name.trim_start_matches('\\'));
    if !SYNCED_FUNCTIONS.contains(&key.as_str()) {
        return result;
    }
    let settles = key == "__elephc_ini_assert_set";
    let (result, root) = if settles {
        root_owned_call_operand(ctx, result, span)
    } else {
        (result, None)
    };
    bind_current(ctx, span);
    if !settles {
        return result;
    }
    let operation = crate::ir::CoreBuiltinOp::AssertCallbackSettle;
    ctx.emit_value(
        Op::CoreBuiltin,
        Vec::new(),
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Void,
        operation.effects(),
        Some(span),
    );
    let Some(slot) = root else {
        return result;
    };
    // The answer leaves the slot as the call's own owner again.
    let owned = crate::ir_lower::ownership::acquire_if_refcounted(ctx, result, Some(span));
    retire_owned_call_operand(ctx, slot, span);
    owned
}

/// Binds the callback stored since the last binding, if any, to the current entry.
fn bind_current(ctx: &mut LoweringContext<'_, '_>, span: Span) {
    let operation = crate::ir::CoreBuiltinOp::AssertCallbackTake;
    let taken = ctx.emit_owned_value(
        Op::CoreBuiltin,
        Vec::new(),
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Mixed,
        operation.effects(),
        Some(span),
    );
    let staged = stage(ctx, taken, span);
    let pending = lower_expr(ctx, &crate::synthetic_class::e_call(
        "is_null",
        vec![crate::synthetic_class::e_var(&staged)],
    ));
    let bind = ctx.builder.create_named_block("assert.callback.bind", Vec::new());
    let done = ctx.builder.create_named_block("assert.callback.done", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: pending.value,
        then_target: done,
        then_args: Vec::new(),
        else_target: bind,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(bind);
    bind_staged(ctx, &staged, crate::codegen_support::runtime::ASSERT_BINDING_CURRENT, span);
    ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
    ctx.builder.position_at_end(done);
    retire(ctx, &staged, span);
}

/// Binds the startup `assert.callback` when `{main}` starts, when it has a value.
pub(crate) fn bind_startup(ctx: &mut LoweringContext<'_, '_>) {
    let Some(text) = crate::codegen_support::startup_assertion_texts()[4].clone() else {
        return;
    };
    if text.is_empty() {
        return;
    }
    let span = Span::synthetic();
    let value = lower_expr(ctx, &crate::synthetic_class::e_str(&text));
    let staged = stage(ctx, value, span);
    bind_staged(ctx, &staged, crate::codegen_support::runtime::ASSERT_BINDING_STARTUP, span);
    retire(ctx, &staged, span);
}

/// Binds the callback a failed `assert()` calls into the failure entry, in the scope of the
/// resolver whose body is being lowered (`crate::ir_lower::assert_resolvers`).
pub(crate) fn bind_for_failure(ctx: &mut LoweringContext<'_, '_>) {
    let span = Span::synthetic();
    let operation = crate::ir::CoreBuiltinOp::AssertCallbackCurrent;
    let current = ctx.emit_owned_value(
        Op::CoreBuiltin,
        Vec::new(),
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Mixed,
        operation.effects(),
        Some(span),
    );
    let staged = stage(ctx, current, span);
    bind_staged(ctx, &staged, crate::codegen_support::runtime::ASSERT_BINDING_FAILURE, span);
    retire(ctx, &staged, span);
}

/// Stores `value` in a fresh hidden `Mixed` local, published as an owner, and returns its name.
fn stage(ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Span) -> String {
    let name = ctx.declare_hidden_temp(PhpType::Mixed);
    super::merge_temps::store_value_into_temp(ctx, &name, PhpType::Mixed, value, span);
    let slot = ctx.local_slots[&name];
    register_owned_call_operand(ctx, slot, span);
    name
}

/// Releases a hidden local `stage` created.
fn retire(ctx: &mut LoweringContext<'_, '_>, name: &str, span: Span) {
    let slot = ctx.local_slots[name];
    retire_owned_call_operand(ctx, slot, span);
}

/// Binds the callback in the hidden local `name` to the `_assert_bindings` entry `which`: its
/// descriptor when `is_callable()` accepts it in this scope, else php-src's refusal text.
fn bind_staged(ctx: &mut LoweringContext<'_, '_>, name: &str, which: i64, span: Span) {
    use crate::synthetic_class::{e_call, e_concat_all, e_int, e_str, e_var};
    let value = e_var(name);
    let callable = lower_expr(ctx, &e_call("is_callable", vec![value.clone()]));
    let valid = ctx.builder.create_named_block("assert.callback.valid", Vec::new());
    let invalid = ctx.builder.create_named_block("assert.callback.invalid", Vec::new());
    let bound = ctx.builder.create_named_block("assert.callback.bound", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: callable.value,
        then_target: valid,
        then_args: Vec::new(),
        else_target: invalid,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(valid);
    let normalizable = ctx.load_local(name, Some(span));
    let descriptor = ctx.emit_owned_value(
        Op::NormalizeCallable,
        vec![normalizable.value],
        None,
        PhpType::Callable,
        Op::NormalizeCallable.default_effects(),
        Some(span),
    );
    let entry = lower_expr(ctx, &e_int(which));
    let operation = crate::ir::CoreBuiltinOp::AssertCallbackBind;
    ctx.emit_value(
        Op::CoreBuiltin,
        vec![descriptor.value, entry.value],
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Void,
        operation.effects(),
        Some(span),
    );
    crate::ir_lower::ownership::release_if_owned(ctx, descriptor, Some(span));
    ctx.builder.terminate(Terminator::Br { target: bound, args: Vec::new() });

    ctx.builder.position_at_end(invalid);
    let message = lower_expr(ctx, &e_concat_all(vec![
        e_str("Invalid callback "),
        callable_name(&value),
        e_str(", "),
        invalid_callback_reason(&value, callback_call_site_scope(ctx)),
    ]));
    let entry = lower_expr(ctx, &e_int(which));
    let operation = crate::ir::CoreBuiltinOp::AssertCallbackRefuse;
    ctx.emit_value(
        Op::CoreBuiltin,
        vec![message.value, entry.value],
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Void,
        operation.effects(),
        Some(span),
    );
    crate::ir_lower::ownership::release_if_owned(ctx, message, Some(span));
    ctx.builder.terminate(Terminator::Br { target: bound, args: Vec::new() });
    ctx.builder.position_at_end(bound);
}

/// Builds the name php-src's `zend_get_callable_name_ex()` gives a callback: a string as it is,
/// `Class::method` for a two-member array whose method is a string and whose first member a
/// class name or an object, `Array` for any other array, `Class::__invoke` for an object, and
/// the value converted to a string otherwise.
fn callable_name(value: &Expr) -> Expr {
    use crate::synthetic_class::{
        e_binop, e_call, e_cast, e_concat_all, e_index, e_int, e_str, e_ternary,
    };
    let call = |name: &str, args: Vec<Expr>| e_call(name, args);
    let member = |index: i64| e_index(value.clone(), e_int(index));
    let all = |conditions: Vec<Expr>| {
        conditions
            .into_iter()
            .reduce(|left, right| e_binop(left, BinOp::And, right))
            .expect("at least one condition")
    };
    let member_name = all(vec![
        e_binop(call("count", vec![value.clone()]), BinOp::StrictEq, e_int(2)),
        call("array_key_exists", vec![e_int(0), value.clone()]),
        call("array_key_exists", vec![e_int(1), value.clone()]),
        call("is_string", vec![member(1)]),
        e_binop(
            call("is_string", vec![member(0)]),
            BinOp::Or,
            call("is_object", vec![member(0)]),
        ),
    ]);
    let class_part = e_ternary(
        call("is_object", vec![member(0)]),
        call("get_class", vec![member(0)]),
        member(0),
    );
    let array_name = e_ternary(
        member_name,
        e_concat_all(vec![class_part, e_str("::"), member(1)]),
        e_str("Array"),
    );
    e_ternary(
        call("is_string", vec![value.clone()]),
        value.clone(),
        e_ternary(
            call("is_array", vec![value.clone()]),
            array_name,
            e_ternary(
                call("is_object", vec![value.clone()]),
                e_concat_all(vec![call("get_class", vec![value.clone()]), e_str("::__invoke")]),
                e_cast(CastType::String, value.clone()),
            ),
        ),
    )
}
