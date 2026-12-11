//! Purpose:
//! Home of the internal `__elephc_tick` builtin, the tick counter of `declare(ticks=N)` code.
//!
//! Called from:
//! - `crate::builtins::system` during builtin inventory collection.
//! - The calls `elephc_chopper::syntax::parser::ticks` inserts after each tickable statement.
//!
//! Key details:
//! - Every call counts one statement on the program-wide counter php-src keeps in
//!   `EG(ticks_count)`; every N it dispatches pending PCNTL signals and runs the tick
//!   functions, as `ZEND_TICKS` does.
//! - This internal function never appears in the PHP-visible function catalog.

builtin! {
    contract: "__elephc_tick",
    semantics: crate::builtins::system::core_support::core_builtin_direct_only_semantics(
        crate::ir::CoreBuiltinOp::Tick,
        lower,
        "__elephc_tick() cannot be called through a run-time function name or a first-class callable",
    ),
}

/// Lowers the tick counter through its typed EIR selector.
fn lower(
    ctx: &mut dyn crate::builtins::semantics::BuiltinLoweringContext,
    call: &crate::builtins::semantics::NormalizedBuiltinCall<'_>,
) -> Result<
    crate::builtins::semantics::LoweredBuiltinValue,
    crate::builtins::semantics::BuiltinLoweringError,
> {
    crate::builtins::system::core_support::lower_core_builtin(ctx, call, crate::ir::CoreBuiltinOp::Tick)
}
