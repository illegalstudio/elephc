//! Purpose:
//! Rejects a function, method, closure or file scope that declares one static variable twice,
//! as PHP does since 8.3.
//!
//! Called from:
//! - `crate::goto_lowering::GotoLowering::lower_scope()` for every scope of a file.
//!
//! Key details:
//! - A static belongs to the same scope a label does, and the rule is also per physical file:
//!   an included file keeps its own statics, so it must be checked before includes are spliced.
//! - PHP reports the second declaration even in unreachable code or after an `unset`.

use std::collections::HashSet;

use crate::errors::CompileError;
use crate::parser::ast::{Stmt, StmtKind};

use super::plan::child_blocks;

/// Returns one error per repeated `static $name` declaration of the scope that owns `body`.
pub(super) fn duplicate_static_errors(body: &[Stmt]) -> Vec<CompileError> {
    let mut errors = Vec::new();
    collect(body, &mut HashSet::new(), &mut errors);
    errors
}

/// Records the statics of one statement list, then of the lists nested in the same scope.
fn collect<'a>(stmts: &'a [Stmt], seen: &mut HashSet<&'a str>, errors: &mut Vec<CompileError>) {
    for stmt in stmts {
        if let StmtKind::StaticVar { name, .. } = &stmt.kind {
            if !seen.insert(name) {
                errors.push(CompileError::new(
                    stmt.span,
                    &format!("Duplicate declaration of static variable ${name}"),
                ));
            }
        }
        for (_, block) in child_blocks(&stmt.kind) {
            collect(block, seen, errors);
        }
    }
}
