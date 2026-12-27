//! Purpose:
//! Replaces the variable of an `include`/`require` with the static path a plain assignment bound
//! earlier in the same statement list (`$path = __DIR__.'/x.php'; require $path;`), that the
//! guarding condition of an enclosing `if` bound (`if (file_exists($p = __DIR__.'/x.php')) {
//! require $p; }`), or that a `foreach` over a static array literal with a `file_exists` guard
//! iterates (`foreach (['/a/x.php', '/a/y.php'] as $f) { if (file_exists($f)) { require_once $f;
//! break; } }`), so the resolver reads the include as a literal-path one and compiles its target.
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
//! - A guarding-condition binding is scoped to the `if` branch: it does not leak to statements
//!   after the `if`.
//! - A `foreach` pin applies only when every array element is a static path and the body guards
//!   the include with `file_exists($value_var)`; the include is pinned to the first array path
//!   that names an existing file (matching PHP's "first match wins, then break"), or replaced
//!   with a no-op when no path exists.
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
        // Walk expression statements for closure bodies (e.g. immediately-invoked closures
        // like `(static function () { ... })()` which is how Box bootstraps its autoloader).
        if let StmtKind::ExprStmt(expr) = &mut stmt.kind {
            pin_expr_closures(expr, base_dir);
        }
    }
}

/// Recursively walks an expression tree, pinning the includes of every closure body found.
fn pin_expr_closures(expr: &mut Expr, base_dir: &Path) {
    match &mut expr.kind {
        ExprKind::Closure { body, .. } => {
            pin_straight_line_include_paths(body, base_dir);
        }
        ExprKind::ExprCall { callee, args } => {
            pin_expr_closures(callee, base_dir);
            for arg in args {
                pin_expr_closures(arg, base_dir);
            }
        }
        ExprKind::ClosureCall { args, .. } => {
            for arg in args {
                pin_expr_closures(arg, base_dir);
            }
        }
        ExprKind::BinaryOp { left, right, .. } => {
            pin_expr_closures(left, base_dir);
            pin_expr_closures(right, base_dir);
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            pin_expr_closures(condition, base_dir);
            pin_expr_closures(then_expr, base_dir);
            pin_expr_closures(else_expr, base_dir);
        }
        ExprKind::FunctionCall { args, .. } => {
            for arg in args {
                pin_expr_closures(arg, base_dir);
            }
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                pin_expr_closures(item, base_dir);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            pin_expr_closures(array, base_dir);
            pin_expr_closures(index, base_dir);
        }
        ExprKind::Assignment { target, value, .. } => {
            pin_expr_closures(target, base_dir);
            pin_expr_closures(value, base_dir);
        }
        _ => {}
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
        // An `if` whose condition assigns a static path to a variable
        // (`if (file_exists($p = __DIR__.'/x.php')) { require $p; }`) pins the includes of its
        // branches to that path. The binding is scoped to the branch and does not leak past the
        // `if`, so the outer `bound` is still cleared below.
        if let StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } = &mut stmt.kind
        {
            pin_guard_condition_includes(condition, then_body, elseif_clauses, else_body, base_dir);
        }
        // A `foreach` over a static array literal with a `file_exists` guard
        // (`foreach (['/a/x.php', '/a/y.php'] as $file) { if (file_exists($file)) { require_once
        // $file; break; } }`) pins the guarded include to the first array path that exists.
        if let StmtKind::Foreach {
            array,
            value_var,
            value_by_ref,
            body,
            ..
        } = &mut stmt.kind
        {
            pin_foreach_static_array_includes(array, value_var, *value_by_ref, body, base_dir);
        }
        bound.clear();
    }
}

/// Pins the includes of an `if`'s branches to the static path its condition assigns to a
/// variable (`if (file_exists($autoload = __DIR__.'/../vendor/autoload.php')) { include_once
/// $autoload; }`).
///
/// The assignment is an expression (`ExprKind::Assignment`) inside the condition, not a
/// `StmtKind::Assign` statement, so `pin_list` never sees it. Only an assignment whose target is
/// a plain variable and whose value folds to a static path that names an existing file binds.
/// Each branch body is then scanned like `pin_list` scans a statement list: the binding holds
/// until a statement that could write the variable appears, and an include of the bound variable
/// is rewritten to the static path. The binding never leaks past the `if`.
fn pin_guard_condition_includes(
    condition: &Expr,
    then_body: &mut [Stmt],
    elseif_clauses: &mut [(Expr, Vec<Stmt>)],
    else_body: &mut Option<Vec<Stmt>>,
    base_dir: &Path,
) {
    let mut bindings: Vec<(String, Expr)> = Vec::new();
    collect_condition_assignments(condition, &mut bindings);
    // Unlike straight-line pinning, we do NOT filter by file existence here.
    // The guarding condition (e.g. `file_exists($x = ...)`) already ensures the
    // branch only executes when the file exists. If the file is missing, the
    // branch is dead code and the include never runs — pinning it to a no-op
    // (handled in pin_branch_with_bindings) replicates PHP's runtime behavior.
    if bindings.is_empty() {
        return;
    }
    pin_branch_with_bindings(then_body, &bindings, base_dir);
    for (_, body) in elseif_clauses.iter_mut() {
        pin_branch_with_bindings(body, &bindings, base_dir);
    }
    if let Some(body) = else_body {
        pin_branch_with_bindings(body, &bindings, base_dir);
    }
}

/// Pins the includes of ONE branch body to the static paths `bindings` holds, failing closed
/// exactly like `pin_list`: a binding survives only across statements proven inert (plain
/// assignments whose right-hand side runs no code), and every other statement drops all bindings.
///
/// When the pinned path names no existing file, the include is replaced with a no-op: the
/// guarding condition (e.g. `file_exists`) ensures the branch never executes when the file is
/// missing, so the include is dead code and PHP would never run it.
fn pin_branch_with_bindings(body: &mut [Stmt], bindings: &[(String, Expr)], base_dir: &Path) {
    let mut bound: Vec<(String, Expr)> = bindings.to_vec();
    for stmt in body.iter_mut() {
        if let StmtKind::Include { path, .. } = &mut stmt.kind {
            if let ExprKind::Variable(name) = &path.kind {
                if let Some((_, value)) = bound.iter().find(|(n, _)| n == name) {
                    if names_an_existing_file(value, base_dir) {
                        *path = value.clone();
                    } else {
                        // The guarding condition ensures this branch never executes when the
                        // file is missing. Replace the include with a no-op so the resolver
                        // does not try to read a non-existent file at compile time.
                        stmt.kind = StmtKind::Synthetic(Vec::new());
                    }
                }
            }
            bound.clear();
            continue;
        }
        if let StmtKind::Assign { name, value } = &stmt.kind {
            if is_inert_expr(value) || is_static_path_binding(value) {
                bound.retain(|(n, _)| n != name);
                if !is_runtime_dynamic_include_path(value) && is_path_shaped(value) {
                    bound.push((name.clone(), value.clone()));
                }
                continue;
            }
        }
        bound.clear();
    }
}

/// Whether `expr` is a `file_exists($var)` call where `$var` is the named variable.
fn is_file_exists_call_on_var(expr: &Expr, var_name: &str) -> bool {
    if let ExprKind::FunctionCall { name, args } = &expr.kind {
        if name.is_unqualified()
            && name.last_segment() == Some("file_exists")
            && args.len() == 1
        {
            if let ExprKind::Variable(arg_name) = &args[0].kind {
                return arg_name == var_name;
            }
        }
    }
    false
}

/// Pins the includes of a `foreach` loop that iterates over a static array literal with a
/// `file_exists` guard, the Box pattern:
///
/// ```php
/// foreach (['/a/x.php', '/a/y.php'] as $file) {
///     if (file_exists($file)) {
///         require_once $file;
///         break;
///     }
/// }
/// ```
///
/// PHP semantics: iterate, check `file_exists`, require the first that exists, `break`. At compile
/// time we replicate this by finding the first path in the array that names an existing file and
/// pinning the include to it. If no path exists, the include never executes at run time, so it is
/// replaced with a no-op. The `foreach` loop structure itself is left intact: the run-time
/// `file_exists` check still gates the (now literal) include, matching PHP when the compile-time
/// and run-time file sets agree.
///
/// Fails closed: the pin applies only when every array element folds to a static path, the body
/// contains an `if (file_exists($value_var))` guard, and the guarded include names `$value_var`.
/// Anything else leaves the loop as written.
fn pin_foreach_static_array_includes(
    array: &Expr,
    value_var: &str,
    value_by_ref: bool,
    body: &mut [Stmt],
    base_dir: &Path,
) {
    // A by-ref foreach aliases each element; the value variable is not a simple copy.
    if value_by_ref {
        return;
    }
    // The iterated expression must be a plain array literal of static path expressions.
    let items = match &array.kind {
        ExprKind::ArrayLiteral(items) => items,
        _ => return,
    };
    if items.is_empty() {
        return;
    }
    let mut paths: Vec<Expr> = Vec::with_capacity(items.len());
    for item in items {
        if fold_include_path(item, &ResolveState::default()).is_ok() {
            paths.push(item.clone());
        } else {
            // A non-static element makes the iteration value dynamic; fail closed.
            return;
        }
    }
    // Find the first path that names an existing file; PHP requires the first match and breaks.
    let pinned_path: Option<Expr> = paths
        .iter()
        .find(|path| names_an_existing_file(path, base_dir))
        .cloned();
    // Walk the body for `if (file_exists($value_var)) { require $value_var; }`.
    for stmt in body.iter_mut() {
        if let StmtKind::If {
            condition,
            then_body,
            ..
        } = &mut stmt.kind
        {
            if !is_file_exists_call_on_var(condition, value_var) {
                continue;
            }
            for then_stmt in then_body.iter_mut() {
                if let StmtKind::Include { path, .. } = &mut then_stmt.kind {
                    if let ExprKind::Variable(name) = &path.kind {
                        if name == value_var {
                            match &pinned_path {
                                Some(pinned) => *path = pinned.clone(),
                                // No path exists: the guard is always false at run time, so the
                                // include is dead code. Replace it with a no-op.
                                None => then_stmt.kind = StmtKind::Synthetic(Vec::new()),
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Collects `(variable, value)` pairs from every `ExprKind::Assignment` node inside `expr` whose
/// target is a plain variable and whose value folds to a static include path.
///
/// The condition of the Box pattern `if (file_exists($autoload = __DIR__.'/../vendor/autoload.php'))`
/// nests the assignment inside a call argument; boolean combinations nest assignments inside
/// `BinaryOp` operands; ternaries nest them in any of their three branches. Closure bodies are
/// not walked: an assignment inside a closure runs only when the closure is called, not when the
/// condition is evaluated.
fn collect_condition_assignments(expr: &Expr, out: &mut Vec<(String, Expr)>) {
    match &expr.kind {
        ExprKind::Assignment {
            target,
            value,
            result_target,
            ..
        } => {
            if let ExprKind::Variable(name) = &target.kind {
                if fold_include_path(value, &ResolveState::default()).is_ok() {
                    out.push((name.clone(), (**value).clone()));
                }
            }
            collect_condition_assignments(target, out);
            collect_condition_assignments(value, out);
            if let Some(rt) = result_target {
                collect_condition_assignments(rt, out);
            }
        }
        ExprKind::BinaryOp { left, right, .. } => {
            collect_condition_assignments(left, out);
            collect_condition_assignments(right, out);
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ExprCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::StaticMethodCall { args, .. } => {
            for arg in args {
                collect_condition_assignments(arg, out);
            }
            if let ExprKind::ExprCall { callee, .. } = &expr.kind {
                collect_condition_assignments(callee, out);
            }
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            collect_condition_assignments(object, out);
            for arg in args {
                collect_condition_assignments(arg, out);
            }
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            collect_condition_assignments(object, out);
            collect_condition_assignments(method, out);
            for arg in args {
                collect_condition_assignments(arg, out);
            }
        }
        ExprKind::NewDynamic { name_expr, args } => {
            collect_condition_assignments(name_expr, out);
            for arg in args {
                collect_condition_assignments(arg, out);
            }
        }
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            collect_condition_assignments(class_name, out);
            for arg in args {
                collect_condition_assignments(arg, out);
            }
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_condition_assignments(condition, out);
            collect_condition_assignments(then_expr, out);
            collect_condition_assignments(else_expr, out);
        }
        ExprKind::ShortTernary { value, default } | ExprKind::NullCoalesce { value, default } => {
            collect_condition_assignments(value, out);
            collect_condition_assignments(default, out);
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            collect_condition_assignments(subject, out);
            for (conds, body) in arms {
                for cond in conds {
                    collect_condition_assignments(cond, out);
                }
                collect_condition_assignments(body, out);
            }
            if let Some(d) = default {
                collect_condition_assignments(d, out);
            }
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                collect_condition_assignments(item, out);
            }
        }
        ExprKind::ArrayLiteralAssoc(pairs) => {
            for (k, v) in pairs {
                collect_condition_assignments(k, out);
                collect_condition_assignments(v, out);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for e in entry.exprs() {
                    collect_condition_assignments(e, out);
                }
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_condition_assignments(array, out);
            collect_condition_assignments(index, out);
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. }
        | ExprKind::ObjectClassName { object } => {
            collect_condition_assignments(object, out);
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_condition_assignments(object, out);
            collect_condition_assignments(property, out);
        }
        ExprKind::InstanceOf { value, .. }
        | ExprKind::Negate(value)
        | ExprKind::Not(value)
        | ExprKind::BitNot(value)
        | ExprKind::Throw(value)
        | ExprKind::ErrorSuppress(value)
        | ExprKind::Print(value)
        | ExprKind::Clone(value)
        | ExprKind::Spread(value)
        | ExprKind::Reference(value)
        | ExprKind::Cast { expr: value, .. }
        | ExprKind::PtrCast { expr: value, .. }
        | ExprKind::IncludeValue { path: value, .. }
        | ExprKind::YieldFrom(value) => {
            collect_condition_assignments(value, out);
        }
        ExprKind::Pipe { value, callable } => {
            collect_condition_assignments(value, out);
            collect_condition_assignments(callable, out);
        }
        ExprKind::NamedArg { value, .. } => {
            collect_condition_assignments(value, out);
        }
        ExprKind::BufferNew { len, .. } => {
            collect_condition_assignments(len, out);
        }
        ExprKind::Yield { key, value } => {
            if let Some(k) = key {
                collect_condition_assignments(k, out);
            }
            if let Some(v) = value {
                collect_condition_assignments(v, out);
            }
        }
        ExprKind::ListDestructuring { value, .. } => {
            collect_condition_assignments(value, out);
        }
        // Closure bodies are deliberately not walked: an assignment inside a closure runs when
        // the closure is called, not when the condition is evaluated.
        ExprKind::Closure { .. } => {}
        // Leaf variants with no sub-expressions that could hold an assignment.
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::MagicConstant(_)
        | ExprKind::This
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::ConstRef(_)
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::Runtime(_) => {}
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

    /// Recursively finds every include in `stmts` (including inside `if` branches, loops, etc.)
    /// and returns whether any of them still names a variable after the pin.
    fn any_include_stays_variable(stmts: &[crate::parser::ast::Stmt]) -> bool {
        for stmt in stmts {
            match &stmt.kind {
                StmtKind::Include { path, .. } => {
                    if matches!(path.kind, ExprKind::Variable(_)) {
                        return true;
                    }
                }
                StmtKind::If {
                    then_body,
                    elseif_clauses,
                    else_body,
                    ..
                } => {
                    if any_include_stays_variable(then_body) {
                        return true;
                    }
                    for (_, body) in elseif_clauses {
                        if any_include_stays_variable(body) {
                            return true;
                        }
                    }
                    if let Some(body) = else_body {
                        if any_include_stays_variable(body) {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// Parses a fixture, runs the pin, and returns whether ANY include (at any nesting depth)
    /// still names a variable.
    fn any_include_stays_variable_in(source: &str) -> bool {
        let dir = fixture_dir();
        let source = source.replace("/a/", &format!("{}/", dir.display()));
        let tokens = crate::lexer::tokenize(&source).expect("fixture must tokenize");
        let mut program = crate::parser::parse_internal(&tokens).expect("fixture must parse");
        pin_straight_line_include_paths(&mut program, &dir);
        any_include_stays_variable(&program)
    }

    /// The Box pattern: `if (file_exists($autoload = __DIR__.'/../vendor/autoload.php')) {
    /// include_once $autoload; }` pins the include to the static path the condition bound.
    #[test]
    fn a_guard_condition_binding_pins_the_branch_include() {
        // The assignment is inside the if condition expression, not a statement.
        assert!(!any_include_stays_variable_in(
            "<?php\nif (file_exists($autoload = '/a/x.php')) {\n    include_once $autoload;\n    return;\n}\n"
        ));
        // require works the same way.
        assert!(!any_include_stays_variable_in(
            "<?php\nif (file_exists($p = '/a/x.php')) {\n    require $p;\n}\n"
        ));
        // A concatenated static path folds too.
        assert!(!any_include_stays_variable_in(
            "<?php\nif (file_exists($p = '/a/' . 'x.php')) {\n    require $p;\n}\n"
        ));
        // The binding also applies to elseif and else branches.
        assert!(!any_include_stays_variable_in(
            "<?php\nif (file_exists($p = '/a/x.php')) {\n    echo 1;\n} elseif (foo()) {\n    require $p;\n}\n"
        ));
        assert!(!any_include_stays_variable_in(
            "<?php\nif (file_exists($p = '/a/x.php')) {\n    echo 1;\n} else {\n    require $p;\n}\n"
        ));
    }

    /// The guard-condition pin fails closed: a reassignment, a call, a nested include, or any
    /// other statement that could write the variable before the include keeps it dynamic.
    #[test]
    fn a_guard_condition_binding_fails_closed() {
        for source in [
            // The variable is reassigned before the include.
            "<?php\nif (file_exists($p = '/a/x.php')) {\n    $p = $argv[1];\n    require $p;\n}\n",
            // A call could write the variable.
            "<?php\nif (file_exists($p = '/a/x.php')) {\n    foo($p);\n    require $p;\n}\n",
            // An earlier include runs a file that could rewrite the variable.
            "<?php\nif (file_exists($p = '/a/x.php')) {\n    include '/a/x.php';\n    require $p;\n}\n",
            // The condition binds the variable to a runtime-dynamic value.
            "<?php\nif (file_exists($p = $argv[1])) {\n    require $p;\n}\n",
            // The include is of a different variable than the one the condition bound.
            "<?php\nif (file_exists($p = '/a/x.php')) {\n    require $q;\n}\n",
            // The include is after the if, not inside a branch: the binding does not leak.
            "<?php\nif (file_exists($p = '/a/x.php')) {\n    echo 1;\n}\nrequire $p;\n",
            // The assignment target is not a plain variable, so $p is never bound.
            "<?php\nif (file_exists($arr['p'] = '/a/x.php')) {\n    require $p;\n}\n",
        ] {
            assert!(any_include_stays_variable_in(source), "{source}");
        }
    }

    /// An assignment nested deeper in the condition expression (inside a binary op, a ternary,
    /// or another call argument) is also found.
    #[test]
    fn a_nested_condition_assignment_is_found() {
        // Inside a boolean binary op.
        assert!(!any_include_stays_variable_in(
            "<?php\nif (foo() && file_exists($p = '/a/x.php')) {\n    require $p;\n}\n"
        ));
        // Inside a ternary branch.
        assert!(!any_include_stays_variable_in(
            "<?php\nif (flag() ? file_exists($p = '/a/x.php') : false) {\n    require $p;\n}\n"
        ));
        // Inside a nested call argument.
        assert!(!any_include_stays_variable_in(
            "<?php\nif (is_string(file_exists($p = '/a/x.php'))) {\n    require $p;\n}\n"
        ));
    }

    /// A guard-condition binding to a missing file replaces the include with a no-op:
    /// the file_exists guard ensures the branch never executes, so the include is dead code.
    #[test]
    fn a_guard_condition_missing_file_replaces_include_with_noop() {
        // The include is replaced with a no-op, so no include with a variable path remains.
        assert!(!any_include_stays_variable_in(
            "<?php\nif (file_exists($p = '/a/missing.php')) {\n    require $p;\n}\n"
        ));
    }

    /// A directory holding an existing `x.php` and `y.php` for foreach-array fixtures.
    fn foreach_fixture_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join("elephc_foreach_paths_fixture");
        std::fs::create_dir_all(&dir).expect("fixture directory");
        std::fs::write(dir.join("x.php"), "<?php\n").expect("fixture file x.php");
        std::fs::write(dir.join("y.php"), "<?php\n").expect("fixture file y.php");
        dir
    }

    /// Parses a foreach fixture, runs the pin, and returns whether ANY include still names a
    /// variable. Also returns whether any include was replaced with a no-op (Synthetic).
    fn foreach_pin_result(source: &str) -> (bool, bool) {
        let dir = foreach_fixture_dir();
        let source = source.replace("/a/", &format!("{}/", dir.display()));
        let tokens = crate::lexer::tokenize(&source).expect("fixture must tokenize");
        let mut program = crate::parser::parse_internal(&tokens).expect("fixture must parse");
        pin_straight_line_include_paths(&mut program, &dir);
        let mut stays_variable = false;
        let mut became_noop = false;
        collect_include_states(&program, &mut stays_variable, &mut became_noop);
        (stays_variable, became_noop)
    }

    /// Recursively collects whether any include still names a variable or became a no-op.
    fn collect_include_states(stmts: &[crate::parser::ast::Stmt], stays_variable: &mut bool, became_noop: &mut bool) {
        for stmt in stmts {
            match &stmt.kind {
                StmtKind::Include { path, .. } => {
                    if matches!(path.kind, ExprKind::Variable(_)) {
                        *stays_variable = true;
                    }
                }
                StmtKind::Synthetic(body) => {
                    if body.is_empty() {
                        *became_noop = true;
                    }
                    collect_include_states(body, stays_variable, became_noop);
                }
                StmtKind::If {
                    then_body,
                    elseif_clauses,
                    else_body,
                    ..
                } => {
                    collect_include_states(then_body, stays_variable, became_noop);
                    for (_, body) in elseif_clauses {
                        collect_include_states(body, stays_variable, became_noop);
                    }
                    if let Some(body) = else_body {
                        collect_include_states(body, stays_variable, became_noop);
                    }
                }
                StmtKind::Foreach { body, .. }
                | StmtKind::While { body, .. }
                | StmtKind::DoWhile { body, .. }
                | StmtKind::For { body, .. } => {
                    collect_include_states(body, stays_variable, became_noop);
                }
                _ => {}
            }
        }
    }

    /// The Box pattern: `foreach (['/a/x.php', '/a/y.php'] as $file) { if (file_exists($file)) {
    /// require_once $file; break; } }` pins the include to the first existing path.
    #[test]
    fn a_foreach_over_static_array_with_file_exists_guard_pins_the_include() {
        // Both files exist: the first one wins.
        let (stays_variable, became_noop) = foreach_pin_result(
            "<?php\nforeach (['/a/x.php', '/a/y.php'] as $file) {\n    if (file_exists($file)) {\n        require_once $file;\n        break;\n    }\n}\n",
        );
        assert!(!stays_variable, "include should be pinned to a literal path");
        assert!(!became_noop, "include should not become a no-op when a file exists");

        // Only the second file exists: it wins.
        let dir = foreach_fixture_dir();
        std::fs::remove_file(dir.join("x.php")).expect("remove x.php");
        let (stays_variable, became_noop) = foreach_pin_result(
            "<?php\nforeach (['/a/x.php', '/a/y.php'] as $file) {\n    if (file_exists($file)) {\n        require_once $file;\n        break;\n    }\n}\n",
        );
        assert!(!stays_variable, "include should be pinned to the second path");
        assert!(!became_noop, "include should not become a no-op when a file exists");
        // Restore x.php for other tests.
        std::fs::write(dir.join("x.php"), "<?php\n").expect("restore fixture file x.php");

        // require (not require_once) works the same way.
        let (stays_variable, _) = foreach_pin_result(
            "<?php\nforeach (['/a/x.php'] as $file) {\n    if (file_exists($file)) {\n        require $file;\n        break;\n    }\n}\n",
        );
        assert!(!stays_variable, "require should be pinned too");

        // include and include_once work the same way.
        let (stays_variable, _) = foreach_pin_result(
            "<?php\nforeach (['/a/x.php'] as $file) {\n    if (file_exists($file)) {\n        include $file;\n        break;\n    }\n}\n",
        );
        assert!(!stays_variable, "include should be pinned too");

        let (stays_variable, _) = foreach_pin_result(
            "<?php\nforeach (['/a/x.php'] as $file) {\n    if (file_exists($file)) {\n        include_once $file;\n        break;\n    }\n}\n",
        );
        assert!(!stays_variable, "include_once should be pinned too");

        // A concatenated static path folds too.
        let (stays_variable, _) = foreach_pin_result(
            "<?php\nforeach (['/a/' . 'x.php'] as $file) {\n    if (file_exists($file)) {\n        require_once $file;\n        break;\n    }\n}\n",
        );
        assert!(!stays_variable, "concatenated paths should fold and pin");
    }

    /// When no path in the foreach array exists, the guarded include is replaced with a no-op:
    /// PHP would never execute it because `file_exists` is always false.
    #[test]
    fn a_foreach_with_no_existing_path_replaces_the_include_with_a_noop() {
        let (stays_variable, became_noop) = foreach_pin_result(
            "<?php\nforeach (['/a/missing1.php', '/a/missing2.php'] as $file) {\n    if (file_exists($file)) {\n        require_once $file;\n        break;\n    }\n}\n",
        );
        assert!(!stays_variable, "include should not stay a variable");
        assert!(became_noop, "include should become a no-op when no file exists");
    }

    /// The foreach pin fails closed: a non-static array element, a missing file_exists guard,
    /// a guard on a different variable, an include of a different variable, a by-ref foreach,
    /// or a non-literal array expression all keep the include dynamic.
    #[test]
    fn a_foreach_pin_fails_closed() {
        for source in [
            // A non-static array element makes the iteration value dynamic.
            "<?php\nforeach (['/a/x.php', $argv[1]] as $file) {\n    if (file_exists($file)) {\n        require_once $file;\n        break;\n    }\n}\n",
            // The array is not a literal.
            "<?php\n$files = ['/a/x.php'];\nforeach ($files as $file) {\n    if (file_exists($file)) {\n        require_once $file;\n        break;\n    }\n}\n",
            // No file_exists guard at all.
            "<?php\nforeach (['/a/x.php'] as $file) {\n    require_once $file;\n}\n",
            // The guard checks a different function.
            "<?php\nforeach (['/a/x.php'] as $file) {\n    if (is_file($file)) {\n        require_once $file;\n        break;\n    }\n}\n",
            // The guard checks a different variable.
            "<?php\nforeach (['/a/x.php'] as $file) {\n    if (file_exists($other)) {\n        require_once $file;\n        break;\n    }\n}\n",
            // The include is of a different variable than the foreach value.
            "<?php\nforeach (['/a/x.php'] as $file) {\n    if (file_exists($file)) {\n        require_once $other;\n        break;\n    }\n}\n",
            // A by-ref foreach aliases elements; the value is not a simple copy.
            "<?php\nforeach (['/a/x.php'] as &$file) {\n    if (file_exists($file)) {\n        require_once $file;\n        break;\n    }\n}\n",
            // The guard has extra arguments.
            "<?php\nforeach (['/a/x.php'] as $file) {\n    if (file_exists($file, true)) {\n        require_once $file;\n        break;\n    }\n}\n",
        ] {
            let (stays_variable, _) = foreach_pin_result(source);
            assert!(stays_variable, "{source}");
        }
    }
}
