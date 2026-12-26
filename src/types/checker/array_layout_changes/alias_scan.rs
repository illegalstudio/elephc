//! Purpose:
//! Finds, for every key-preserving sort call of one body, the exact set of locals that share the
//! receiver's cell, and drops the call when that set is not known.
//!
//! Called from:
//! - `Checker::install_key_sort_alias_sites`, when the checker enters a function, method,
//!   closure, or top-level body.
//!
//! Key details:
//! - Syntactic and flow-aware. `=&` between plain locals joins sets, `unset` ends them, and a
//!   control-flow join keeps a set only when every edge agrees (see `RefAliasGroups`).
//! - A loop body or an exception region runs with the alias sets of a later iteration or of
//!   whichever statement threw. Every name rebound or unset there is imprecise for the whole body,
//!   as is every name a statement nested in an expression rebinds.
//! - By-reference parameters and captures, `global`, `static`, by-reference `foreach`,
//!   references to elements or properties, `&$x` expressions, and bare variables passed to a call
//!   that is not a registry builtin are imprecise: other code may keep the cell.
//! - `eval()`, `extract()`, `compact()`, `get_defined_vars()`, `parse_str()`, and a runtime
//!   `include` can rebind any local, so a body using them records no call at all.
//! - A call inside an operand that may be skipped (`?:` branches, the right side of `&&`, `||`,
//!   and `??`, `match` arms) is not recorded as unconditional. A key sort there is listed under
//!   the outermost such expression, which promotes the receiver before any operand runs.

use std::collections::{HashMap, HashSet};

use crate::names::php_symbol_key;
use crate::parser::ast::{ArrayEntry, BinOp, Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;

use super::alias_groups::RefAliasGroups;
use super::{changes_array_layout, KEY_SORTS};

/// Call-shaped language constructs that never keep a reference to their operands.
const LANGUAGE_CONSTRUCTS: &[&str] = &["unset", "isset", "empty", "exit", "die"];

/// Builtins that can read or rebind arbitrary locals of the calling scope.
const SCOPE_BUILTINS: &[&str] = &["eval", "extract", "compact", "get_defined_vars", "parse_str"];

/// The layout-changing calls of one body: where they always run, and which receivers have an
/// exactly known alias set.
#[derive(Clone, Debug, Default)]
pub(crate) struct KeySortAliasSites {
    sites: HashMap<Span, Vec<String>>,
    unconditional: HashSet<Span>,
    /// Outermost conditional expression -> the key sorts in its skippable operands.
    guarded: HashMap<Span, Vec<Expr>>,
    /// The spans of every call listed in `guarded`.
    guarded_calls: HashSet<Span>,
}

impl KeySortAliasSites {
    /// Returns the key sorts that the conditional expression at `span` may skip.
    pub(crate) fn guarded_sorts(&self, span: Span) -> Option<&[Expr]> {
        self.guarded.get(&span).map(Vec::as_slice)
    }

    /// Reports whether the call at `span` is a key sort an enclosing expression may skip.
    pub(crate) fn is_guarded(&self, span: Span) -> bool {
        self.guarded_calls.contains(&span)
    }

    /// Reports whether the call at `span` runs whenever its statement runs.
    ///
    /// A call in a `?:` branch, after `&&`, `||`, or `??`, or in a `match` arm may be skipped,
    /// and the checker's view of the skipped path would disagree with lowering.
    pub(crate) fn runs_unconditionally(&self, span: Span) -> bool {
        self.unconditional.contains(&span)
    }

    /// Returns the locals that share the receiver's cell at the sort call `span`.
    ///
    /// `None` means the scan did not see this call, or saw it with an inexact alias set.
    pub(crate) fn exact_members(&self, span: Span) -> Option<&[String]> {
        self.sites.get(&span).map(Vec::as_slice)
    }
}

/// Scans one body. `imprecise` lists the names that start shared with code outside the body:
/// by-reference parameters and captured references.
pub(crate) fn find_key_sort_alias_sites<'a>(
    body: &[Stmt],
    imprecise: impl IntoIterator<Item = &'a String>,
) -> KeySortAliasSites {
    let mut scan = Scan::default();
    for name in imprecise {
        scan.groups.mark_imprecise(name);
    }
    scan.block(body);
    if scan.scope_escape {
        return KeySortAliasSites::default();
    }
    let guarded_calls = scan.guarded.values().flatten().map(|call| call.span).collect();
    KeySortAliasSites {
        sites: scan.sites,
        unconditional: scan.unconditional,
        guarded: scan.guarded,
        guarded_calls,
    }
}

/// Walk state: the alias sets on the current path and the sort calls seen so far.
#[derive(Default)]
struct Scan {
    groups: RefAliasGroups,
    sites: HashMap<Span, Vec<String>>,
    unconditional: HashSet<Span>,
    /// How many conditionally evaluated operands enclose the expression being walked.
    conditional: u32,
    /// The outermost expression whose skippable operand is being walked.
    guard: Option<Span>,
    guarded: HashMap<Span, Vec<Expr>>,
    scope_escape: bool,
}

impl Scan {
    /// Walks a statement list in order.
    fn block(&mut self, body: &[Stmt]) {
        for stmt in body {
            self.stmt(stmt);
        }
    }

    /// Walks one statement. The match lists every kind so a new one cannot skip a capture.
    fn stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Echo(expr) | StmtKind::Throw(expr) | StmtKind::ExprStmt(expr) => {
                self.expr(expr);
                self.unset_effects(expr);
            }
            StmtKind::Return(expr) => {
                if let Some(expr) = expr {
                    self.expr(expr);
                }
            }
            StmtKind::Assign { value, .. }
            | StmtKind::TypedAssign { value, .. }
            | StmtKind::ArrayPush { value, .. }
            | StmtKind::ListUnpack { value, .. }
            | StmtKind::ConstDecl { value, .. }
            | StmtKind::StaticPropertyAssign { value, .. }
            | StmtKind::StaticPropertyArrayPush { value, .. } => self.expr(value),
            StmtKind::ArrayAssign { index, value, .. }
            | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
                self.expr(index);
                self.expr(value);
            }
            StmtKind::NestedArrayAssign { target, value } => {
                self.expr(target);
                self.expr(value);
            }
            StmtKind::PropertyAssign { object, value, .. }
            | StmtKind::PropertyArrayPush { object, value, .. } => {
                self.expr(object);
                self.expr(value);
            }
            StmtKind::PropertyArrayAssign { object, index, value, .. } => {
                self.expr(object);
                self.expr(index);
                self.expr(value);
            }
            StmtKind::RefAssign { target, source } => {
                if let ExprKind::Variable(source) = &source.kind {
                    self.groups.detach(target);
                    self.groups.join(target, source);
                } else {
                    self.expr(source);
                    self.groups.detach(target);
                    self.groups.mark_imprecise(target);
                }
            }
            StmtKind::Global { vars } => {
                for var in vars {
                    self.groups.detach(var);
                    self.groups.mark_imprecise(var);
                }
            }
            StmtKind::StaticVar { name, init } => {
                self.expr(init);
                self.groups.detach(name);
                self.groups.mark_imprecise(name);
            }
            StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
                self.expr(condition);
                let entry = self.groups.clone();
                let mut edges = Vec::new();
                self.block(then_body);
                edges.push(std::mem::replace(&mut self.groups, entry.clone()));
                for (condition, body) in elseif_clauses {
                    self.expr(condition);
                    self.block(body);
                    edges.push(std::mem::replace(&mut self.groups, entry.clone()));
                }
                match else_body {
                    Some(body) => {
                        self.block(body);
                        edges.push(std::mem::take(&mut self.groups));
                    }
                    None => edges.push(entry),
                }
                self.join(&edges);
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                let entry = self.groups.clone();
                self.block(then_body);
                let then_exit = std::mem::replace(&mut self.groups, entry.clone());
                if let Some(body) = else_body {
                    self.block(body);
                }
                let else_exit = std::mem::take(&mut self.groups);
                self.join(&[then_exit, else_exit]);
            }
            StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
                self.taint_rebound_in(stmt);
                let entry = self.groups.clone();
                self.expr(condition);
                self.block(body);
                let exit = std::mem::take(&mut self.groups);
                self.join(&[entry, exit]);
            }
            StmtKind::For { init, condition, update, body } => {
                if let Some(init) = init {
                    self.stmt(init);
                }
                self.taint_rebound_in(stmt);
                let entry = self.groups.clone();
                if let Some(condition) = condition {
                    self.expr(condition);
                }
                self.block(body);
                if let Some(update) = update {
                    self.stmt(update);
                }
                let exit = std::mem::take(&mut self.groups);
                self.join(&[entry, exit]);
            }
            StmtKind::Foreach { array, value_var, value_by_ref, body, .. } => {
                self.expr(array);
                if *value_by_ref {
                    self.groups.detach(value_var);
                    self.groups.mark_imprecise(value_var);
                    if let ExprKind::Variable(array) = &array.kind {
                        self.groups.mark_imprecise(array);
                    }
                }
                self.taint_rebound_in(stmt);
                let entry = self.groups.clone();
                self.block(body);
                let exit = std::mem::take(&mut self.groups);
                self.join(&[entry, exit]);
            }
            StmtKind::Switch { subject, cases, default } => {
                self.expr(subject);
                let entry = self.groups.clone();
                let mut edges = vec![entry.clone()];
                for (labels, body) in cases {
                    for label in labels {
                        self.expr(label);
                    }
                    self.block(body);
                    edges.push(std::mem::replace(&mut self.groups, entry.clone()));
                }
                if let Some(body) = default {
                    self.block(body);
                    edges.push(std::mem::replace(&mut self.groups, entry.clone()));
                }
                self.join(&edges);
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                self.taint_rebound_in(stmt);
                let entry = self.groups.clone();
                self.block(try_body);
                let mut edges = vec![entry.clone(), std::mem::replace(&mut self.groups, entry.clone())];
                for catch in catches {
                    if let Some(variable) = &catch.variable {
                        self.groups.detach(variable);
                    }
                    self.block(&catch.body);
                    edges.push(std::mem::replace(&mut self.groups, entry.clone()));
                }
                self.join(&edges);
                if let Some(body) = finally_body {
                    self.block(body);
                }
            }
            StmtKind::IncludeOnceGuard { body, .. } => {
                let entry = self.groups.clone();
                self.block(body);
                let exit = std::mem::take(&mut self.groups);
                self.join(&[entry, exit]);
            }
            StmtKind::NamespaceBlock { body, .. } | StmtKind::Synthetic(body) => self.block(body),
            StmtKind::Include { path, .. } => {
                self.expr(path);
                self.scope_escape = true;
            }
            StmtKind::Break(_)
            | StmtKind::Continue(_)
            | StmtKind::Goto(_)
            | StmtKind::GotoLabel(_)
            | StmtKind::IncludeOnceMark { .. }
            | StmtKind::NamespaceDecl { .. }
            | StmtKind::UseDecl { .. }
            | StmtKind::FunctionDecl { .. }
            | StmtKind::FunctionVariantGroup { .. }
            | StmtKind::FunctionVariantMark { .. }
            | StmtKind::ClassDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::PackedClassDecl { .. }
            | StmtKind::InterfaceDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::ExternFunctionDecl { .. }
            | StmtKind::ExternClassDecl { .. }
            | StmtKind::ExternGlobalDecl { .. } => {}
        }
    }

    /// Replaces the current sets with what every edge agrees on.
    fn join(&mut self, edges: &[RefAliasGroups]) {
        let refs = edges.iter().collect::<Vec<_>>();
        self.groups = RefAliasGroups::intersect(&refs);
    }

    /// Marks every name a loop or exception region rebinds by reference or unsets.
    fn taint_rebound_in(&mut self, stmt: &Stmt) {
        let mut names = HashSet::new();
        collect_rebound(std::slice::from_ref(stmt), false, &mut names);
        for name in &names {
            self.groups.mark_imprecise(name);
        }
    }

    /// Ends the alias sets of the plain locals an `unset(...)` statement names.
    fn unset_effects(&mut self, expr: &Expr) {
        if let Some(names) = unset_names(expr) {
            for name in names {
                self.groups.forget(name);
            }
        }
    }

    /// Walks `walk` as an operand of the expression at `span` that may not be evaluated.
    fn conditionally(&mut self, span: Option<Span>, walk: impl FnOnce(&mut Self)) {
        let outer = self.guard;
        self.guard = outer.or(span.filter(|span| span.identifies_a_node()));
        self.conditional += 1;
        walk(self);
        self.conditional -= 1;
        self.guard = outer;
    }

    /// Walks one expression, recording sort calls and every way it can share a local's cell.
    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Ternary { condition, then_expr, else_expr } => {
                self.expr(condition);
                self.conditionally(Some(expr.span), |scan| {
                    scan.expr(then_expr);
                    scan.expr(else_expr);
                });
                return;
            }
            ExprKind::ShortTernary { value, default } | ExprKind::NullCoalesce { value, default } => {
                self.expr(value);
                self.conditionally(Some(expr.span), |scan| scan.expr(default));
                return;
            }
            ExprKind::BinaryOp { left, op: BinOp::And | BinOp::Or | BinOp::NullCoalesce, right } => {
                self.expr(left);
                self.conditionally(Some(expr.span), |scan| scan.expr(right));
                return;
            }
            ExprKind::Match { subject, arms, default } => {
                self.expr(subject);
                self.conditionally(Some(expr.span), |scan| {
                    for (conditions, value) in arms {
                        for condition in conditions {
                            scan.expr(condition);
                        }
                        scan.expr(value);
                    }
                    if let Some(default) = default {
                        scan.expr(default);
                    }
                });
                return;
            }
            _ => {}
        }
        match &expr.kind {
            ExprKind::FunctionCall { name, args } => {
                let key = php_symbol_key(name.trim_start_matches('\\'));
                if SCOPE_BUILTINS.contains(&key.as_str()) {
                    self.scope_escape = true;
                }
                if changes_array_layout(&key) {
                    // A comparator closure built in the arguments captures the receiver before
                    // the call runs, with the layout it had there.
                    for arg in args {
                        self.taint_closure_captures(arg);
                    }
                    self.record_sort(expr, &key, args);
                }
                if crate::builtins::registry::lookup(&key).is_none()
                    && !LANGUAGE_CONSTRUCTS.contains(&key.as_str())
                {
                    self.taint_bare_arguments(args);
                }
            }
            ExprKind::MethodCall { args, .. }
            | ExprKind::NullsafeMethodCall { args, .. }
            | ExprKind::NullsafeDynamicMethodCall { args, .. }
            | ExprKind::StaticMethodCall { args, .. }
            | ExprKind::ClosureCall { args, .. }
            | ExprKind::ExprCall { args, .. }
            | ExprKind::NewObject { args, .. }
            | ExprKind::NewScopedObject { args, .. }
            | ExprKind::NewDynamic { args, .. }
            | ExprKind::NewDynamicObject { args, .. } => self.taint_bare_arguments(args),
            ExprKind::Closure { capture_refs, .. } => {
                for name in capture_refs {
                    self.groups.mark_imprecise(name);
                }
                return;
            }
            ExprKind::Reference(inner) => {
                if let ExprKind::Variable(name) = &inner.kind {
                    self.groups.mark_imprecise(name);
                }
            }
            ExprKind::ArrayLiteralMixed(entries) => {
                for entry in entries {
                    if let ArrayEntry::Reference(value) | ArrayEntry::KeyReference(_, value) = entry {
                        if let ExprKind::Variable(name) = &value.kind {
                            self.groups.mark_imprecise(name);
                        }
                    }
                }
            }
            ExprKind::Assignment { target, value, prelude, .. } => {
                let mut names = HashSet::new();
                collect_rebound(prelude, true, &mut names);
                for name in &names {
                    self.groups.mark_imprecise(name);
                }
                self.conditionally(None, |scan| scan.block(prelude));
                if matches!(value.kind, ExprKind::Reference(_)) {
                    if let ExprKind::Variable(name) = &target.kind {
                        self.groups.mark_imprecise(name);
                    }
                }
            }
            _ => {}
        }
        let mut children = Vec::new();
        crate::types::checker::loop_storage::visit_child_expressions(expr, &mut |child| {
            children.push(child);
        });
        for child in children {
            self.expr(child);
        }
    }

    /// Records the receiver's exact alias set at a key-sort call, when it has one.
    fn record_sort(&mut self, call: &Expr, key: &str, args: &[Expr]) {
        let span = call.span;
        let Some(receiver) = sort_receiver(args) else {
            return;
        };
        if self.conditional == 0 {
            self.unconditional.insert(span);
        } else {
            self.unconditional.remove(&span);
            if let Some(guard) = self.guard.filter(|_| KEY_SORTS.contains(&key)) {
                self.guarded.entry(guard).or_default().push(call.clone());
            }
        }
        if self.groups.is_exact(receiver) {
            self.sites.insert(span, self.groups.members(receiver));
        } else {
            self.sites.remove(&span);
        }
    }

    /// Marks the by-reference captures of every closure in `expr`, outside closure bodies.
    fn taint_closure_captures(&mut self, expr: &Expr) {
        if let ExprKind::Closure { capture_refs, .. } = &expr.kind {
            for name in capture_refs {
                self.groups.mark_imprecise(name);
            }
            return;
        }
        let mut children = Vec::new();
        crate::types::checker::loop_storage::visit_child_expressions(expr, &mut |child| {
            children.push(child);
        });
        for child in children {
            self.taint_closure_captures(child);
        }
    }

    /// Marks bare variables handed to a callee that could keep a reference to them.
    fn taint_bare_arguments(&mut self, args: &[Expr]) {
        for arg in args {
            let value = match &arg.kind {
                ExprKind::NamedArg { value, .. } => value.as_ref(),
                _ => arg,
            };
            if let ExprKind::Variable(name) = &value.kind {
                self.groups.mark_imprecise(name);
            }
        }
    }
}

/// Returns the plain local a sort call passes as `$array`.
///
/// A leading spread hides the receiver, so the call is not considered.
pub(super) fn sort_receiver(args: &[Expr]) -> Option<&str> {
    let named = args.iter().find_map(|arg| match &arg.kind {
        ExprKind::NamedArg { name, value }
            if name.trim_start_matches('$').eq_ignore_ascii_case("array") =>
        {
            Some(value.as_ref())
        }
        _ => None,
    });
    let receiver = match named {
        Some(receiver) => receiver,
        None => args
            .first()
            .filter(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)))?,
    };
    match &receiver.kind {
        ExprKind::Variable(name) => Some(name),
        _ => None,
    }
}

/// Returns the plain locals an `unset(...)` call names, or `None` for any other expression.
fn unset_names(expr: &Expr) -> Option<Vec<&String>> {
    let ExprKind::FunctionCall { name, args } = &expr.kind else {
        return None;
    };
    if php_symbol_key(name.trim_start_matches('\\')) != "unset" {
        return None;
    }
    Some(
        args.iter()
            .filter_map(|arg| match &arg.kind {
                ExprKind::Variable(var) => Some(var),
                _ => None,
            })
            .collect(),
    )
}

/// Collects the locals rebound by reference or unset inside loop and exception regions.
///
/// With `in_region` set, the statements themselves already run in such a region.
fn collect_rebound(body: &[Stmt], in_region: bool, names: &mut HashSet<String>) {
    for stmt in body {
        collect_rebound_stmt(stmt, in_region, names);
    }
}

/// Collects rebindings from one statement and the statement bodies nested in it.
fn collect_rebound_stmt(stmt: &Stmt, in_region: bool, names: &mut HashSet<String>) {
    match &stmt.kind {
        StmtKind::RefAssign { target, source } => {
            if in_region {
                names.insert(target.clone());
                if let ExprKind::Variable(source) = &source.kind {
                    names.insert(source.clone());
                }
            }
        }
        StmtKind::ExprStmt(expr) => {
            if in_region {
                if let Some(unset) = unset_names(expr) {
                    names.extend(unset.into_iter().cloned());
                }
            }
        }
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            collect_rebound(then_body, in_region, names);
            for (_, body) in elseif_clauses {
                collect_rebound(body, in_region, names);
            }
            if let Some(body) = else_body {
                collect_rebound(body, in_region, names);
            }
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            collect_rebound(then_body, in_region, names);
            if let Some(body) = else_body {
                collect_rebound(body, in_region, names);
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. } => collect_rebound(body, true, names),
        StmtKind::For { init, update, body, .. } => {
            if let Some(init) = init {
                collect_rebound_stmt(init, in_region, names);
            }
            if let Some(update) = update {
                collect_rebound_stmt(update, true, names);
            }
            collect_rebound(body, true, names);
        }
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                collect_rebound(body, in_region, names);
            }
            if let Some(body) = default {
                collect_rebound(body, in_region, names);
            }
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            collect_rebound(try_body, true, names);
            for catch in catches {
                collect_rebound(&catch.body, true, names);
            }
            if let Some(body) = finally_body {
                collect_rebound(body, true, names);
            }
        }
        StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::Synthetic(body) => collect_rebound(body, in_region, names),
        _ => {}
    }
}
