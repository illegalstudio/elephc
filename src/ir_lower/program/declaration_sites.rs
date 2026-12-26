//! Purpose:
//! Records where the program declares each function and method, for the errors PHP places at
//! a declaration.
//!
//! Called from:
//! - `crate::ir_lower::program` when it fills the module's metadata.
//!
//! Key details:
//! - Keys are lowercase (`name` or `class::method`), the spelling eval registration uses.
//! - An inherited method is recorded under the child class with its declaring class's site.
//! - Declarations without a physical file, such as injected preludes, are left out.

use std::collections::HashMap;
use std::path::Path;

use crate::parser::ast::{Program, Stmt, StmtKind};
use crate::span::Span;
use crate::types::CheckResult;

/// Collects the file and line of every function and method declaration of the program.
pub(super) fn collect(
    program: &Program,
    check_result: &CheckResult,
    main_path: Option<&str>,
) -> HashMap<String, (String, u32)> {
    let mut sites = HashMap::new();
    collect_functions(program, main_path, &mut sites);
    for (class_name, info) in &check_result.classes {
        let inherited = [
            (&info.methods, &info.method_declaring_classes),
            (&info.static_methods, &info.static_method_declaring_classes),
        ];
        for (methods, declaring_classes) in inherited {
            for method in methods.keys() {
                let declaring = declaring_classes.get(method).unwrap_or(class_name);
                let site = check_result.classes.get(declaring).and_then(|declaring| {
                    declaring
                        .method_decls
                        .iter()
                        .find(|decl| decl.name.eq_ignore_ascii_case(method))
                        .and_then(|decl| site(decl.span, main_path))
                });
                if let Some(site) = site {
                    sites.insert(format!("{class_name}::{method}").to_ascii_lowercase(), site);
                }
            }
        }
    }
    sites
}

/// Records the functions declared by a statement list and the blocks inside it.
fn collect_functions(
    statements: &[Stmt],
    main_path: Option<&str>,
    sites: &mut HashMap<String, (String, u32)>,
) {
    for statement in statements {
        match &statement.kind {
            StmtKind::FunctionDecl { name, .. } => {
                if let Some(site) = site(statement.span, main_path) {
                    sites.insert(name.trim_start_matches('\\').to_ascii_lowercase(), site);
                }
            }
            StmtKind::Synthetic(body)
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::IncludeOnceGuard { body, .. } => collect_functions(body, main_path, sites),
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                collect_functions(then_body, main_path, sites);
                for (_, body) in elseif_clauses {
                    collect_functions(body, main_path, sites);
                }
                if let Some(body) = else_body {
                    collect_functions(body, main_path, sites);
                }
            }
            _ => {}
        }
    }
}

/// Returns the physical file and line of a declaration, when it has one.
fn site(span: Span, main_path: Option<&str>) -> Option<(String, u32)> {
    if span.line == 0 {
        return None;
    }
    let path = span
        .source_path()
        .map(|path| crate::source::canonical_source_path(Path::new(&path)))
        .or_else(|| main_path.map(str::to_string))?;
    Some((path, span.line))
}
