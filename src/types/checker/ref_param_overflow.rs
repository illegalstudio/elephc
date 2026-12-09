//! Purpose:
//! Decides which `int &$p` by-reference parameters must be boxed so an integer overflow promotes
//! to float like php instead of stopping the program.
//!
//! Called from:
//! - `Checker::scan_widened_ref_params`, before the forwarding fixpoint.
//!
//! Key details:
//! - Plain int locals follow one rule (`ir_passes::checked_int_sink`): a counter keeps a raw slot
//!   only when EVERY observation of it is an int, and otherwise stays boxed so `PHP_INT_MAX + 1`
//!   becomes `float(9.223372036854776E+18)`. A reference cell is shared with the caller, so the
//!   same decision has to be made for both sides before either body is lowered: the parameter
//!   is raw only when its observations in the callee AND in every caller variable passed to it
//!   are int-only.
//! - An observation is int-only when it is a statement-level `++`/`--`, a self-update such as
//!   `$p += e`, a comparison operand or an array index. Anything else (`echo`, a call argument,
//!   a return, a concatenation, a capture, a reference binding) is a mixed observation, which
//!   errs towards the boxed cell: it costs speed, never a value.
//! - A parameter with no store that can overflow (`++`, `--`, `+`, `-`, `*` into it) is left
//!   alone, so nothing changes for the ref params that never do arithmetic on themselves.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};
use crate::int_only_observation::Observation;
use crate::parser::ast::visit::{walk_nodes, Node};
use crate::parser::ast::{BinOp, Expr, ExprKind, Program, Stmt, StmtKind, TypeExpr};
use crate::span::Span;
use crate::types::traits::FlattenedClass;
use crate::types::PhpType;

use super::ref_param_widening::{by_ref_alias_groups, for_each_call, CallTarget};
use super::Checker;

/// One by-reference `int` parameter whose own body can overflow it.
struct Candidate {
    scope: String,
    param: String,
    position: usize,
}

/// One function or method body with its parameters.
struct OverflowBody<'a> {
    scope: String,
    params: Vec<(&'a str, bool, Option<&'a TypeExpr>)>,
    body: &'a [Stmt],
}

impl Checker {
    /// Adds to `widened` every `int &$p` that can overflow and is observed as a non-int.
    pub(super) fn widen_overflowing_int_ref_params(
        &self,
        program: &Program,
        classes: &[FlattenedClass],
        widened: &mut Vec<(String, String)>,
    ) {
        let mut bodies: Vec<OverflowBody<'_>> = Vec::new();
        for stmt in program {
            let StmtKind::FunctionDecl { name, .. } = &stmt.kind else {
                continue;
            };
            let key = self
                .canonical_function_name_folded(name)
                .unwrap_or_else(|| name.clone());
            let Some(decl) = self.fn_decls.get(&key) else {
                continue;
            };
            bodies.push(OverflowBody {
                scope: key,
                params: decl
                    .params
                    .iter()
                    .zip(decl.param_types.iter())
                    .zip(decl.ref_params.iter())
                    .map(|((name, type_expr), by_ref)| (name.as_str(), *by_ref, type_expr.as_ref()))
                    .collect(),
                body: &decl.body,
            });
        }
        for class in classes {
            for method in &class.methods {
                if !method.has_body {
                    continue;
                }
                bodies.push(OverflowBody {
                    scope: format!("{}::{}", class.name, method.name),
                    params: method
                        .params
                        .iter()
                        .map(|(name, type_expr, _, by_ref)| (name.as_str(), *by_ref, type_expr.as_ref()))
                        .collect(),
                    body: &method.body,
                });
            }
        }
        let already: HashSet<(&str, &str)> = widened
            .iter()
            .map(|(scope, param)| (scope.as_str(), param.as_str()))
            .collect();
        let mut candidates: Vec<Candidate> = Vec::new();
        let mut direct: Vec<(String, String)> = Vec::new();
        for body in &bodies {
            let by_ref_int: Vec<(usize, &str)> = body
                .params
                .iter()
                .enumerate()
                .filter(|(_, (name, by_ref, type_expr))| {
                    *by_ref
                        && !already.contains(&(body.scope.as_str(), *name))
                        && type_expr.is_some_and(|type_expr| {
                            self.resolve_type_expr(type_expr, Span::dummy()).ok()
                                == Some(PhpType::Int)
                        })
                })
                .map(|(position, (name, _, _))| (position, *name))
                .collect();
            if by_ref_int.is_empty() {
                continue;
            }
            let groups = by_ref_alias_groups(body.body, by_ref_int.iter().map(|(_, n)| *n).collect());
            for (position, name) in by_ref_int {
                let mut names: Vec<&str> = vec![name];
                if let Some((_, aliases)) = groups.iter().find(|(parameter, _)| *parameter == name) {
                    names.extend(aliases.iter().map(String::as_str));
                }
                if !has_overflow_capable_store(body.body, &names) {
                    continue;
                }
                if has_non_int_observation(&[body.body], &names, &HashSet::default()) {
                    direct.push((body.scope.clone(), name.to_string()));
                } else {
                    candidates.push(Candidate {
                        scope: body.scope.clone(),
                        param: name.to_string(),
                        position,
                    });
                }
            }
        }
        widened.extend(direct);
        if candidates.is_empty() {
            return;
        }
        let mut by_function: HashMap<String, Vec<usize>> = HashMap::default();
        let mut by_method: HashMap<String, Vec<usize>> = HashMap::default();
        for (index, candidate) in candidates.iter().enumerate() {
            match candidate.scope.rsplit_once("::") {
                Some((_, method)) => by_method
                    .entry(method.to_ascii_lowercase())
                    .or_default()
                    .push(index),
                None => by_function
                    .entry(candidate.scope.clone())
                    .or_default()
                    .push(index),
            }
        }
        let mut to_widen: HashSet<usize> = HashSet::default();
        for body in &bodies {
            self.widen_candidates_observed_by_callers(
                &[body.body],
                &candidates,
                &by_function,
                &by_method,
                &mut to_widen,
            );
        }
        let main: Vec<&[Stmt]> = program
            .iter()
            .filter(|stmt| {
                !matches!(
                    stmt.kind,
                    StmtKind::FunctionDecl { .. }
                        | StmtKind::ClassDecl { .. }
                        | StmtKind::EnumDecl { .. }
                        | StmtKind::InterfaceDecl { .. }
                        | StmtKind::TraitDecl { .. }
                )
            })
            .map(std::slice::from_ref)
            .collect();
        self.widen_candidates_observed_by_callers(
            &main,
            &candidates,
            &by_function,
            &by_method,
            &mut to_widen,
        );
        let mut chosen: Vec<usize> = to_widen.into_iter().collect();
        chosen.sort_unstable();
        for index in chosen {
            let candidate = &candidates[index];
            widened.push((candidate.scope.clone(), candidate.param.clone()));
        }
    }

    /// Marks every candidate that one caller scope feeds a variable observed as a non-int.
    fn widen_candidates_observed_by_callers<'a>(
        &self,
        slices: &[&'a [Stmt]],
        candidates: &[Candidate],
        by_function: &HashMap<String, Vec<usize>>,
        by_method: &HashMap<String, Vec<usize>>,
        to_widen: &mut HashSet<usize>,
    ) {
        let mut hits: Vec<(usize, &'a Expr)> = Vec::new();
        for slice in slices {
            for_each_call(slice, &mut |call| {
                let reached: Vec<usize> = match &call.target {
                    CallTarget::Function(name) => self
                        .canonical_function_name_folded(name)
                        .and_then(|key| by_function.get(&key).cloned())
                        .unwrap_or_default(),
                    CallTarget::Method { method, .. } => by_method
                        .get(&method.to_ascii_lowercase())
                        .cloned()
                        .unwrap_or_default(),
                    CallTarget::RefCapture(_) => Vec::new(),
                };
                for index in reached {
                    let candidate = &candidates[index];
                    for (position, arg) in call.args.iter().enumerate() {
                        let (named, value) = match &arg.kind {
                            ExprKind::NamedArg { name, value } => (Some(name.as_str()), &**value),
                            _ => (None, arg),
                        };
                        let passed = named.map_or(position == candidate.position, |named| {
                            named == candidate.param
                        });
                        if passed {
                            hits.push((index, value));
                        }
                    }
                }
            });
        }
        if hits.is_empty() {
            return;
        }
        let exempt: HashSet<usize> = hits
            .iter()
            .map(|(_, arg)| *arg as *const Expr as usize)
            .collect();
        let mut observed: HashMap<&str, bool> = HashMap::default();
        for (index, arg) in hits {
            let ExprKind::Variable(name) = &arg.kind else {
                // A property, element or static handed by reference: nothing here can follow
                // its other observations, so the cell is boxed.
                to_widen.insert(index);
                continue;
            };
            let seen = *observed
                .entry(name.as_str())
                .or_insert_with(|| has_non_int_observation(slices, &[name.as_str()], &exempt));
            if seen {
                to_widen.insert(index);
            }
        }
    }
}

/// Marks every read of `name` inside an `+ - *` tree assigned back to `name`
/// (`$x = $x + 5 + $extra`): the checked result goes straight into the int cell, which is the
/// store the IR sink accepts (`Observation::IntStore`), so the reads are not observations.
fn mark_self_update_leaves(
    value: &Expr,
    name: &str,
    allowed: &mut HashMap<usize, Observation>,
) {
    match &value.kind {
        ExprKind::BinaryOp { left, op: BinOp::Add | BinOp::Sub | BinOp::Mul, right } => {
            mark_self_update_leaves(left, name, allowed);
            mark_self_update_leaves(right, name, allowed);
        }
        ExprKind::Variable(n) if n == name => {
            allowed.insert(value as *const Expr as usize, Observation::SelfUpdate);
        }
        _ => {}
    }
}

/// Whether the occurrence at `address` was classified as an observation that keeps an int raw.
fn int_only(classified: &HashMap<usize, Observation>, address: usize) -> bool {
    classified
        .get(&address)
        .copied()
        .unwrap_or(Observation::Other)
        .is_int_only()
}

/// Whether the body can store a value into one of `names` that overflows an int: a `++`/`--`
/// or an assignment of `+`, `-` or `*`.
fn has_overflow_capable_store(body: &[Stmt], names: &[&str]) -> bool {
    let mut found = false;
    walk_nodes(body, &mut |node| match node {
        Node::Expr(expr) => {
            if let ExprKind::PreIncrement(name)
            | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name)
            | ExprKind::PostDecrement(name) = &expr.kind
            {
                found |= names.contains(&name.as_str());
            }
        }
        Node::Stmt(stmt) => {
            if let StmtKind::Assign { name, value } = &stmt.kind {
                found |= names.contains(&name.as_str())
                    && matches!(
                        &value.kind,
                        ExprKind::BinaryOp { op: BinOp::Add | BinOp::Sub | BinOp::Mul, .. }
                    );
            }
        }
    });
    found
}

/// Whether any of `names` is observed in a way that is not provably an int (see the module
/// notes). `exempt` holds argument expressions that are themselves the by-reference hand-over
/// to a candidate and so are not observations.
fn has_non_int_observation(
    slices: &[&[Stmt]],
    names: &[&str],
    exempt: &HashSet<usize>,
) -> bool {
    let is_name = |expr: &Expr| matches!(&expr.kind, ExprKind::Variable(n) if names.contains(&n.as_str()));
    let address = |expr: &Expr| expr as *const Expr as usize;
    let mut allowed: HashMap<usize, Observation> = HashMap::default();
    for slice in slices {
        walk_nodes(slice, &mut |node| match node {
            Node::Stmt(stmt) => match &stmt.kind {
                StmtKind::ExprStmt(expr) => {
                    if let ExprKind::PreIncrement(name)
                    | ExprKind::PostIncrement(name)
                    | ExprKind::PreDecrement(name)
                    | ExprKind::PostDecrement(name) = &expr.kind
                    {
                        if names.contains(&name.as_str()) {
                            allowed.insert(address(expr), Observation::StatementIncDec);
                        }
                    }
                }
                StmtKind::Assign { name, value } if names.contains(&name.as_str()) => {
                    mark_self_update_leaves(value, name, &mut allowed);
                }
                StmtKind::ArrayAssign { index, .. } if is_name(index) => {
                    allowed.insert(address(index), Observation::ArrayIndex);
                }
                _ => {}
            },
            Node::Expr(expr) => match &expr.kind {
                ExprKind::BinaryOp {
                    left,
                    op:
                        BinOp::Eq
                        | BinOp::NotEq
                        | BinOp::StrictEq
                        | BinOp::StrictNotEq
                        | BinOp::Lt
                        | BinOp::Gt
                        | BinOp::LtEq
                        | BinOp::GtEq,
                    right,
                } => {
                    for side in [left, right] {
                        if is_name(side) {
                            allowed.insert(address(side), Observation::Comparison);
                        }
                    }
                }
                ExprKind::ArrayAccess { index, .. } if is_name(index) => {
                    allowed.insert(address(index), Observation::ArrayIndex);
                }
                ExprKind::Cast { target: crate::parser::ast::CastType::Int, expr: operand }
                    if is_name(operand) =>
                {
                    allowed.insert(address(operand), Observation::IntCast);
                }
                _ => {}
            },
        });
    }
    let mut seen = false;
    for slice in slices {
        walk_nodes(slice, &mut |node| match node {
            Node::Stmt(stmt) => {
                if let StmtKind::RefAssign { target, .. } = &stmt.kind {
                    seen |= names.contains(&target.as_str());
                }
            }
            Node::Expr(expr) => match &expr.kind {
                ExprKind::Variable(name) => {
                    seen |= names.contains(&name.as_str())
                        && !int_only(&allowed, address(expr))
                        && !exempt.contains(&address(expr));
                }
                ExprKind::PreIncrement(name)
                | ExprKind::PostIncrement(name)
                | ExprKind::PreDecrement(name)
                | ExprKind::PostDecrement(name) => {
                    seen |= names.contains(&name.as_str()) && !int_only(&allowed, address(expr));
                }
                ExprKind::Closure { captures, capture_refs, .. } => {
                    seen |= captures
                        .iter()
                        .chain(capture_refs.iter())
                        .any(|captured| names.contains(&captured.as_str()));
                }
                _ => {}
            },
        });
    }
    seen
}
