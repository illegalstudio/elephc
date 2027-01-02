//! Purpose:
//! Gives anonymous classes the name PHP code observes: `class@anonymous`, a NUL byte, then the
//! declaring file and line.
//!
//! Called from:
//! - `crate::ir_lower::program::lower()`, before any class metadata is copied into the module.
//!
//! Key details:
//! - Only programs that use the reflection prelude are renamed; elsewhere the compiled
//!   `class@anonymous#N` symbol stays visible.
//! - The base is the parent class or the first interface when there is one, as in PHP.

use std::path::Path;

use crate::parser::ast::{Program, Stmt, StmtKind};
use crate::span::Span;
use crate::types::CheckResult;

/// Returns `check` with its anonymous classes named, or `None` when there is nothing to name.
pub(super) fn apply(program: &Program, check: &CheckResult, entry: Option<&Path>) -> Option<CheckResult> {
    if !crate::reflection_prelude::active() {
        return None;
    }
    let mut declared = Vec::new();
    collect(program, &mut declared);
    if declared.is_empty() {
        return None;
    }
    let mut check = check.clone();
    for (index, (class, span)) in declared.into_iter().enumerate() {
        let Some(info) = check.classes.get_mut(&class) else { continue };
        let base = info
            .parent
            .as_deref()
            .or_else(|| info.declared_interfaces.first().map(String::as_str))
            .unwrap_or("class")
            .trim_start_matches('\\');
        let file = crate::source::canonical_span_source_path(span)
            .or_else(|| entry.map(crate::source::canonical_source_path))
            .unwrap_or_default();
        info.php_name = Some(format!("{base}@anonymous\0{file}:{}${index:x}", span.line));
        info.owns_php_name = true;
    }
    Some(check)
}

/// Collects anonymous class declarations with their positions.
fn collect(program: &[Stmt], out: &mut Vec<(String, Span)>) {
    for stmt in program {
        match &stmt.kind {
            StmtKind::ClassDecl { name, .. } if crate::parser::is_anonymous_class_name(name) => {
                out.push((name.clone(), stmt.span));
            }
            StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body)
            | StmtKind::IncludeOnceGuard { body, .. } => collect(body, out),
            _ => {}
        }
    }
}
