//! Purpose:
//! Home of the internal `__elephc_set_syslog_filter` builtin: installs the live `syslog.filter`
//! mode `syslog()` reads.
//!
//! Called from:
//! - The injected `ini_set()` and `ini_restore()` wrappers, after the Core INI engine has moved
//!   the directive.
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - The lowering writes `_rt_syslog_filter`, so it carries `WRITES_GLOBAL`; the optimizer must
//!   never drop a call whose result is discarded.
//! - The mode is php-src's `PHP_SYSLOG_FILTER_*` number: `0` all, `1` no-ctrl, `2` ascii, `3` raw.

builtin! {
    contract: "__elephc_set_syslog_filter",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcSetSyslogFilter,
    ),
}
