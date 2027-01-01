//! Purpose:
//! Home of the PHP `unregister_tick_function` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - `crate::builtins::system` during builtin inventory collection.
//!
//! Key details:
//! - A direct call is intercepted during EIR lowering (`ir_lower::expr::shutdown_functions`),
//!   which validates and normalizes the callback, removes the first matching tick function and
//!   raises php-src's `Error` when the match is the tick function running now.
//! - The function is direct-only, like `register_tick_function()`.

builtin! {
    contract: "unregister_tick_function",
    semantics: crate::builtins::system::core_support::core_builtin_direct_only_semantics(
        crate::ir::CoreBuiltinOp::UnregisterTickFunction,
        lower,
        "unregister_tick_function() cannot be called through a run-time function name or a first-class callable",
    ),
}

/// Lowers this PHP Core builtin through its typed EIR selector.
fn lower(
    ctx: &mut dyn crate::builtins::semantics::BuiltinLoweringContext,
    call: &crate::builtins::semantics::NormalizedBuiltinCall<'_>,
) -> Result<
    crate::builtins::semantics::LoweredBuiltinValue,
    crate::builtins::semantics::BuiltinLoweringError,
> {
    crate::builtins::system::core_support::lower_core_builtin(
        ctx,
        call,
        crate::ir::CoreBuiltinOp::UnregisterTickFunction,
    )
}
