//! Purpose:
//! Home of the internal `__elephc_set_error_log` builtin: installs the live `log_errors` flag
//! and `error_log` destination the diagnostic log sink reads.
//!
//! Called from:
//! - The injected `ini_set()` / `ini_restore()` wrappers after the Core INI engine has accepted a
//!   new `log_errors` or `error_log` value.
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - The lowering writes `_rt_log_errors` and the `_rt_error_log_*` words, so it carries
//!   `WRITES_GLOBAL`; the optimizer must never fold two calls together or drop one.
//! - `enabled` is already php's boolean parse of the directive (`on`/`yes`/`true`/a non-zero
//!   number); `path` is the raw `error_log` string (empty: the process stderr, `syslog`: the
//!   system log, anything else: an append-only file).

builtin! {
    contract: "__elephc_set_error_log",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcSetErrorLog,
    ),
}
