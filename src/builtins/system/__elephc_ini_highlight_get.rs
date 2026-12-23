//! Purpose:
//! Home of the internal `__elephc_ini_highlight_get` builtin: reads a `highlight.*` directive
//! for the injected `ini_get()` and `ini_get_all()` wrappers.
//!
//! Called from:
//! - The shared ini prelude (`crate::shared_ini_prelude`).
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - The directive is an index into `crate::codegen_support::HIGHLIGHT_DIRECTIVES`:
//!   0 `highlight.comment`, 1 `highlight.default`, 2 `highlight.html`, 3 `highlight.keyword`,
//!   4 `highlight.string`.
//! - Answers the text last stored by `ini_set()`, else the startup text from `--ini` /
//!   `elephc.toml` or php's default colour.

builtin! {
    contract: "__elephc_ini_highlight_get",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcIniHighlightGet,
    ),
}
