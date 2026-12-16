//! Purpose:
//! Home of the internal `__elephc_set_display_errors` builtin: installs the live
//! `display_errors` mode the diagnostic writer reads.
//!
//! Called from:
//! - The injected `ini_set('display_errors', …)` wrapper after the Core INI engine has
//!   accepted the new value.
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - The lowering writes `_rt_display_errors`, so it carries `WRITES_GLOBAL`; the optimizer
//!   must never fold two calls together or drop one whose result is discarded.
//! - The mode is php's own: `0` disables the display copy, `1` renders through the output
//!   layer, and `2` sends it to stderr.

builtin! {
    contract: "__elephc_set_display_errors",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcSetDisplayErrors,
    ),
}
