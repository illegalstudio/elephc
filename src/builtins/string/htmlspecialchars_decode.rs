//! Purpose:
//! Home of the PHP `htmlspecialchars_decode` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_htmlspecialchars_decode` decodes the named and numeric forms of the five special
//!   characters, honouring the quote and doctype bits of `$flags`.

builtin! {
    contract: "htmlspecialchars_decode",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::HtmlspecialcharsDecode,
    ),
}
