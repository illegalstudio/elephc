//! Purpose:
//! Home of the internal `__elephc_display_errors_set` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - This is an internal builtin (`internal: true`) not exposed as a PHP-visible function.
//!   The Core INI `ini_set()` / `ini_restore()` wrapper installs php's `display_errors` mode
//!   (0 off, 1 stdout, 2 stderr) in the runtime cell the diagnostic writer reads, and gets the
//!   previous mode back.

builtin! {
    contract: "__elephc_display_errors_set",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcDisplayErrorsSet,
    ),
}
