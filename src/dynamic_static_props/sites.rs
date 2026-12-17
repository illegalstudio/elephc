//! Purpose:
//! Rewrites each `$class::$property` site (a static property reached through a run-time class
//! name or object) into ONE call of a per-property dispatch function, so a site costs the same
//! however many classes declare the property.
//!
//! Called from:
//! - `crate::dynamic_static_props::rewrite()`, once per class scope and once for global code.
//!
//! Key details:
//! - Operations: `Get` (a read), `Quiet` (a read under `isset`/`empty`/`??`: absent is null, never
//!   an error), `Set` (an assignment, which returns the stored value) and `Ref` (the place, handed
//!   out by a by-reference-returning function, for element writes, `=&`, `unset`, by-reference
//!   `foreach` and arguments). Compound assignment and `++`/`--` are already a read feeding a write
//!   when they reach this pass, so they become a `Get` inside a `Set`.
//! - A site is the operands in php's order plus one call: the receiver is evaluated once, a value
//!   after it, and the lookup (which may throw) runs inside the call, after both. A missing class
//!   is checked before the value is evaluated, like php does for a write.
//! - A class scope calls the `self::` method generated into that class (so a private or protected
//!   static is reachable from inside its class), global code the global function (see `build.rs`).

use std::cell::Cell;
use std::collections::BTreeSet;

use crate::parser::ast::{
    visit::NodeMut, Expr, ExprKind, StaticReceiver, Stmt, StmtKind,
};
use crate::span::Span;
use crate::synthetic_class::{e_call, e_null, e_self_call, e_var, s_assign, s_expr, s_ref_assign};

use super::build::function_name;

/// The kind of access one dispatch function performs.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Op {
    Get,
    Quiet,
    Set,
    Ref,
    RefSet,
}

impl Op {
    /// The word naming the operation in a generated function's name.
    pub(super) fn word(self) -> &'static str {
        match self {
            Op::Get => "get",
            Op::Quiet => "quiet",
            Op::Set => "set",
            Op::Ref => "ref",
            Op::RefSet => "refset",
        }
    }
}

thread_local! {
    /// Counter naming the hoisted temporaries.
    static TEMP_COUNTER: Cell<usize> = const { Cell::new(0) };
}

/// The walker state: the class table, the scope the visited code belongs to, and the dispatch
/// functions that scope's sites need.
pub(super) struct Rewriter {
    pub in_class: bool,
    /// By-reference flags of each user function's parameters, keyed by lowercased name.
    pub user_fns: std::collections::HashMap<String, Vec<bool>>,
    pub used: BTreeSet<(Op, String)>,
}

/// Returns a fresh hoisted-temporary name.
fn temp_name() -> String {
    let n = TEMP_COUNTER.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    format!("__elephc_dsp_t{n}")
}

/// Whether `expr` is a static property access through a run-time receiver.
fn is_pair(expr: &Expr) -> bool {
    matches!(
        &expr.kind,
        ExprKind::StaticPropertyAccess { receiver: StaticReceiver::Dynamic(_), .. }
    )
}

/// Whether `expr` is a pair or an element/property chain rooted in one.
fn has_root_pair(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::ArrayAccess { array, .. } => has_root_pair(array),
        ExprKind::PropertyAccess { object, .. } => has_root_pair(object),
        _ => is_pair(expr),
    }
}

/// Calls `f` on the pair at the root of `expr`'s element/property chain.
fn with_root(expr: &mut Expr, f: &mut dyn FnMut(&mut Expr)) {
    if is_pair(expr) {
        f(expr);
        return;
    }
    match &mut expr.kind {
        ExprKind::ArrayAccess { array, .. } => with_root(array, f),
        ExprKind::PropertyAccess { object, .. } => with_root(object, f),
        _ => {}
    }
}

/// Moves the receiver, property name and span out of a pair node.
fn split_pair(expr: &mut Expr) -> (Expr, String, Span) {
    let span = expr.span;
    match std::mem::replace(&mut expr.kind, ExprKind::Null) {
        ExprKind::StaticPropertyAccess { receiver: StaticReceiver::Dynamic(receiver), property } => {
            (*receiver, property, span)
        }
        _ => unreachable!("split_pair is only called on a dynamic static property access"),
    }
}

impl Rewriter {
    /// Builds the one call a site becomes, recording that the scope needs `op` for `property`.
    fn call(&mut self, op: Op, receiver: Expr, property: &str, extra: Vec<Expr>) -> Expr {
        self.used.insert((op, property.to_string()));
        let name = function_name(op, property);
        let mut args = vec![receiver];
        args.extend(extra);
        if self.in_class { e_self_call(&name, args) } else { e_call(&name, args) }
    }

    /// Wraps a write's receiver so a missing class throws before the value is evaluated.
    fn checked(&self, receiver: Expr) -> Expr {
        e_call("__elephc_dsp_cls", vec![receiver])
    }

    /// Replaces the pair at the root of `expr` with `$tmp` and returns `$tmp = &ref(receiver)`.
    fn hoist_ref(&mut self, expr: &mut Expr) -> Option<Stmt> {
        if !has_root_pair(expr) {
            return None;
        }
        let tmp = temp_name();
        let mut hoisted = None;
        with_root(expr, &mut |root| {
            let (receiver, property, span) = split_pair(root);
            let call = self.call(Op::Ref, receiver, &property, Vec::new());
            hoisted = Some(s_ref_assign(&tmp, call));
            *root = Expr::new(ExprKind::Variable(tmp.clone()), span);
        });
        hoisted
    }

    /// Rewrites one visited node of a scope's code.
    pub(super) fn on_node(&mut self, node: NodeMut<'_>) {
        match node {
            NodeMut::Stmt(stmt) => self.on_stmt(stmt),
            NodeMut::Expr(expr) => self.on_expr(expr),
        }
    }

    /// Rewrites the statement forms that name a dynamic static property directly.
    fn on_stmt(&mut self, stmt: &mut Stmt) {
        let span = stmt.span;
        let kind = std::mem::replace(&mut stmt.kind, StmtKind::Synthetic(Vec::new()));
        stmt.kind = self.stmt_kind(kind, span);
    }

    /// Returns the replacement of one statement kind (the kind itself when nothing applies).
    fn stmt_kind(&mut self, kind: StmtKind, span: Span) -> StmtKind {
        match kind {
            StmtKind::StaticPropertyAssign { receiver: StaticReceiver::Dynamic(receiver), property, value } => {
                let receiver = self.checked(*receiver);
                StmtKind::ExprStmt(self.call(Op::Set, receiver, &property, vec![value]))
            }
            StmtKind::StaticPropertyArrayPush { receiver: StaticReceiver::Dynamic(receiver), property, value } => {
                let (recv, val, tmp) = (temp_name(), temp_name(), temp_name());
                let receiver = self.checked(*receiver);
                let place = self.call(Op::Ref, e_var(&recv), &property, Vec::new());
                self.used.insert((Op::Ref, property));
                StmtKind::Synthetic(vec![
                    s_assign(&recv, receiver),
                    s_assign(&val, value),
                    s_ref_assign(&tmp, place),
                    Stmt::new(StmtKind::ArrayPush { array: tmp, value: e_var(&val) }, span),
                ])
            }
            StmtKind::StaticPropertyArrayAssign {
                receiver: StaticReceiver::Dynamic(receiver), property, index, value,
            } => {
                let (recv, idx, val, tmp) = (temp_name(), temp_name(), temp_name(), temp_name());
                let receiver = self.checked(*receiver);
                let place = self.call(Op::Ref, e_var(&recv), &property, Vec::new());
                StmtKind::Synthetic(vec![
                    s_assign(&recv, receiver),
                    s_assign(&idx, index),
                    s_assign(&val, value),
                    s_ref_assign(&tmp, place),
                    Stmt::new(
                        StmtKind::ArrayAssign { array: tmp, index: e_var(&idx), value: e_var(&val) },
                        span,
                    ),
                ])
            }
            StmtKind::RefAssign { target, mut source } => match self.hoist_ref(&mut source) {
                Some(hoisted) => StmtKind::Synthetic(vec![hoisted, Stmt::new(StmtKind::RefAssign { target, source }, span)]),
                None => StmtKind::RefAssign { target, source },
            },
            StmtKind::Foreach { mut array, key_var, value_var, value_by_ref: true, body } => {
                let hoisted = self.hoist_ref(&mut array);
                let foreach = Stmt::new(
                    StmtKind::Foreach { array, key_var, value_var, value_by_ref: true, body },
                    span,
                );
                match hoisted {
                    Some(hoisted) => StmtKind::Synthetic(vec![hoisted, foreach]),
                    None => foreach.kind,
                }
            }
            StmtKind::ExprStmt(mut expr) if is_unset_call(&expr) => {
                let mut hoisted = Vec::new();
                if let ExprKind::FunctionCall { args, .. } = &mut expr.kind {
                    for arg in args.iter_mut().filter(|arg| !is_pair(arg)) {
                        hoisted.extend(self.hoist_ref(arg));
                    }
                }
                if hoisted.is_empty() {
                    StmtKind::ExprStmt(expr)
                } else {
                    hoisted.push(Stmt::new(StmtKind::ExprStmt(expr), span));
                    StmtKind::Synthetic(hoisted)
                }
            }
            other => other,
        }
    }

    /// Rewrites the expression forms that read, assign or pass a dynamic static property.
    fn on_expr(&mut self, expr: &mut Expr) {
        let span = expr.span;
        match &mut expr.kind {
            ExprKind::FunctionCall { name, args }
                if matches!(name.as_str().to_ascii_lowercase().as_str(), "isset" | "empty") =>
            {
                let is_isset = name.as_str().eq_ignore_ascii_case("isset");
                let mut present = Vec::new();
                for arg in args.iter_mut().filter(|arg| has_root_pair(arg)) {
                    self.quiet_root(arg);
                    if is_isset {
                        present.push(arg.clone());
                    }
                }
                if is_isset && !present.is_empty() && present.len() == args.len() {
                    let tests: Vec<Expr> = present.into_iter().map(not_null).collect();
                    *expr = tests
                        .into_iter()
                        .reduce(|left, right| {
                            Expr::new(
                                ExprKind::BinaryOp {
                                    left: Box::new(left),
                                    op: crate::parser::ast::BinOp::And,
                                    right: Box::new(right),
                                },
                                span,
                            )
                        })
                        .expect("at least one isset operand");
                }
            }
            ExprKind::NullCoalesce { value, .. } if has_root_pair(value) => self.quiet_root(value),
            ExprKind::Assignment { target, value, result_target, prelude, conditional_value_temp }
                if is_pair(target) =>
            {
                let (receiver, property, _) = split_pair(target);
                let receiver = self.checked(receiver);
                let value = std::mem::replace(value.as_mut(), Expr::new(ExprKind::Null, span));
                let write = self.call(Op::Set, receiver, &property, vec![value]);
                // The write is the call's value (php's assigned, coerced value), so a re-read of
                // the place as the result is redundant; a captured old value stays the result.
                let keep = result_target
                    .take()
                    .filter(|result| matches!(result.kind, ExprKind::Variable(_)));
                let prelude = std::mem::take(prelude);
                let conditional = conditional_value_temp.take();
                *expr = Expr::new(
                    ExprKind::Assignment {
                        target: Box::new(Expr::new(ExprKind::Variable(temp_name()), span)),
                        value: Box::new(write),
                        result_target: keep,
                        prelude,
                        conditional_value_temp: conditional,
                    },
                    span,
                );
            }
            ExprKind::FunctionCall { name, .. }
                if name.as_str().starts_with("__elephc_dsp_") => {}
            ExprKind::FunctionCall { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::StaticMethodCall { .. }
            | ExprKind::NewObject { .. } => self.copy_in_out_args(expr),
            ExprKind::StaticPropertyAccess { receiver: StaticReceiver::Dynamic(_), .. } => {
                let (receiver, property, _) = split_pair(expr);
                *expr = self.call(Op::Get, receiver, &property, Vec::new());
            }
            _ => {}
        }
    }

    /// By-reference flags of the parameters of the callee `call` names: a user function or method
    /// from the program's declarations, a builtin from the builtin signatures.
    fn ref_flags(&self, call: &Expr) -> Vec<bool> {
        match &call.kind {
            ExprKind::FunctionCall { name, .. } => {
                let key = name.as_str().trim_start_matches('\\').to_ascii_lowercase();
                if let Some(flags) = self.user_fns.get(&key) {
                    return flags.clone();
                }
                crate::types::builtin_call_sig(&crate::names::php_symbol_key(&key))
                    .map(|sig| sig.ref_params)
                    .unwrap_or_default()
            }
            ExprKind::MethodCall { method, .. } | ExprKind::StaticMethodCall { method, .. } => {
                self.user_fns.get(&format!("::{}", method.to_ascii_lowercase())).cloned().unwrap_or_default()
            }
            ExprKind::NewObject { .. } => {
                self.user_fns.get("::__construct").cloned().unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// Rewrites the by-reference arguments of a call that name a dynamic static property.
    ///
    /// A bare `$c::$p` argument is copied in and written back through the guarded store:
    /// `$tmp = get(R); r = f($tmp); refset(R, $tmp)`, as a typed static is handled by name
    /// (`$tmp = place; f($tmp); place = $tmp`), so php's coercion and its typed-reference
    /// TypeError apply to what the callee left behind. An element or property chain rooted in the
    /// pair takes the by-reference function's place instead. The whole call becomes an assignment
    /// expression whose prelude runs the copy-in, the call and the write-back in order.
    fn copy_in_out_args(&mut self, expr: &mut Expr) {
        let span = expr.span;
        let flags = self.ref_flags(expr);
        let (ExprKind::FunctionCall { args, .. }
        | ExprKind::MethodCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }) = &mut expr.kind
        else {
            return;
        };
        let mut pre = Vec::new();
        let mut post = Vec::new();
        for (index, arg) in args.iter_mut().enumerate() {
            if !flags.get(index).copied().unwrap_or(false) {
                continue;
            }
            if is_pair(arg) {
                let arg_span = arg.span;
                let (receiver, property, _) = split_pair(arg);
                let (recv, tmp) = (temp_name(), temp_name());
                pre.push(s_assign(&recv, self.checked(receiver)));
                pre.push(s_assign(&tmp, self.call(Op::Get, e_var(&recv), &property, Vec::new())));
                post.push(s_expr(self.call(Op::RefSet, e_var(&recv), &property, vec![e_var(&tmp)])));
                // The write-back reaches `set` through `refset`.
                self.used.insert((Op::Set, property));
                *arg = Expr::new(ExprKind::Variable(tmp), arg_span);
            } else if has_root_pair(arg) {
                pre.extend(self.hoist_ref(arg));
            }
        }
        if pre.is_empty() {
            return;
        }
        let result = temp_name();
        let call = std::mem::replace(expr, Expr::new(ExprKind::Null, span));
        pre.push(s_assign(&result, call));
        pre.extend(post);
        *expr = Expr::new(
            ExprKind::Assignment {
                target: Box::new(Expr::new(ExprKind::Variable(temp_name()), span)),
                value: Box::new(Expr::new(ExprKind::Variable(result), span)),
                result_target: None,
                prelude: pre,
                conditional_value_temp: None,
            },
            span,
        );
    }

    /// Replaces the pair at the root of `expr` with its quiet read.
    fn quiet_root(&mut self, expr: &mut Expr) {
        with_root(expr, &mut |root| {
            let (receiver, property, _) = split_pair(root);
            *root = self.call(Op::Quiet, receiver, &property, Vec::new());
        });
    }
}

/// Whether `expr` is the `unset(...)` call.
fn is_unset_call(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::FunctionCall { name, .. } if name.as_str().eq_ignore_ascii_case("unset"))
}

/// Builds `(operand ?? null) !== null`, which is `isset(operand)` for an operand that is not a
/// plain variable.
fn not_null(operand: Expr) -> Expr {
    let span = operand.span;
    let coalesced = Expr::new(
        ExprKind::NullCoalesce { value: Box::new(operand), default: Box::new(e_null()) },
        span,
    );
    Expr::new(
        ExprKind::BinaryOp {
            left: Box::new(coalesced),
            op: crate::parser::ast::BinOp::StrictNotEq,
            right: Box::new(e_null()),
        },
        span,
    )
}
