//! Purpose:
//! Bounds the files an `include`/`require` of a computed path in the project's own code can
//! reach, so a build without the interpreter can compile every one of them as an include unit,
//! and names the sites whose path cannot be bounded so the build can fail on them.
//!
//! Called from:
//! - `crate::pipeline::compile()`, after the literal-include units, when no interpreter is linked.
//!
//! Key details:
//! - A path is read as a concatenation of literals and run-time pieces
//!   (`__DIR__.'/x/'.$n.'.php'` is `/proj/x/` + ? + `.php`). Its candidates are the PHP files
//!   under the literal prefix's directory whose path starts with the prefix and ends with the
//!   literal suffix. A path that starts with a run-time piece, is relative, or matches more than
//!   [`MAX_CANDIDATES`] files is unbounded.
//! - Only the project's own code counts. A dependency's computed include (Composer's class
//!   loader, a framework's cache loader) and a preload directory's generated code are answered
//!   from the units the build compiled for them, as before.
//! - An include whose path a guarding `if` condition just bound to a static path reaches that one
//!   file as a literal path would, and is no computed include (Laravel's maintenance file).
//! - `--with-eval` never calls this: the interpreter runs any include.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::parser::ast::visit::{walk_nodes, Node};
use crate::parser::ast::{BinOp, Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;

/// The most files one site may reach before its path counts as unbounded: a prefix that names a
/// whole tree is not a finite set the build should compile.
pub const MAX_CANDIDATES: usize = 256;

/// One part of a computed include path.
enum Part {
    /// Text known at compile time.
    Literal(String),
    /// A run-time value.
    Dynamic,
}

/// What the build learned about the computed includes of the project's own code.
#[derive(Default)]
pub struct ComputedIncludes {
    /// Each bounded site as `(site, span, files it can reach)`; `site` is `file:line`.
    pub bounded: Vec<(String, Span, Vec<PathBuf>)>,
    /// Each site whose path cannot be bounded, with the reason.
    pub unbounded: Vec<(String, String)>,
}

/// Whether a source path belongs to a dependency (a `vendor` directory) rather than the project.
fn is_dependency_source(path: &str) -> bool {
    Path::new(path).components().any(|part| part.as_os_str() == "vendor")
}

/// Whether a site's source file lies under the directory of an `opcache.preload` script, whose
/// files the build compiles as the preload's closure: generated code, not the project's own.
fn is_preloaded_source(path: &str, preload_dirs: &[PathBuf]) -> bool {
    !preload_dirs.is_empty() && {
        let path = crate::source::canonical(path).unwrap_or_else(|_| path.into());
        preload_dirs.iter().any(|dir| path.starts_with(dir))
    }
}

/// Flattens a `.` chain into literal and run-time parts, folding `dirname()` of a literal.
fn path_parts(expr: &Expr, out: &mut Vec<Part>) {
    match &expr.kind {
        ExprKind::StringLiteral(text) => out.push(Part::Literal(text.clone())),
        ExprKind::BinaryOp { left, op: BinOp::Concat, right } => {
            path_parts(left, out);
            path_parts(right, out);
        }
        ExprKind::FunctionCall { name, args }
            if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("dirname") =>
        {
            let mut inner = Vec::new();
            if let Some(first) = args.first() {
                path_parts(first, &mut inner);
            }
            let levels = match args.get(1).map(|arg| &arg.kind) {
                None => Some(1),
                Some(ExprKind::IntLiteral(levels)) if *levels >= 1 => Some(*levels),
                _ => None,
            };
            match (inner.as_slice(), levels) {
                ([Part::Literal(path)], Some(levels)) => {
                    let mut folded = path.as_str();
                    for _ in 0..levels {
                        folded = match folded.rfind('/') {
                            Some(0) => "/",
                            Some(at) => &folded[..at],
                            None => ".",
                        };
                    }
                    out.push(Part::Literal(folded.to_string()));
                }
                _ => out.push(Part::Dynamic),
            }
        }
        _ => out.push(Part::Dynamic),
    }
}

/// Merges adjacent literals, so a path is alternating literal and run-time parts.
fn merged(parts: Vec<Part>) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for part in parts {
        match (out.last_mut(), part) {
            (Some(Part::Literal(last)), Part::Literal(next)) => last.push_str(&next),
            (Some(Part::Dynamic), Part::Dynamic) => {}
            (_, part) => out.push(part),
        }
    }
    out
}

/// The files the path can reach, or why it cannot be bounded.
fn candidates(expr: &Expr) -> Result<Vec<PathBuf>, String> {
    let mut parts = Vec::new();
    path_parts(expr, &mut parts);
    let parts = merged(parts);
    let Some(Part::Literal(prefix)) = parts.first() else {
        return Err("the path starts with a run-time value".to_string());
    };
    if !prefix.starts_with('/') {
        return Err("the path starts with a relative or run-time directory".to_string());
    }
    let suffix = match parts.last() {
        Some(Part::Literal(text)) if parts.len() > 1 => text.as_str(),
        _ => "",
    };
    let directory = match prefix.rfind('/') {
        Some(at) => Path::new(&prefix[..=at]),
        None => Path::new("/"),
    };
    if directory == Path::new("/") {
        return Err("the path names no directory to bound it".to_string());
    }
    let mut files = Vec::new();
    crate::opcache_preload_sources::collect_php_files(directory, &mut files);
    let matches: BTreeSet<PathBuf> = files
        .into_iter()
        .filter_map(|file| crate::source::canonical(&file).ok())
        .filter(|file| {
            let text = file.to_string_lossy();
            let prefix_ok = crate::source::canonical(prefix.trim_end_matches('/'))
                .map(|dir| text.starts_with(&dir.to_string_lossy().into_owned()))
                .unwrap_or(true);
            prefix_ok && text.ends_with(suffix)
        })
        .collect();
    if matches.len() > MAX_CANDIDATES {
        return Err(format!("the path matches {} files, more than the {MAX_CANDIDATES} the build compiles", matches.len()));
    }
    Ok(matches.into_iter().collect())
}

/// The addresses of the include paths that are a variable the guarding `if` condition just bound
/// to a static path (Laravel's `if (file_exists($m = __DIR__.'/../x.php')) { require $m; }`).
///
/// Only an include among the branch's own statements counts, and only while no earlier statement
/// of the branch assigns the variable again.
fn condition_pinned_include_paths(program: &[Stmt]) -> std::collections::HashMap<usize, PathBuf> {
    use crate::parser::ast::visit::walk_stmts;
    let mut pinned = std::collections::HashMap::new();
    walk_stmts(program, &mut |stmt| {
        let StmtKind::If { condition, then_body, .. } = &stmt.kind else { return };
        let mut bound: Vec<(&str, &Expr)> = Vec::new();
        collect_unconditional_static_bindings(condition, &mut bound);
        if bound.is_empty() {
            return;
        }
        for branch_stmt in then_body {
            let path = match &branch_stmt.kind {
                StmtKind::Include { path, .. } => Some(path),
                StmtKind::ExprStmt(Expr { kind: ExprKind::FunctionCall { name, args }, .. })
                    if name.as_str().trim_start_matches('\\') == crate::names::DYNAMIC_INCLUDE_FUNCTION =>
                {
                    args.first()
                }
                _ => None,
            };
            if let Some(path) = path {
                if let ExprKind::Variable(name) = &path.kind {
                    if let Some((_, value)) = bound.iter().find(|(bound_name, _)| *bound_name == name.as_str()) {
                        // The one file the guard bound the variable to.
                        let mut parts = Vec::new();
                        path_parts(value, &mut parts);
                        if let [Part::Literal(file)] = merged(parts).as_slice() {
                            let canonical = crate::source::canonical(file).unwrap_or_else(|_| PathBuf::from(file));
                            pinned.insert(path as *const Expr as usize, canonical);
                        }
                    }
                }
                continue;
            }
            // Any other statement that mentions the variable ends its pin: it may write it through
            // a loop variable, a list unpack, a reference, `global`, `unset` or a by-reference
            // call. The Debug text carries every spelling of the name.
            let spelling = format!("{:?}", branch_stmt);
            bound.retain(|(name, _)| !spelling.contains(&format!("{name:?}")));
        }
    });
    pinned
}

/// Collects the variables `condition` binds to a static path on EVERY evaluation of it.
///
/// An assignment in a short-circuited operand may not have run, so only the condition itself, the
/// arguments of a call, a negation and the operands a non-short-circuit operator always
/// evaluates (the left one of `&&`, `||`, `??`) are searched.
fn collect_unconditional_static_bindings<'a>(condition: &'a Expr, bound: &mut Vec<(&'a str, &'a Expr)>) {
    match &condition.kind {
        ExprKind::Assignment { target, value, .. } => {
            if let ExprKind::Variable(name) = &target.kind {
                if crate::resolver::include_path_is_static(value) {
                    bound.push((name.as_str(), value));
                }
            }
        }
        ExprKind::Not(inner) => collect_unconditional_static_bindings(inner, bound),
        ExprKind::FunctionCall { args, .. } => {
            for arg in args {
                collect_unconditional_static_bindings(arg, bound);
            }
        }
        ExprKind::BinaryOp { left, op, right } => {
            collect_unconditional_static_bindings(left, bound);
            if !matches!(op, BinOp::And | BinOp::Or | BinOp::NullCoalesce) {
                collect_unconditional_static_bindings(right, bound);
            }
        }
        _ => {}
    }
}

/// Addresses of the include path expressions inside closures handed to `spl_autoload_register`.
fn autoloader_include_paths(program: &[Stmt]) -> std::collections::HashSet<usize> {
    let mut found = std::collections::HashSet::new();
    walk_nodes(program, &mut |node| {
        let Node::Expr(expr) = node else { return };
        let ExprKind::FunctionCall { name, args } = &expr.kind else { return };
        if !name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("spl_autoload_register") {
            return;
        }
        for arg in args {
            let ExprKind::Closure { body, .. } = &arg.kind else { continue };
            walk_nodes(body, &mut |inner| match inner {
                Node::Expr(e) => match &e.kind {
                    ExprKind::IncludeValue { path, .. } => {
                        found.insert(&**path as *const Expr as usize);
                    }
                    ExprKind::FunctionCall { name, args }
                        if name.as_str().trim_start_matches('\\') == crate::names::DYNAMIC_INCLUDE_FUNCTION =>
                    {
                        if let Some(path) = args.first() {
                            found.insert(path as *const Expr as usize);
                        }
                    }
                    _ => {}
                },
                Node::Stmt(stmt) => {
                    if let StmtKind::Include { path, .. } = &stmt.kind {
                        found.insert(path as *const Expr as usize);
                    }
                }
            });
        }
    });
    found
}

/// Bounds every computed `include`/`require` of the project's own code in `program`.
pub fn analyze(program: &[Stmt], preload_dirs: &[PathBuf]) -> ComputedIncludes {
    let pinned = condition_pinned_include_paths(program);
    let autoloader_includes = autoloader_include_paths(program);
    let mut result = ComputedIncludes::default();
    let mut consider = |path: &Expr, span: Span| {
        if crate::resolver::include_path_is_static(path) {
            return;
        }
        // An autoloader callback's include loads class files the class autoload mechanism compiles.
        if autoloader_includes.contains(&(path as *const Expr as usize)) {
            return;
        }
        let source = span.source_path();
        if source.as_deref().is_some_and(|path| is_dependency_source(path) || is_preloaded_source(path, preload_dirs)) {
            return;
        }
        let site = format!("{}:{}", source.unwrap_or_else(|| "<entry>".to_string()), span.source_line());
        // A path the guard bound to one static file reaches just that file.
        if let Some(file) = pinned.get(&(path as *const Expr as usize)) {
            // A pinned file that does not exist is never included: php's guard fails first.
            if file.exists() {
                result.bounded.push((site, span, vec![file.clone()]));
            }
            return;
        }
        match candidates(path) {
            Ok(files) => result.bounded.push((site, span, files)),
            Err(reason) => result.unbounded.push((site, reason)),
        }
    };
    walk_nodes(program, &mut |node| match node {
        Node::Expr(expr) => match &expr.kind {
            ExprKind::IncludeValue { path, .. } => consider(path, expr.span),
            ExprKind::FunctionCall { name, args }
                if name.as_str().trim_start_matches('\\') == crate::names::DYNAMIC_INCLUDE_FUNCTION =>
            {
                if let Some(path) = args.first() {
                    consider(path, expr.span);
                }
            }
            _ => {}
        },
        Node::Stmt(stmt) => {
            if let StmtKind::Include { path, .. } = &stmt.kind {
                consider(path, stmt.span);
            }
        }
    });
    result
}

#[cfg(test)]
mod tests {
    use super::analyze;

    /// Parses a fixture program.
    fn parse_php(source: &str) -> Vec<crate::parser::ast::Stmt> {
        let tokens = crate::lexer::tokenize(source).expect("fixture must tokenize");
        crate::parser::parse_internal(&tokens).expect("fixture must parse")
    }

    /// A path that starts with a run-time value cannot be bounded, and a path bound by the
    /// guarding condition is no computed include at all.
    #[test]
    fn run_time_paths_are_unbounded_and_condition_bound_ones_are_not_computed() {
        let unbounded = analyze(&parse_php("<?php\nrequire $argv[1];\n"), &[]);
        assert_eq!(unbounded.unbounded.len(), 1);
        assert!(unbounded.bounded.is_empty());
        for source in [
            "<?php\nif (file_exists($m = '/app/storage/maintenance.php')) {\n    require $m;\n}\n",
            "<?php\nrequire '/app/x.php';\n",
        ] {
            let found = analyze(&parse_php(source), &[]);
            assert!(found.bounded.is_empty() && found.unbounded.is_empty(), "{source}");
        }
        for source in [
            "<?php\nif (file_exists($m = '/a.php')) {\n    $m = $argv[1];\n    require $m;\n}\n",
            "<?php\nif (file_exists($m = '/a.php')) {\n}\nrequire $m;\n",
            "<?php\nif ($skip || file_exists($m = '/a.php')) {\n    require $m;\n}\n",
            "<?php\nif (file_exists($m = '/a.php')) {\n    [$m] = $argv;\n    require $m;\n}\n",
        ] {
            assert_eq!(analyze(&parse_php(source), &[]).unbounded.len(), 1, "{source}");
        }
    }
}
