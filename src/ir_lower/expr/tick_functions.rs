//! Purpose:
//! Lowers direct `register_tick_function()` and `unregister_tick_function()` calls into the
//! typed Core EIR operations behind the tick list.
//!
//! Called from:
//! - `crate::ir_lower::expr::function_calls` before generic builtin lowering.
//!
//! Key details:
//! - Registration shares `register_shutdown_function()`'s lowering: the callback, then its
//!   arguments as `call_user_func()` builds them, then validation and normalization. It yields
//!   php-src's `true`.
//! - Unregistration validates and normalizes its callback the same way and hands the borrowed
//!   descriptor to the runtime, which removes the first entry whose callable php-src's
//!   `zend_fcc_equals()` would call equal. When it had to skip a match because that tick
//!   function is running, the call raises php-src's `Error` after the removal, as
//!   `zend_llist_del_element()` keeps looking past the throwing comparison.

use super::shutdown_functions::{
    direct_callback_expr, lower_callback_registration, normalize_staged_callback,
    retire_staged_callback, stage_callback, CallbackRegistration,
};
use super::*;

/// `register_tick_function()`: appends the callback to the tick list.
const TICK_REGISTRATION: CallbackRegistration = CallbackRegistration {
    function: "register_tick_function",
    operation: crate::ir::CoreBuiltinOp::RegisterTickFunction,
    result: PhpType::Bool,
    // `zend_parse_parameters("f*")` rejects collected named arguments with its own wording.
    named_argument_error: "register_tick_function() does not accept unknown named parameters",
};

/// php-src's error for unregistering the tick function that is running.
const RUNNING_ERROR: &str = "Registered tick function cannot be unregistered while it is being executed";

/// Lowers `register_tick_function($callback, ...$args)` when the callback is a positional or
/// `callback:` named argument. A callback taken from a spread declines, and builtin lowering
/// reports it.
pub(super) fn lower_register_tick_function(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if php_symbol_key(name.trim_start_matches('\\')) != TICK_REGISTRATION.function {
        return None;
    }
    lower_callback_registration(ctx, &TICK_REGISTRATION, args, expr)
}

/// Lowers `unregister_tick_function($callback)` when the callback is its one positional or
/// `callback:` named argument. Any other shape declines to builtin lowering.
pub(super) fn lower_unregister_tick_function(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if php_symbol_key(name.trim_start_matches('\\')) != "unregister_tick_function" || args.len() != 1 {
        return None;
    }
    let callback_expr = direct_callback_expr(args)?;
    let span = expr.span;
    let staged = stage_callback(ctx, callback_expr, span);
    let descriptor = normalize_staged_callback(ctx, &staged, "unregister_tick_function", span);
    // The removed entry's destructors can throw: the descriptor, which may hold the receiver of
    // an object callback, is released on that path too.
    super::descriptor_calls::guard_owned_descriptor_callback(ctx, descriptor, span);
    let operation = crate::ir::CoreBuiltinOp::UnregisterTickFunction;
    let running = ctx.emit_value(
        Op::CoreBuiltin,
        vec![descriptor.value],
        Some(Immediate::I64(operation.as_i64())),
        PhpType::Bool,
        operation.effects(),
        Some(span),
    );
    if ctx.has_call_argument_guard(descriptor.value) {
        ctx.unguard_call_argument(descriptor.value, span);
    }
    crate::ir_lower::ownership::release_if_owned(ctx, descriptor, Some(span));
    retire_staged_callback(ctx, staged, span);
    super::array_push_spread::require(ctx, running, "Error", RUNNING_ERROR, false, span);
    Some(ctx.emit_value(
        Op::ConstNull,
        Vec::new(),
        None,
        PhpType::Void,
        Op::ConstNull.default_effects(),
        Some(span),
    ))
}
