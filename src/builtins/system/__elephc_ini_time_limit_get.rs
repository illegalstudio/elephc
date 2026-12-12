//! Purpose:
//! Home of the internal `__elephc_ini_time_limit_get` builtin: reads the `max_execution_time`
//! directive for the injected `ini_get()` and `ini_get_all()` wrappers.
//!
//! Called from:
//! - The shared ini prelude (`crate::shared_ini_prelude`).
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - Answers the text last stored by `ini_set()` or `set_time_limit()`, or the startup value
//!   from `--ini` / `elephc.toml` (`0` by default).

builtin! {
    contract: "__elephc_ini_time_limit_get",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcIniTimeLimitGet,
    ),
}
