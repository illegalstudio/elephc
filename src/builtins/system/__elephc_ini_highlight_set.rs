//! Purpose:
//! Home of the internal `__elephc_ini_highlight_set` builtin: stores a `highlight.*` directive
//! for the injected `ini_set()` wrapper.
//!
//! Called from:
//! - The shared ini prelude (`crate::shared_ini_prelude`).
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - The directive is an index into `crate::codegen_support::HIGHLIGHT_DIRECTIVES`.
//! - php-src registers the directives with no handler, so every text is accepted as it is;
//!   the builtin answers the text it replaced.

builtin! {
    contract: "__elephc_ini_highlight_set",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcIniHighlightSet,
    ),
}
