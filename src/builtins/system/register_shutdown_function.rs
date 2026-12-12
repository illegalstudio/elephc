//! Purpose:
//! Home of the PHP `register_shutdown_function` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - `crate::builtins::system` during builtin inventory collection.
//!
//! Key details:
//! - A direct call is intercepted during EIR lowering (`ir_lower::expr::shutdown_functions`),
//!   which normalizes the callback and builds its argument container exactly as for
//!   `call_user_func()`, so named arguments and spreads after the callback work.
//! - The runtime queue runs the callbacks at the end of the script, on `exit()`, after an
//!   uncaught exception and at the end of every `--web` request.
//! - The function is direct-only: a run-time function name or first-class callable for it has
//!   no wrapper that could build that container.

builtin! {
    contract: "register_shutdown_function",
    semantics: crate::builtins::system::core_support::core_builtin_direct_only_semantics(
        crate::ir::CoreBuiltinOp::RegisterShutdownFunction,
        lower,
        "register_shutdown_function() cannot be called through a run-time function name or a first-class callable",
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
        crate::ir::CoreBuiltinOp::RegisterShutdownFunction,
    )
}
