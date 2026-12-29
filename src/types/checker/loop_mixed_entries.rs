//! Purpose:
//! Finds the raw scalar locals whose later loop iterations read a boxed value the body stored,
//! so the loop head types them `mixed`.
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
//!   would cost every counting loop its raw storage, so a value counts only when something other
//!   than such arithmetic can make it `mixed`, also when it is read back through a local
//!   or returned by a closure that only does such arithmetic.
//! - The body was already checked against the raw scalar when the store is found, so the whole
//!   body is walked again. Entries of a scope only grow between walks, which bounds that.

use std::collections::{HashMap, HashSet};

use crate::parser::ast::{BinOp, Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;
use crate::types::{loop_storage_scope_is_within, PhpType, TypeEnv};

use super::loop_flow::LoopEvent;
use super::Checker;

/// One local to type `mixed` at a loop head: `(function-like scope, loop span, local)`.
type LoopMixedEntry = (String, Span, String);

/// What the walks of each body found about the boxed values its loops carry.
#[derive(Clone, Default)]
pub(crate) struct LoopMixedEntries {
    /// Locals a loop head types `mixed`. It grows until the last walk of the scope.
    entries: HashSet<LoopMixedEntry>,
    /// The locals that entered each loop being checked as a raw scalar, keyed by
    /// `(scope, loop span)` and removed when the loop's check ends.
    raw: HashMap<(String, Span), HashSet<String>>,
    /// What gave each `(scope, local)` the type `mixed`.
    locals: HashMap<(String, String), MixedSources>,
    /// What calling the closures in each `(scope, local)` gives when its type is `mixed`.
    callees: HashMap<(String, String), MixedSources>,
}

/// Which kinds of value made something `mixed`. Both only ever become true.
#[derive(Clone, Copy, Default)]
struct MixedSources {
    /// Integer arithmetic, which may overflow to a float.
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
            + self.locals.iter().chain(&self.callees)
                .filter(|((scope, _), sources)| includes(scope) && sources.is_both())
                .count()
    }
}

/// Returns whether only a boxed cell can hold every value of type `ty`, `int|float` aside.
fn needs_boxed_cell(ty: &PhpType) -> bool {
    ty.codegen_repr() == PhpType::Mixed && !ty.is_int_float_union()
}

/// Returns whether arithmetic on an operand of type `ty` yields an integer that at most overflows,
/// or a type of its own.
fn is_numeric_operand(ty: &PhpType) -> bool {
    match ty {
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Void
        | PhpType::TaggedScalar => true,
        PhpType::Union(members) => members.iter().all(is_numeric_operand),
        _ => false,
    }
}

impl Checker {
    /// Returns whether storing `value`, typed `ty`, stores a value only a boxed cell can hold.
    ///
    /// Asked before the store, while `env` still has the types `value` reads.
    pub(super) fn stores_boxed_value(&mut self, value: &Expr, ty: &PhpType, env: &TypeEnv) -> bool {
        needs_boxed_cell(ty) && !self.is_integer_arithmetic(value, env)
    }

    /// Returns whether `value` is only `mixed` because integer arithmetic in it may overflow.
    fn is_integer_arithmetic(&mut self, value: &Expr, env: &TypeEnv) -> bool {
        match &value.kind {
            ExprKind::BinaryOp {
                left,
                op: BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Mod | BinOp::Pow,
                right,
            } => self.is_integer_arithmetic(left, env) && self.is_integer_arithmetic(right, env),
            ExprKind::Negate(inner) | ExprKind::ErrorSuppress(inner) => {
                self.is_integer_arithmetic(inner, env)
            }
            ExprKind::Assignment { value, result_target: None, .. } => {
                self.is_integer_arithmetic(value, env)
            }
            ExprKind::Ternary { then_expr, else_expr, .. } => {
                self.is_integer_arithmetic(then_expr, env) && self.is_integer_arithmetic(else_expr, env)
            }
            ExprKind::ClosureCall { var, args } if self.calls_integer_arithmetic(var, args, env) => true,
            ExprKind::ExprCall { callee, args }
                if matches!(&callee.kind, ExprKind::Variable(var)
                    if self.calls_integer_arithmetic(var, args, env)) => true,
            ExprKind::Variable(name) | ExprKind::PreIncrement(name) | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name) | ExprKind::PostDecrement(name) => {
                env.get(name).is_some_and(|ty| {
                    is_numeric_operand(ty) || (*ty == PhpType::Mixed && self.holds_integer_arithmetic(name))
                })
            }
            _ => self.infer_type(value, env).is_ok_and(|ty| is_numeric_operand(&ty)),
        }
    }

    /// Returns whether every `mixed` value stored in local `name` came from integer arithmetic.
    fn holds_integer_arithmetic(&self, name: &str) -> bool {
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        self.loop_mixed.locals.get(&key).is_some_and(|sources| sources.is_only_arithmetic())
    }

    /// Returns whether calling local `var` with `args` only does integer arithmetic on them.
    fn calls_integer_arithmetic(&mut self, var: &str, args: &[Expr], env: &TypeEnv) -> bool {
        let key = (self.current_loop_storage_scope.clone(), var.to_string());
        self.loop_mixed.callees.get(&key).is_some_and(|sources| sources.is_only_arithmetic())
            && args.iter().all(|arg| {
                !matches!(arg.kind, ExprKind::Spread(_)) && self.is_integer_arithmetic(arg, env)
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
        self.is_integer_arithmetic(result, &body_env)
    }

    /// Records what calling local `name` gives once `value`, a callable typed `ty`, is stored in it.
    /// Asked before the store, like [`Self::stores_boxed_value`].
    pub(super) fn record_callee_store(&mut self, name: &str, value: &Expr, ty: &PhpType, env: &TypeEnv) {
        if !ty.is_callable_like() || self.walks_loop_speculatively() {
            return;
        }
        let arithmetic = self.is_arithmetic_closure(value, env);
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        self.loop_mixed.callees.entry(key).or_default().add(arithmetic);
    }

    /// Records a completed store of type `ty` into local `name`, which held `previous` before.
    /// `boxed` is the answer of [`Self::stores_boxed_value`].
    ///
    /// A local that gets both kinds of `mixed` value is a boxed one everywhere in the body, so
    /// finding the second kind asks for another walk like a new entry does.
    pub(super) fn record_mixed_store(
        &mut self, name: &str, ty: &PhpType, boxed: bool, previous: Option<&PhpType>,
    ) {
        if !needs_boxed_cell(ty) || self.walks_loop_speculatively() {
            return;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        if boxed {
            self.loop_event_log.push(LoopEvent::MixedStore(name.to_string()));
        }
        let sources = self.loop_mixed.locals.entry(key).or_default();
        // The boxed value a parameter or capture brought in was stored by no statement here.
        if !boxed && !sources.arithmetic && previous.is_some_and(needs_boxed_cell) {
            sources.other = true;
        }
        sources.add(!boxed);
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

    /// Types the locals recorded for the loop at `loop_span` as `mixed` in its `contracts`, and
    /// remembers which other locals enter it as a raw scalar that `is_narrowed` does not report.
    ///
    /// A guard-narrowed local is left out because its storage already has room for other values.
    /// So is one whose storage something outside this flow shares, or whose type is declared.
    pub(super) fn apply_loop_mixed_entries(
        &mut self,
        loop_span: Span,
        entry: &TypeEnv,
        is_narrowed: &dyn Fn(&str) -> bool,
        contracts: &mut Vec<(String, PhpType)>,
    ) {
        let scope = self.current_loop_storage_scope.clone();
        let mut raw = HashSet::new();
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
            if self.loop_mixed.entries.contains(&(scope.clone(), loop_span, name.clone())) {
                contracts.push((name.clone(), PhpType::Mixed));
            } else {
                raw.insert(name.clone());
            }
        }
        self.loop_mixed.raw.insert((scope, loop_span), raw);
    }

    /// Records the raw scalar entries of the loop at `loop_span` that a store logged since
    /// `marker` boxes.
    pub(super) fn publish_loop_mixed_entries(&mut self, loop_span: Span, marker: usize) {
        let scope = self.current_loop_storage_scope.clone();
        let Some(raw) = self.loop_mixed.raw.remove(&(scope.clone(), loop_span)) else { return };
        if self.walks_loop_speculatively() || !loop_span.identifies_a_node() {
            return;
        }
        let start = marker.min(self.loop_event_log.len());
        for event in &self.loop_event_log[start..] {
            if let LoopEvent::MixedStore(name) = event {
                if raw.contains(name) {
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
        self.loop_mixed.locals.retain(|(walked, _), _| outside(walked));
        self.loop_mixed.callees.retain(|(walked, _), _| outside(walked));
    }
}
