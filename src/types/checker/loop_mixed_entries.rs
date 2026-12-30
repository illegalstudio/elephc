//! Purpose:
//! Finds the raw scalar locals whose later loop iterations read a value of another type that the
//! body stored, so the loop head types them `mixed`.
//!
//! Called from:
//! - Local assignment, list unpacking and `foreach` binding, which log the stores.
//! - `stmt_check::loop_entry::stabilize_loop_storage()`, which applies the recorded locals.
//! - The function, method and top-level drivers, which walk a body again when a walk found more.
//!
//! Key details:
//! - A store is judged where the body check types it, guards included. The stabilizer cannot do
//!   that: before the body check, `mixed` often only means that a type is not known yet.
//! - Integer arithmetic is typed `mixed` as well, because it may overflow to a float. Boxing for it
//!   would cost every counting loop its raw storage, so such a value counts as the int it nearly
//!   always is, also when it is read back through a local or returned by a closure that only does
//!   such arithmetic. `loop_overflow` types the reads of such a local instead. A float operand
//!   makes the result a float without any overflow, so that counts.
//! - The body was already checked against the raw scalar when the store is found, so the whole
//!   body is walked again. Entries of a scope only grow between walks, which bounds that.

use std::collections::{HashMap, HashSet};

use crate::parser::ast::{BinOp, Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;
use crate::types::{loop_storage_scope_is_within, PhpType, TypeEnv};

use super::loop_flow::LoopEvent;
use super::loop_overflow::OverflowDirections;
use super::Checker;

/// One local to type `mixed` at a loop head: `(function-like scope, loop span, local)`.
type LoopMixedEntry = (String, Span, String);

/// What the walks of each body found about the boxed values its loops carry.
#[derive(Clone, Default)]
pub(crate) struct LoopMixedEntries {
    /// Locals a loop head types `mixed`. It grows until the last walk of the scope.
    entries: HashSet<LoopMixedEntry>,
    /// Integer locals that arithmetic in the loop may overflow. It grows like `entries`.
    overflows: HashMap<LoopMixedEntry, OverflowDirections>,
    /// The type of each local that entered a loop being checked as a raw scalar, keyed by
    /// `(scope, loop span)` and removed when the loop's check ends.
    raw: HashMap<(String, Span), HashMap<String, PhpType>>,
    /// The local types on each edge to another iteration of the loop checked last.
    backedges: Vec<TypeEnv>,
    /// What gave each `(scope, local)` the type `mixed`.
    locals: HashMap<(String, String), MixedSources>,
    /// What calling the closures in each `(scope, local)` gives when its type is `mixed`.
    callees: HashMap<(String, String), MixedSources>,
}

/// Which kinds of value made something `mixed`. Both only ever become true.
#[derive(Clone, Copy, Default)]
struct MixedSources {
    /// Integers and integer arithmetic, which may overflow to a float.
    arithmetic: bool,
    /// Anything else.
    other: bool,
}

impl MixedSources {
    /// Returns whether integer arithmetic is the only source.
    fn is_only_arithmetic(self) -> bool {
        self.arithmetic && !self.other
    }

    /// Returns whether a use that saw only the arithmetic was judged too early.
    fn is_both(self) -> bool {
        self.arithmetic && self.other
    }

    /// Adds a source of the given kind.
    fn add(&mut self, arithmetic: bool) {
        if arithmetic {
            self.arithmetic = true;
        } else {
            self.other = true;
        }
    }
}

impl LoopMixedEntries {
    /// Counts what the walks of every body found.
    pub(super) fn found(&self) -> usize {
        self.found_in(|_| true)
    }

    /// Counts what the walks of the bodies whose scope `includes` accepts found.
    fn found_in(&self, includes: impl Fn(&str) -> bool) -> usize {
        self.entries.iter().filter(|(scope, _, _)| includes(scope)).count()
            + self.overflows.iter()
                .filter(|((scope, _, _), _)| includes(scope))
                .map(|(_, directions)| directions.count())
                .sum::<usize>()
            + self.locals.iter().chain(&self.callees)
                .filter(|((scope, _), sources)| includes(scope) && sources.is_both())
                .count()
    }
}

/// What a stored value can be, as far as a raw scalar local cares.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StoredScalar {
    /// An int, or the float that integer arithmetic overflowed to.
    Int,
    /// Always a float.
    Float,
    /// A value of any other type, or one of several types.
    Other,
}

/// Returns whether a local typed `ty` lives in a boxed cell.
fn needs_boxed_cell(ty: &PhpType) -> bool {
    ty.codegen_repr() == PhpType::Mixed
}

/// Classifies a value of type `ty` that is not integer arithmetic.
fn scalar_of_type(ty: &PhpType) -> StoredScalar {
    match ty {
        PhpType::Int => StoredScalar::Int,
        PhpType::Float => StoredScalar::Float,
        _ => StoredScalar::Other,
    }
}

/// Classifies what arithmetic makes of an operand of type `ty`.
///
/// `null` and booleans count as the integers PHP converts them to.
fn scalar_of_operand(ty: &PhpType) -> StoredScalar {
    match ty {
        PhpType::Int | PhpType::Bool | PhpType::False | PhpType::Void | PhpType::TaggedScalar => {
            StoredScalar::Int
        }
        PhpType::Float => StoredScalar::Float,
        PhpType::Union(members)
            if members.iter().all(|member| scalar_of_operand(member) == StoredScalar::Int) =>
        {
            StoredScalar::Int
        }
        _ => StoredScalar::Other,
    }
}

/// The type a raw scalar local must have to hold a value classified `scalar` and typed `ty`.
fn stored_type(scalar: StoredScalar, ty: &PhpType) -> PhpType {
    match scalar {
        StoredScalar::Int => PhpType::Int,
        StoredScalar::Float => PhpType::Float,
        StoredScalar::Other => ty.codegen_repr(),
    }
}

impl Checker {
    /// Classifies `value`, typed `ty`, before it is stored into a local.
    ///
    /// Asked before the store, while `env` still has the types `value` reads.
    pub(super) fn classify_stored_scalar(
        &mut self, value: &Expr, ty: &PhpType, env: &TypeEnv,
    ) -> StoredScalar {
        if needs_boxed_cell(ty) {
            self.scalar_of_expr(value, env, false)
        } else {
            scalar_of_type(ty)
        }
    }

    /// Classifies `value` where it is stored, or where arithmetic reads it if `operand` is set.
    fn scalar_of_expr(&mut self, value: &Expr, env: &TypeEnv, operand: bool) -> StoredScalar {
        let of_type = if operand { scalar_of_operand } else { scalar_of_type };
        match &value.kind {
            ExprKind::BinaryOp {
                left,
                op: op @ (BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Mod | BinOp::Pow),
                right,
            } => match (self.scalar_of_expr(left, env, true), self.scalar_of_expr(right, env, true)) {
                (StoredScalar::Other, _) | (_, StoredScalar::Other) => StoredScalar::Other,
                (StoredScalar::Float, _) | (_, StoredScalar::Float) if *op != BinOp::Mod => {
                    StoredScalar::Float
                }
                _ => StoredScalar::Int,
            },
            ExprKind::Negate(inner) => self.scalar_of_expr(inner, env, true),
            ExprKind::ErrorSuppress(inner) => self.scalar_of_expr(inner, env, operand),
            ExprKind::Assignment { value, result_target: None, .. } => {
                self.scalar_of_expr(value, env, operand)
            }
            ExprKind::Ternary { then_expr, else_expr, .. } => {
                let then_scalar = self.scalar_of_expr(then_expr, env, operand);
                if then_scalar == self.scalar_of_expr(else_expr, env, operand) {
                    then_scalar
                } else {
                    StoredScalar::Other
                }
            }
            ExprKind::ClosureCall { var, args } if self.calls_integer_arithmetic(var, args, env) => {
                StoredScalar::Int
            }
            ExprKind::ExprCall { callee, args }
                if matches!(&callee.kind, ExprKind::Variable(var)
                    if self.calls_integer_arithmetic(var, args, env)) => StoredScalar::Int,
            ExprKind::Variable(name) | ExprKind::PreIncrement(name) | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name) | ExprKind::PostDecrement(name) => match env.get(name) {
                Some(ty) if needs_boxed_cell(ty) && self.holds_integer_arithmetic(name) => {
                    StoredScalar::Int
                }
                Some(ty) => of_type(ty),
                None => StoredScalar::Other,
            },
            _ => self.infer_type(value, env).map_or(StoredScalar::Other, |ty| of_type(&ty)),
        }
    }

    /// Returns whether every value stored in the boxed local `name` came from integer arithmetic.
    fn holds_integer_arithmetic(&self, name: &str) -> bool {
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        self.loop_mixed.locals.get(&key).is_some_and(|sources| sources.is_only_arithmetic())
    }

    /// Returns whether calling local `var` with `args` only does integer arithmetic on them.
    fn calls_integer_arithmetic(&mut self, var: &str, args: &[Expr], env: &TypeEnv) -> bool {
        let key = (self.current_loop_storage_scope.clone(), var.to_string());
        self.loop_mixed.callees.get(&key).is_some_and(|sources| sources.is_only_arithmetic())
            && args.iter().all(|arg| {
                !matches!(arg.kind, ExprKind::Spread(_))
                    && self.scalar_of_expr(arg, env, true) == StoredScalar::Int
            })
    }

    /// Returns whether `closure` only returns integer arithmetic when its arguments are numeric.
    ///
    /// Only a body that is one `return` is judged, with its by-value captures as `env` types them.
    fn is_arithmetic_closure(&mut self, closure: &Expr, env: &TypeEnv) -> bool {
        let ExprKind::Closure {
            params, variadic, return_type: None, body, is_arrow, captures, capture_refs, ..
        } = &closure.kind
        else {
            return false;
        };
        let [Stmt { kind: StmtKind::Return(Some(result)), .. }] = body.as_slice() else {
            return false;
        };
        if !capture_refs.is_empty()
            || variadic.as_deref().is_some_and(|name| name != crate::func_args::HIDDEN_ARGS_PARAM)
            || params.iter().any(|(_, hint, default, _)| hint.is_some() || default.is_some())
        {
            return false;
        }
        let mut body_env = if *is_arrow {
            env.clone()
        } else {
            captures.iter().filter_map(|name| Some((name.clone(), env.get(name)?.clone()))).collect()
        };
        body_env.extend(params.iter().map(|(name, ..)| (name.clone(), PhpType::Int)));
        self.scalar_of_expr(result, &body_env, false) == StoredScalar::Int
    }

    /// Records what calling local `name` gives once `value`, a callable typed `ty`, is stored in it.
    /// Asked before the store, like [`Self::classify_stored_scalar`].
    pub(super) fn record_callee_store(&mut self, name: &str, value: &Expr, ty: &PhpType, env: &TypeEnv) {
        if !ty.is_callable_like() || self.walks_loop_speculatively() {
            return;
        }
        let arithmetic = self.is_arithmetic_closure(value, env);
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        self.loop_mixed.callees.entry(key).or_default().add(arithmetic);
    }

    /// Records a completed store of `value`, typed `ty`, into local `name`, which held `previous`
    /// before and is typed `current` now. `scalar` is the answer of
    /// [`Self::classify_stored_scalar`].
    ///
    /// A boxed local that gets both kinds of value is boxed for more than overflow everywhere in
    /// the body, so finding the second kind asks for another walk like a new entry does.
    pub(super) fn record_scalar_store(
        &mut self,
        name: &str,
        value: Option<&Expr>,
        ty: &PhpType,
        scalar: StoredScalar,
        previous: Option<&PhpType>,
        current: &PhpType,
    ) {
        if self.walks_loop_speculatively() {
            return;
        }
        let view = Some(current.codegen_repr());
        self.loop_event_log
            .push(LoopEvent::ScalarStore(name.to_string(), stored_type(scalar, ty), view.clone()));
        if scalar == StoredScalar::Int && needs_boxed_cell(ty) {
            let directions = OverflowDirections::of_store(name, value);
            self.loop_event_log.push(LoopEvent::OverflowStore(name.to_string(), directions, view));
        }
        if needs_boxed_cell(current) {
            self.record_boxed_source(name, scalar == StoredScalar::Int, previous);
        }
    }

    /// Marks the stores logged since `marker` as made by an expression, which may skip them:
    /// `$n > 0 || ($x = 1.5)` leaves `$x` typed as on the path without the store.
    pub(super) fn mark_expression_stores(&mut self, marker: usize) {
        for event in self.loop_event_log.iter_mut().skip(marker) {
            if let LoopEvent::ScalarStore(_, _, view) | LoopEvent::OverflowStore(_, _, view) = event {
                *view = None;
            }
        }
    }

    /// Records a foreach or `list()` binding of a value typed `ty` into local `name`.
    pub(super) fn record_bound_scalar_store(&mut self, name: &str, ty: &PhpType) {
        self.record_scalar_store(name, None, ty, scalar_of_type(ty), None, ty);
    }

    /// Records that `++`, or `--` unless `up`, may make the integer local `name`, typed `previous`,
    /// a float.
    pub(super) fn record_integer_step(&mut self, name: &str, previous: Option<&PhpType>, up: bool) {
        if !self.walks_loop_speculatively() {
            let directions = OverflowDirections::step(up);
            self.loop_event_log
                .push(LoopEvent::OverflowStore(name.to_string(), directions, None));
            self.record_boxed_source(name, true, previous);
        }
    }

    /// Records that the update of a `for` loop, which is checked after the body that reads the
    /// integer local `name`, may make it a float.
    pub(super) fn record_overflowable_counter(&mut self, name: &str) {
        if !self.walks_loop_speculatively() {
            self.record_boxed_source(name, true, Some(&PhpType::Int));
        }
    }

    /// Records whether `arithmetic` gave the boxed local `name`, typed `previous` before, its value.
    fn record_boxed_source(&mut self, name: &str, arithmetic: bool, previous: Option<&PhpType>) {
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        let sources = self.loop_mixed.locals.entry(key).or_default();
        // The boxed value a parameter or capture brought in was stored by no statement here.
        if arithmetic && !sources.arithmetic && previous.is_some_and(needs_boxed_cell) {
            sources.other = true;
        }
        sources.add(arithmetic);
    }

    /// Returns whether a loop stabilizer is walking the current body before its real check.
    ///
    /// A closure body met there can have captures whose type is not known yet.
    fn walks_loop_speculatively(&self) -> bool {
        self.member_receiver_analysis_scopes.iter().any(|(function, analyzed)| {
            function == &self.current_function
                && loop_storage_scope_is_within(&self.current_loop_storage_scope, analyzed)
        })
    }

    /// Returns the locals recorded for the loop at `loop_span`, which its head types `mixed`, and
    /// the integer locals that arithmetic in it may overflow. Also remembers which other locals
    /// enter it as a raw scalar that `is_narrowed` does not report and `contracts` does not list.
    ///
    /// A guard-narrowed local is left out because its storage already has room for other values.
    /// So is one whose storage something outside this flow shares, or whose type is declared.
    pub(super) fn apply_loop_mixed_entries(
        &mut self,
        loop_span: Span,
        entry: &TypeEnv,
        is_narrowed: &dyn Fn(&str) -> bool,
        contracts: &[(String, PhpType)],
    ) -> (HashSet<String>, Vec<(String, OverflowDirections)>) {
        let scope = self.current_loop_storage_scope.clone();
        let mut raw = HashMap::new();
        let mut recorded = HashSet::new();
        let mut overflows = Vec::new();
        for (name, ty) in entry {
            let is_raw_scalar = matches!(
                ty,
                PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False
            );
            if !is_raw_scalar
                || is_narrowed(name)
                || !self.local_flow_read_is_stable(name)
                || self.typed_local_names.contains_key(name)
                || contracts.iter().any(|(contract, _)| contract == name)
            {
                continue;
            }
            let key = (scope.clone(), loop_span, name.clone());
            if self.loop_mixed.entries.contains(&key) {
                recorded.insert(name.clone());
            } else {
                if let Some(directions) = self.loop_mixed.overflows.get(&key) {
                    overflows.push((name.clone(), *directions));
                }
                raw.insert(name.clone(), ty.codegen_repr());
            }
        }
        self.loop_mixed.raw.insert((scope, loop_span), raw);
        (recorded, overflows)
    }

    /// Keeps the local types on each edge to another iteration for `publish_loop_mixed_entries`.
    pub(super) fn note_loop_backedges<'a>(&mut self, edges: impl Iterator<Item = &'a TypeEnv>) {
        self.loop_mixed.backedges = edges.cloned().collect();
    }

    /// Records the raw scalar entries of the loop at `loop_span` that a store logged since
    /// `marker` gives another type.
    pub(super) fn publish_loop_mixed_entries(&mut self, loop_span: Span, marker: usize) {
        let scope = self.current_loop_storage_scope.clone();
        let Some(raw) = self.loop_mixed.raw.remove(&(scope.clone(), loop_span)) else { return };
        if self.walks_loop_speculatively() || !loop_span.identifies_a_node() {
            return;
        }
        let backedges = std::mem::take(&mut self.loop_mixed.backedges);
        // A store followed by `break`, or overwritten, reaches no later iteration: no edge to one
        // shows another type. A store that left the type as it was (`$x = null` can) shows on no
        // edge either, so it always counts. So does one inside an expression.
        let is_carried = |name: &str, entry: &PhpType, view: &Option<PhpType>| {
            view.as_ref().is_none_or(|view| view == entry) || backedges.iter().any(|views| {
                views.get(name).is_none_or(|ty| ty.codegen_repr() != *entry)
            })
        };
        let start = marker.min(self.loop_event_log.len());
        for event in &self.loop_event_log[start..] {
            if let LoopEvent::OverflowStore(name, directions, view) = event {
                if raw.get(name).is_some_and(|entry| {
                    *entry == PhpType::Int && is_carried(name, entry, view)
                }) {
                    let key = (scope.clone(), loop_span, name.clone());
                    self.loop_mixed.overflows.entry(key).or_default().add(*directions);
                }
            }
            if let LoopEvent::ScalarStore(name, stored, view) = event {
                if raw.get(name).is_some_and(|entry| {
                    entry != stored && is_carried(name, entry, view)
                }) {
                    self.loop_mixed.entries.insert((scope.clone(), loop_span, name.clone()));
                }
            }
        }
    }

    /// Counts what the walks of `scope` and its lexical closures found. A walk that raised the
    /// count was checked with outdated types, so the caller walks the body again.
    pub(super) fn loop_mixed_entries_within(&self, scope: &str) -> usize {
        self.loop_mixed.found_in(|walked| loop_storage_scope_is_within(walked, scope))
    }

    /// Forgets what was found for `scope` and its lexical closures before it is judged anew.
    pub(super) fn forget_loop_mixed_entries(&mut self, scope: &str) {
        let outside = |walked: &str| !loop_storage_scope_is_within(walked, scope);
        self.loop_mixed.entries.retain(|(walked, _, _)| outside(walked));
        self.loop_mixed.overflows.retain(|(walked, _, _), _| outside(walked));
        self.loop_mixed.locals.retain(|(walked, _), _| outside(walked));
        self.loop_mixed.callees.retain(|(walked, _), _| outside(walked));
    }
}
