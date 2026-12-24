//! Purpose:
//! Replaces the variable of an `include`/`require` with the static path a plain assignment bound
//! earlier in the same statement list (`$path = __DIR__.'/x.php'; require $path;`), so the
//! resolver reads the include as a literal-path one and compiles its target.
//!
//! Called from:
//! - `crate::resolver` entry and `files::parse_file()`, before discovery and resolution
//!   see a program, so both phases read the same include.
//!
//! Key details:
//! - The pin fails closed: a binding holds only across statements proven inert (plain assignments
//!   whose right-hand side runs no code). Any other statement (a call, `new`, `global`, a
//!   variable-variable or `$GLOBALS` write, `extract`, a loop, a nested include) drops every
//!   binding, because it can rewrite the variable without naming it.
//! - Statement nesting is walked (branches, loops, `try`, `switch`, function and method bodies);
//!   closure bodies inside expressions are left as written in every phase.
//! - Only a value the compiler already treats as a static path is substituted, so the rewrite
//!   never turns a run-time path into a compile-time one.

use std::path::Path;

use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};

use super::files::resolve_path;
use super::include_path::{fold_include_path, is_runtime_dynamic_include_path};
use super::state::ResolveState;

/// Rewrites `include $var` to `include <static path>` in every statement list of `stmts`, where
/// `$var` was bound by an earlier plain assignment of the same list and not touched since.
///
/// A path that names no file under `base_dir` is NOT pinned: `include $path` of a missing file is
/// a run-time warning (`require`: a run-time fatal) in php, where the literal form is refused at
/// build time, so the include stays dynamic and fails at run time like php.
pub(super) fn pin_straight_line_include_paths(stmts: &mut [Stmt], base_dir: &Path) {
    pin_list(stmts, base_dir);
    for stmt in stmts.iter_mut() {
        for body in nested_bodies(&mut stmt.kind) {
            pin_straight_line_include_paths(body, base_dir);
        }
    }
}

/// Whether the static path `value` folds to a file that exists under `base_dir`.
fn names_an_existing_file(value: &Expr, base_dir: &Path) -> bool {
    fold_include_path(value, &ResolveState::default())
        .is_ok_and(|path| resolve_path(&path, base_dir).exists())
}

/// The statement lists a statement owns directly.
fn nested_bodies(kind: &mut StmtKind) -> Vec<&mut [Stmt]> {
    let mut out: Vec<&mut [Stmt]> = Vec::new();
    match kind {
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            out.push(then_body);
            for (_, body) in elseif_clauses {
                out.push(body);
            }
            if let Some(body) = else_body {
                out.push(body);
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::Foreach { body, .. }
        | StmtKind::FunctionDecl { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => out.push(body),
        StmtKind::Synthetic(body) => out.push(body),
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                out.push(body);
            }
            if let Some(body) = default {
                out.push(body);
            }
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            out.push(try_body);
            for catch in catches {
                out.push(&mut catch.body);
            }
            if let Some(body) = finally_body {
                out.push(body);
            }
        }
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::EnumDecl { methods, .. }
        | StmtKind::InterfaceDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. } => {
            for method in methods {
                out.push(&mut method.body);
            }
        }
        _ => {}
    }
    out
}

/// Pins the includes of ONE statement list to the static path an earlier plain assignment of that
/// list bound.
///
/// Fails closed: a binding survives only across statements proven inert, i.e. plain assignments
/// to a named variable whose right-hand side holds no call, `new`, include, variable-variable or
/// other construct that could run code or write another variable by name. Every other statement
/// (and every include, which runs a file that may reassign the variable) drops all bindings.
fn pin_list(stmts: &mut [Stmt], base_dir: &Path) {
    let mut bound: Vec<(String, Expr)> = Vec::new();
    for stmt in stmts.iter_mut() {
        if let StmtKind::Include { path, .. } = &mut stmt.kind {
            if let ExprKind::Variable(name) = &path.kind {
                if let Some((_, value)) = bound.iter().find(|(bound_name, _)| bound_name == name) {
                    if names_an_existing_file(value, base_dir) {
                        *path = value.clone();
                    }
                }
            }
            // the included file runs and may rewrite any variable of this scope
            bound.clear();
            continue;
        }
        if let StmtKind::Assign { name, value } = &stmt.kind {
            if is_inert_expr(value) || is_static_path_binding(value) {
                bound.retain(|(bound_name, _)| bound_name != name);
                if !is_runtime_dynamic_include_path(value) && is_path_shaped(value) {
                    bound.push((name.clone(), value.clone()));
                }
                continue;
            }
        }
        bound.clear();
    }
}

/// Whether `expr` is a static path expression the include folder evaluates itself (literals,
/// `.` chains, constants): the folder, not run-time code, produces its value.
fn is_static_path_binding(expr: &Expr) -> bool {
    fold_include_path(expr, &ResolveState::default()).is_ok()
}

/// Whether evaluating `expr` can neither run user code nor write any variable: literals, plain
/// variable reads, constants, and operators, array literals, ternaries, array reads over those.
fn is_inert_expr(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::Variable(_)
        | ExprKind::MagicConstant(_) => true,
        ExprKind::BinaryOp { left, right, .. } => is_inert_expr(left) && is_inert_expr(right),
        ExprKind::Negate(inner) | ExprKind::Not(inner) | ExprKind::BitNot(inner) => {
            is_inert_expr(inner)
        }
        ExprKind::ArrayLiteral(items) => items.iter().all(is_inert_expr),
        ExprKind::ArrayAccess { array, index } => is_inert_expr(array) && is_inert_expr(index),
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            is_inert_expr(condition) && is_inert_expr(then_expr) && is_inert_expr(else_expr)
        }
        _ => false,
    }
}

/// Whether an expression is a string literal, a magic constant or a `.` chain over
/// those, the shapes an include path is folded from.
fn is_path_shaped(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::StringLiteral(_)
            | ExprKind::BinaryOp { .. }
            | ExprKind::FunctionCall { .. }
            | ExprKind::MagicConstant(_)
    )
}

#[cfg(test)]
mod tests {
    use super::pin_straight_line_include_paths;
    use crate::parser::ast::{ExprKind, StmtKind};

    /// A directory holding an existing `x.php`, the only kind of path the pin substitutes.
    fn fixture_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join("elephc_straight_line_paths_fixture");
        std::fs::create_dir_all(&dir).expect("fixture directory");
        std::fs::write(dir.join("x.php"), "<?php\n").expect("fixture file");
        dir
    }

    /// Parses a fixture and returns whether its last include still names a variable after the pin.
    fn include_stays_variable(source: &str) -> bool {
        let dir = fixture_dir();
        let source = source.replace("/a/", &format!("{}/", dir.display()));
        let tokens = crate::lexer::tokenize(&source).expect("fixture must tokenize");
        let mut program = crate::parser::parse_internal(&tokens).expect("fixture must parse");
        pin_straight_line_include_paths(&mut program, &dir);
        program
            .iter()
            .rev()
            .find_map(|stmt| match &stmt.kind {
                StmtKind::Include { path, .. } => Some(matches!(path.kind, ExprKind::Variable(_))),
                _ => None,
            })
            .expect("fixture has an include")
    }

    /// A straight-line binding pins the include; a later write, a use that may write, a different
    /// variable or a run-time value keeps the include dynamic.
    #[test]
    fn a_straight_line_binding_pins_the_include_until_the_variable_is_touched() {
        assert!(!include_stays_variable("<?php\n$p = '/a/' . 'x.php';\nrequire $p;\n"));
        assert!(!include_stays_variable("<?php\n$p = '/a/x.php';\n$q = 1;\nrequire $p;\n"));
        for source in [
            "<?php\n$p = '/a/x.php';\n$p = $argv[1];\nrequire $p;\n",
            "<?php\n$p = '/a/x.php';\nfoo($p);\nrequire $p;\n",
            "<?php\n$p = '/a/x.php';\n[$p] = $argv;\nrequire $p;\n",
            "<?php\n$p = '/a/x.php';\nrequire $q;\n",
            "<?php\nfunction s() { $GLOBALS['p'] = 'y'; }\n$p = '/a/x.php';\ns();\nrequire $p;\n",
            "<?php\n$p = '/a/x.php';\ninclude '/a/x.php';\nrequire $p;\n",
            "<?php\n$p = '/a/x.php';\n$n = 'p';\n$$n = 'y';\nrequire $p;\n",
            "<?php\n$p = '/a/x.php';\nextract($argv);\nrequire $p;\n",
            "<?php\n$p = '/a/x.php';\n$q = foo();\nrequire $p;\n",
            "<?php\n$p = '/a/x.php';\n$q = new Foo();\nrequire $p;\n",
            "<?php\n$p = '/a/x.php';\n$f = function() use (&$p) { $p = 'y'; };\n$f();\nrequire $p;\n",
            "<?php\n$p = $argv[1];\nrequire $p;\n",
            "<?php\n$p = '/a/' . $argv[1];\nrequire $p;\n",
        ] {
            assert!(include_stays_variable(source), "{source}");
        }
    }

    /// A path naming no file stays a variable include: php fails it at run time, not at build
    /// time.
    #[test]
    fn a_missing_file_keeps_the_include_dynamic() {
        assert!(include_stays_variable("<?php\n$p = '/a/missing.php';\nrequire $p;\n"));
        assert!(include_stays_variable("<?php\n$path = 'x';\nrequire $path;\n"));
    }
}
