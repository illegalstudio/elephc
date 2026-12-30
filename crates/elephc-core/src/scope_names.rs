//! Body-scope spelling shared by the checker, lowering and generics.
//!
//! Extracted from the root crate's `types` module so `elephc-resolver`'s
//! generics pass and `ir_lower` can spell scopes identically.

use elephc_chopper::syntax::span::Span;

/// The scope of the top-level program body.
pub const TOP_LEVEL_SCOPE: &str = "#main";

/// Reserved boundary between a body scope and one of its lexical closure scopes.
pub const CLOSURE_SCOPE_SEPARATOR: &str = "::closure@";

/// Spells the storage scope of a lexical closure declared inside `parent` at `span`.
pub fn nested_loop_storage_scope(parent: &str, span: Span) -> String {
    format!("{}{CLOSURE_SCOPE_SEPARATOR}{}:{}", parent, span.line, span.col)
}

/// Matches one body or its lexical closures without matching a similarly named body.
pub fn loop_storage_scope_is_within(scope: &str, parent: &str) -> bool {
    scope.strip_prefix(parent)
        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(CLOSURE_SCOPE_SEPARATOR))
}
