//! Purpose:
//! Routes a `--web` program's calls to `header()`, `header_remove()` and `http_response_code($code)`
//! through the web prelude's guarded helpers, which refuse once output has been sent.
//!
//! Called from:
//! - `crate::pipeline`, before the web prelude is injected (so the helpers' own calls to the real
//!   builtins stay untouched).
//!
//! Key details:
//! - php with output_buffering off (`php -n -S`) sends the response head with the first output
//!   byte; a later `header()` warns `Cannot modify header information - headers already sent by
//!   (output started at FILE:LINE)` and changes nothing. The web runtime buffers the whole
//!   response, so without the guard such a call silently succeeded.
//! - Only the plain global spellings are rewritten; `http_response_code()` without an argument is
//!   a read and stays the builtin.

use crate::names::{Name, NameKind};
use crate::parser::ast::visit::{walk_nodes_mut, NodeMut};
use crate::parser::ast::{ExprKind, Program};

/// The guarded helper for a call to builtin `callee` with `argument_count` arguments, if any.
fn helper_for(callee: &str, argument_count: usize) -> Option<&'static str> {
    match callee {
        "header" => Some("__elephc_web_header"),
        "header_remove" => Some("__elephc_web_header_remove"),
        "http_response_code" if argument_count > 0 => Some("__elephc_web_http_response_code"),
        _ => None,
    }
}

/// Renames the guarded calls in `program` to their helpers.
pub(crate) fn rewrite(program: &mut Program) {
    walk_nodes_mut(program, &mut |node| {
        let NodeMut::Expr(expr) = node else {
            return;
        };
        let ExprKind::FunctionCall { name, args } = &mut expr.kind else {
            return;
        };
        let spelled = match name.function_fallback() {
            Some(fallback) => fallback,
            None => name.as_str().trim_start_matches('\\'),
        };
        if let Some(helper) = helper_for(&spelled.to_ascii_lowercase(), args.len()) {
            *name = Name::from_parts(NameKind::FullyQualified, vec![helper.to_string()]);
        }
    });
}
