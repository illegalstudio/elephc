//! Purpose:
//! Routes the lookups that can see the `SID` constant to the request's value under `--web`.
//!
//! Called from:
//! - `crate::name_resolver::expressions::resolve_expr()`.
//!
//! Key details:
//! - The catalog entry is an empty string; a web request defines `SID` when its session
//!   starts. Bare reads are rewritten where `ConstRef` resolves; this file covers
//!   `constant("SID")`, `defined("SID")` and `get_defined_constants()`.

use crate::parser::ast::{Expr, ExprKind};
use crate::web_prelude::{SID_DEFINED_FUNCTION, SID_FUNCTION, SID_LISTING_FUNCTION};

use super::resolved_name;

/// Returns the replacement of one resolved builtin call, or `None` when it cannot see `SID`.
pub(super) fn rewrite_sid_lookup(function: &str, args: &[Expr], call: &Expr) -> Option<Expr> {
    let function = function.trim_start_matches('\\').to_ascii_lowercase();
    let names_sid = || match args {
        [Expr { kind: ExprKind::StringLiteral(name), .. }] => name.trim_start_matches('\\') == "SID",
        _ => false,
    };
    let at = |name: &str, args: Vec<Expr>| Expr {
        kind: ExprKind::FunctionCall { name: resolved_name(name.to_string()), args },
        span: call.span,
    };
    match function.as_str() {
        "constant" if names_sid() => Some(at(SID_FUNCTION, Vec::new())),
        "defined" if names_sid() => Some(at(SID_DEFINED_FUNCTION, Vec::new())),
        "get_defined_constants" => Some(at(
            SID_LISTING_FUNCTION,
            vec![at("get_defined_constants", args.to_vec())],
        )),
        _ => None,
    }
}
