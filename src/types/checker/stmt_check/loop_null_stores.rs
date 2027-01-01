//! Purpose:
//! Finds the scalar locals a loop body can set to `null`, with the body's guards applied.
//!
//! Called from:
//! - `loop_entry::stabilize_loop_storage()`, before the loop body is checked.
//!
//! Key details:
//! - A guard holds only from the point it dominates: `$x = $y` is non-null inside
//!   `if ($y !== null)` or after `if ($y === null) { continue; }`, and nullable anywhere else.
//! - Anything the walk does not follow resets the affected locals to their loop-wide type, so a
//!   store can be reported needlessly but a reachable `null` is not dropped.
//! - The walk repeats until no new local is found, since a copy can read a `null` that an earlier
//!   iteration stored: `$x = $y; $y = null;`.
//! - Expression types come from the caller's side-effect-free inference.

use std::cell::RefCell;
use std::collections::HashSet;

use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind};
use crate::types::{PhpType, TypeEnv};

use super::super::loop_storage::{
    collect_value_assignment_stmt, collect_value_assignments_from_expr, AssignedValue, LoopWrites,
};
use super::super::Checker;

/// Returns whether `ty` is `null` or a union with a `null` alternative.
///
/// `mixed` does not count: before the body check it often only means "not known yet", and boxing
/// for it would cost loops that never store `null` their raw storage.
fn is_nullable(ty: &PhpType) -> bool {
    *ty == PhpType::Void || Checker::union_contains_void(ty)
}

/// Forward walk over one loop body that carries the type each local has at the current point.
pub(super) struct NullStoreScan<'s, 'c> {
    /// The checker, shared with `infer`; neither borrow outlives one query.
    pub checker: &'s RefCell<&'c mut Checker>,
    /// Infers an expression without publishing its effects.
    pub infer: &'s mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
    /// The type each local can have anywhere in the loop.
    pub fixed: TypeEnv,
    /// The type each local has when the loop is entered.
    pub entry: &'s TypeEnv,
    /// The locals whose stores matter.
    pub candidates: HashSet<String>,
    /// Candidates that a possible `null` reaches.
    pub found: HashSet<String>,
    /// Found candidates with a store other than a literal `null`.
    pub copied: HashSet<String>,
    /// Locals that the loop returns.
    pub returned: HashSet<String>,
}

impl NullStoreScan<'_, '_> {
    /// Walks the loop and returns the candidates that a possible `null` reaches.
    ///
    /// A candidate that only a literal `null` reaches counts when the loop returns it: EIR lowering
    /// boxes the local itself, but too late for a return type inferred from the raw scalar.
    ///
    /// `guards_entry` tells whether `condition` runs before the first iteration; the condition of
    /// a `do … while` does not, so it proves nothing about the body.
    pub fn run(
        mut self, body: &[Stmt], update: Option<&Stmt>, condition: Option<&Expr>, guards_entry: bool,
    ) -> HashSet<String> {
        // A nullable local that the loop also rewrites joins to `mixed`, which hides its `null`.
        for (name, ty) in &mut self.fixed {
            if let Some(entry) = self.entry.get(name).filter(|entry| is_nullable(entry)) {
                if *ty == PhpType::Mixed { *ty = entry.clone(); }
            }
        }
        loop {
            let known = self.found.len();
            self.pass(body, update, condition, guards_entry);
            if self.found.len() == known { break; }
            // The next iteration reads these locals with the `null` this one stored.
            for name in &self.found {
                let Some(entry) = self.entry.get(name) else { continue; };
                let ty = self.checker.borrow().normalize_union_type(vec![entry.clone(), PhpType::Void]);
                self.fixed.insert(name.clone(), ty);
            }
        }
        let Self { found, copied, returned, .. } = self;
        found.into_iter().filter(|name| copied.contains(name) || returned.contains(name)).collect()
    }

    /// Walks the condition, body and update once from the loop-wide types.
    fn pass(
        &mut self, body: &[Stmt], update: Option<&Stmt>, condition: Option<&Expr>, guards_entry: bool,
    ) {
        let mut env = self.fixed.clone();
        if let Some(condition) = condition {
            let (holds, _) = self.condition(condition, &env);
            if guards_entry { env = holds; }
        }
        self.block(body, &mut env);
        if let Some(update) = update {
            self.stmt(update, &mut self.fixed.clone());
        }
    }

    /// Walks statements in order; returns `false` when the end of the list is unreachable.
    fn block(&mut self, body: &[Stmt], env: &mut TypeEnv) -> bool {
        body.iter().all(|stmt| self.stmt(stmt, env))
    }

    /// Applies one statement to `env`; returns `false` when the next statement is unreachable.
    fn stmt(&mut self, stmt: &Stmt, env: &mut TypeEnv) -> bool {
        match &stmt.kind {
            StmtKind::Assign { name, value } => {
                self.effects(value, env);
                let ty = self.store(name, value, env);
                self.bind(name, ty, env);
            }
            StmtKind::ExprStmt(expr) => {
                self.effects(expr, env);
                return !self.checker.borrow().expr_is_declared_never_call(expr);
            }
            StmtKind::Echo(expr) => self.effects(expr, env),
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.effects(value, env);
                    if let ExprKind::Variable(name) = &value.kind { self.returned.insert(name.clone()); }
                }
                return false;
            }
            StmtKind::Throw(value) => {
                self.effects(value, env);
                return false;
            }
            StmtKind::Break(_) | StmtKind::Continue(_) => return false,
            StmtKind::Synthetic(body) | StmtKind::NamespaceBlock { body, .. } => {
                return self.block(body, env);
            }
            StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
                let clauses = std::iter::once((condition, then_body))
                    .chain(elseif_clauses.iter().map(|(condition, body)| (condition, body)));
                let mut exits = Vec::new();
                let mut rest = env.clone();
                for (condition, body) in clauses {
                    let (mut holds, fails) = self.condition(condition, &rest);
                    if self.block(body, &mut holds) { exits.push(holds); }
                    rest = fails;
                }
                if else_body.as_ref().is_none_or(|body| self.block(body, &mut rest)) {
                    exits.push(rest);
                }
                let Some(joined) = exits.into_iter().reduce(|left, right| self.join(left, &right))
                else { return false; };
                *env = joined;
            }
            StmtKind::While { condition, body } => {
                self.forget_stmt(stmt, env);
                let (mut holds, _) = self.condition(condition, env);
                self.block(body, &mut holds);
            }
            StmtKind::DoWhile { condition, body } => {
                self.forget_stmt(stmt, env);
                self.block(body, &mut env.clone());
                self.condition(condition, env);
            }
            StmtKind::For { init, condition, update, body } => {
                if let Some(init) = init { self.stmt(init, env); }
                self.forget_stmt(stmt, env);
                let mut holds = match condition {
                    Some(condition) => self.condition(condition, env).0,
                    None => env.clone(),
                };
                self.block(body, &mut holds);
                if let Some(update) = update { self.stmt(update, &mut env.clone()); }
            }
            StmtKind::Foreach { array, body, .. } => {
                self.effects(array, env);
                self.forget_stmt(stmt, env);
                self.block(body, &mut env.clone());
            }
            StmtKind::Switch { subject, cases, default } => {
                self.effects(subject, env);
                self.forget_stmt(stmt, env);
                for (values, body) in cases {
                    for value in values { self.effects(value, &mut env.clone()); }
                    self.block(body, &mut env.clone());
                }
                if let Some(body) = default { self.block(body, &mut env.clone()); }
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                self.forget_stmt(stmt, env);
                self.block(try_body, &mut env.clone());
                for catch in catches { self.block(&catch.body, &mut env.clone()); }
                if let Some(body) = finally_body { self.block(body, &mut env.clone()); }
            }
            StmtKind::IncludeOnceGuard { body, .. } => {
                self.forget_stmt(stmt, env);
                self.block(body, &mut env.clone());
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                self.forget_stmt(stmt, env);
                self.block(then_body, &mut env.clone());
                if let Some(body) = else_body { self.block(body, &mut env.clone()); }
            }
            _ => {
                let mut writes = LoopWrites::default();
                collect_value_assignment_stmt(stmt, &mut writes);
                self.stores(&writes, env);
                self.forget_stmt(stmt, env);
            }
        }
        true
    }

    /// Evaluates a condition and returns the types where it holds and where it fails.
    fn condition(&mut self, condition: &Expr, env: &TypeEnv) -> (TypeEnv, TypeEnv) {
        let mut holds = env.clone();
        self.effects(condition, &mut holds);
        let mut fails = holds.clone();
        let guards = {
            let mut guard = self.checker.borrow_mut();
            let checker: &mut Checker = &mut guard;
            checker.member_receiver_analysis_scopes.push((
                checker.current_function.clone(), checker.current_loop_storage_scope.clone(),
            ));
            let guards = checker.guard_narrowings(condition, &holds);
            let _ = checker.member_receiver_analysis_scopes.pop();
            guards.unwrap_or_default()
        };
        // A property place can change behind any call, so only plain locals are followed.
        for guard in guards.into_iter().filter(|guard| !guard.var.starts_with('\u{1}')) {
            holds.insert(guard.var.clone(), guard.then_ty);
            fails.insert(guard.var, guard.else_ty);
        }
        (holds, fails)
    }

    /// Checks the stores inside an expression, then forgets every local it can rebind.
    fn effects(&mut self, expr: &Expr, env: &mut TypeEnv) {
        let mut writes = LoopWrites::default();
        collect_value_assignments_from_expr(expr, &mut writes);
        self.stores(&writes, env);
        let written = self.checker.borrow().boolean_operand_local_writes(expr);
        match written {
            Some(names) => for name in &names { self.forget(name, env); },
            None => *env = self.fixed.clone(),
        }
    }

    /// Checks every collected store against the types in `env`.
    fn stores(&mut self, writes: &LoopWrites<'_>, env: &TypeEnv) {
        for (name, value) in &writes.values {
            if let AssignedValue::Expr(value) = value { self.store(name, value, env); }
        }
    }

    /// Reports `name` when it is a candidate and `value` can be `null`; returns the value's type.
    fn store(&mut self, name: &str, value: &Expr, env: &TypeEnv) -> Option<PhpType> {
        let ty = (self.infer)(value, env);
        if self.candidates.contains(name) && ty.as_ref().is_some_and(is_nullable) {
            self.found.insert(name.to_string());
            if !matches!(value.kind, ExprKind::Null) { self.copied.insert(name.to_string()); }
        }
        ty
    }

    /// Gives `name` the type just stored, or its loop-wide type when that is unknown.
    fn bind(&self, name: &str, ty: Option<PhpType>, env: &mut TypeEnv) {
        match ty {
            Some(ty) => { env.insert(name.to_string(), ty); }
            None => self.forget(name, env),
        }
    }

    /// Resets one local to the type it can have anywhere in the loop.
    fn forget(&self, name: &str, env: &mut TypeEnv) {
        match self.fixed.get(name) {
            Some(ty) => { env.insert(name.to_string(), ty.clone()); }
            None => { env.remove(name); }
        }
    }

    /// Resets every local that a statement, nested bodies included, can rebind.
    fn forget_stmt(&self, stmt: &Stmt, env: &mut TypeEnv) {
        let mut writes = LoopWrites::default();
        collect_value_assignment_stmt(stmt, &mut writes);
        let called: Option<Vec<_>> = writes.calls.iter()
            .map(|call| self.checker.borrow().boolean_operand_local_writes(call)).collect();
        let Some(called) = called.filter(|_| !writes.unbind_all && !writes.runtime_include) else {
            *env = self.fixed.clone();
            return;
        };
        for name in called.iter().flatten() { self.forget(name, env); }
        let direct = writes.values.iter().map(|(name, _)| *name)
            .chain(writes.references.iter().copied()).chain(writes.containers.iter().copied())
            .chain(writes.taken_references.iter().copied())
            .chain(writes.unbound.iter().copied()).chain(writes.shared_bindings.iter().copied());
        for name in direct { self.forget(name, env); }
    }

    /// Joins the types of two paths that reach the same statement.
    fn join(&self, mut left: TypeEnv, right: &TypeEnv) -> TypeEnv {
        let names: Vec<_> = left.keys().chain(right.keys()).cloned().collect();
        for name in names {
            match (left.get(&name), right.get(&name)) {
                (Some(a), Some(b)) if a == b => {}
                (Some(a), Some(b)) => {
                    let joined = self.checker.borrow().normalize_union_type(vec![a.clone(), b.clone()]);
                    left.insert(name, joined);
                }
                _ => self.forget(&name, &mut left),
            }
        }
        left
    }
}
