//! Purpose:
//! PHP-visible attributes on internal PostgreSQL declarations.
//!
//! Called from:
//! - The pgsql prelude builder before declaration injection.
//!
//! Key details:
//! - The selected minor controls the deprecation attributes.

use elephc_chopper::syntax::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use elephc_core::php_version::PhpVersion;
use elephc_chopper::syntax::span::Span;
use crate::synthetic_class::{attr, e_str};

/// PHP 8.4 exposes an internal function's deprecation reason through reflection.
pub fn add_attributes(declarations: &mut [Stmt], profile: PhpVersion) {
    if profile < PhpVersion::Php84 { return; }
    for statement in declarations {
        let StmtKind::FunctionDecl { name, .. } = &statement.kind else { continue };
        let Some(deprecation) = elephc_builtin_contract::pgsql_function(name)
            .and_then(|contract| contract.deprecation)
            .filter(|deprecation| deprecation.is_active_for(profile)) else { continue };
        let mut args = Vec::new();
        if let Some(since) = deprecation.since {
            args.push(named_string("since", since.as_str()));
        }
        args.push(named_string("message", deprecation.message));
        statement.attributes.push(attr("\\Deprecated", args));
    }
}

/// Creates a named string argument for ReflectionAttribute::getArguments().
fn named_string(name: &str, value: &str) -> Expr {
    Expr::new(ExprKind::NamedArg {
        name: name.to_owned(), value: Box::new(e_str(value)),
    }, Span::synthetic())
}
