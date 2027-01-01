//! Purpose:
//! Home of the internal `__elephc_set_error_ini` builtin: installs the live `html_errors`,
//! `log_errors` or `error_log` value the runtime error emitter reads.
//!
//! Called from:
//! - The injected `ini_set()`/`ini_restore()` wrappers after the Core INI engine accepted
//!   the change (`shared_ini_prelude.rs`).
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - `which` selects the directive: 0 html_errors and 1 log_errors take `flag`, 2 error_log
//!   takes `text`. The lowering writes runtime globals, so it carries `WRITES_GLOBAL`.

builtin! {
    contract: "__elephc_set_error_ini",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcSetErrorIni,
    ),
}
