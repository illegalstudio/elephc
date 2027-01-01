//! Purpose:
//! Home of the internal `__elephc_ini_time_limit_set` builtin: moves the `max_execution_time`
//! directive for the injected `ini_set()`, `ini_alter()` and `ini_restore()` wrappers.
//!
//! Called from:
//! - The shared ini prelude (`crate::shared_ini_prelude`).
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - Stores the text as given, as php-src's `OnUpdateTimeout` does, rearms the CPU timer with
//!   its `strtol()` seconds and returns the previous text; it never refuses a value.

builtin! {
    contract: "__elephc_ini_time_limit_set",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcIniTimeLimitSet,
    ),
}
