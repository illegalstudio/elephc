//! Purpose:
//! Home of the PHP `hebrev` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_hebrev` is php-src's `hebrev()` over ISO-8859-8 bytes; an omitted
//!   `$max_chars_per_line` is 0, which never wraps.

builtin! {
    contract: "hebrev",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Hebrev,
    ),
}
