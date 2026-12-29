//! Purpose:
//! Scopes the checker's name-keyed callable facts to the function, method, or closure body
//! that owns the names.
//! Moves facts between two bodies only where PHP shares or copies the variable itself: a
//! closure capture, a by-reference capture's write-back, and a `global` alias.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution::signature` and
//!   `crate::types::checker::method_pass`, around each function and method body.
//! - `crate::types::checker::inference::ops`, `crate::types::checker::callables::closures` and
//!   `crate::types::checker::builtins::callables`, around closure bodies and return inference.
//! - `crate::types::checker::stmt_check::assignments::locals`, for `global` declarations.
//!
//! Key details:
//! - A frame stays open while a body's return expressions are read, because they resolve
//!   through the same locals the body assigned.
//! - A target such as `$x->m(...)` names its receiver by variable. It is dropped when it moves
//!   to a body where that variable is another one; the callable signature is kept.

use std::collections::{HashMap, HashSet};

use crate::parser::ast::{CallableTarget, Expr, ExprKind, StaticReceiver, Stmt};
use crate::span::Span;
use crate::types::{FunctionSig, PhpType};

use super::promotable_arrays::collect_expr_variables;
use super::{loop_assigned_local_names, Checker};

/// Everything the checker knows about the callables held by one body's locals, keyed by name.
///
/// The fields mirror the same-named `Checker` fields, which hold the facts of the body being
/// checked; `global_aliases` lists the names that body declared `global`.
#[derive(Clone, Default)]
pub(crate) struct CallableFacts {
    closure_return_types: HashMap<String, PhpType>,
    callable_sigs: HashMap<String, FunctionSig>,
    callable_param_names: HashSet<String>,
    callable_captures: HashMap<String, Vec<(String, PhpType, bool)>>,
    callable_array_targets: HashMap<String, CallableTarget>,
    callable_array_target_versions: HashMap<String, u64>,
    first_class_callable_targets: HashMap<String, CallableTarget>,
    reflection_class_targets: HashMap<String, String>,
    global_aliases: HashSet<String>,
}

impl CallableFacts {
    /// Replaces the facts `name` has here with the ones it has in `source`.
    ///
    /// `keep_target` decides whether a callable target still means the same thing in this body.
    /// `callable_param_names` is left alone: it describes a parameter of one body, not a value.
    fn copy_binding(
        &mut self,
        source: &Self,
        name: &str,
        keep_target: impl Fn(&CallableTarget) -> bool,
    ) {
        copy_entry(&mut self.closure_return_types, &source.closure_return_types, name, |_| true);
        copy_entry(&mut self.callable_sigs, &source.callable_sigs, name, |_| true);
        copy_entry(&mut self.callable_captures, &source.callable_captures, name, |_| true);
        copy_entry(
            &mut self.callable_array_targets,
            &source.callable_array_targets,
            name,
            &keep_target,
        );
        copy_entry(
            &mut self.callable_array_target_versions,
            &source.callable_array_target_versions,
            name,
            |_| true,
        );
        copy_entry(
            &mut self.first_class_callable_targets,
            &source.first_class_callable_targets,
            name,
            &keep_target,
        );
        copy_entry(
            &mut self.reflection_class_targets,
            &source.reflection_class_targets,
            name,
            |_| true,
        );
    }
}

/// Copies one map entry, removing the destination's when the source has none worth keeping.
fn copy_entry<V: Clone>(
    destination: &mut HashMap<String, V>,
    source: &HashMap<String, V>,
    name: &str,
    keep: impl Fn(&V) -> bool,
) {
    match source.get(name).filter(|value| keep(value)) {
        Some(value) => destination.insert(name.to_string(), value.clone()),
        None => destination.remove(name),
    };
}

/// Returns whether evaluating a target's receiver reads any variable `is_foreign` accepts.
fn receiver_reads(target: &CallableTarget, is_foreign: impl Fn(&str) -> bool) -> bool {
    let CallableTarget::Method { object, .. } = target else {
        return false;
    };
    let mut names = HashSet::new();
    collect_expr_variables(object, &mut names);
    names.iter().any(|name| is_foreign(name))
}

/// Returns whether a target names the same callable from every body in the program.
fn target_is_body_independent(target: &CallableTarget) -> bool {
    match target {
        CallableTarget::Function(_) => true,
        CallableTarget::StaticMethod { receiver, .. } => {
            matches!(receiver, StaticReceiver::Named(_))
        }
        CallableTarget::Method { .. } => false,
    }
}

impl Checker {
    /// Swaps the active callable facts with `facts`.
    fn swap_callable_facts(&mut self, facts: &mut CallableFacts) {
        use std::mem::swap;
        swap(&mut self.closure_return_types, &mut facts.closure_return_types);
        swap(&mut self.callable_sigs, &mut facts.callable_sigs);
        swap(&mut self.callable_param_names, &mut facts.callable_param_names);
        swap(&mut self.callable_captures, &mut facts.callable_captures);
        swap(&mut self.callable_array_targets, &mut facts.callable_array_targets);
        swap(
            &mut self.callable_array_target_versions,
            &mut facts.callable_array_target_versions,
        );
        swap(
            &mut self.first_class_callable_targets,
            &mut facts.first_class_callable_targets,
        );
        swap(&mut self.reflection_class_targets, &mut facts.reflection_class_targets);
        swap(&mut self.callable_global_aliases, &mut facts.global_aliases);
    }

    /// Opens the callable-fact frame of a function or method body, which starts with none.
    ///
    /// Every call must be paired with [`Checker::exit_callable_frame`], errors included.
    pub(crate) fn enter_callable_frame(&mut self) {
        self.enter_callable_frame_with(CallableFacts::default());
    }

    /// Opens a callable-fact frame that starts with `facts`, saving the enclosing one.
    fn enter_callable_frame_with(&mut self, mut facts: CallableFacts) {
        self.swap_callable_facts(&mut facts);
        self.callable_frames.push(facts);
    }

    /// Closes the innermost frame, restores the enclosing facts, and returns the closed ones.
    ///
    /// Names the body declared `global` are the top level's own variables, so what the body
    /// learned about them is published there.
    pub(crate) fn exit_callable_frame(&mut self) -> CallableFacts {
        let mut facts = self
            .callable_frames
            .pop()
            .expect("a callable frame is only closed after it was opened");
        self.swap_callable_facts(&mut facts);
        if !facts.global_aliases.is_empty() {
            self.with_top_level_callable_facts(|top_level| {
                for name in &facts.global_aliases {
                    top_level.copy_binding(&facts, name, target_is_body_independent);
                }
            });
        }
        facts
    }

    /// Runs `f` on the top level's facts, which are the active ones when no frame is open.
    fn with_top_level_callable_facts(&mut self, f: impl FnOnce(&mut CallableFacts)) {
        if let Some(top_level) = self.callable_frames.first_mut() {
            f(top_level);
            return;
        }
        let mut top_level = CallableFacts::default();
        self.swap_callable_facts(&mut top_level);
        f(&mut top_level);
        self.swap_callable_facts(&mut top_level);
    }

    /// Gives a local bound by `global $name` the facts of the top-level variable it aliases.
    ///
    /// Does nothing at top level, where the declaration names the variable itself.
    pub(crate) fn alias_global_callable_facts(&mut self, name: &str) {
        if self.callable_frames.is_empty() {
            return;
        }
        let mut facts = CallableFacts::default();
        self.swap_callable_facts(&mut facts);
        facts.copy_binding(&self.callable_frames[0], name, target_is_body_independent);
        facts.global_aliases.insert(name.to_string());
        self.swap_callable_facts(&mut facts);
    }

    /// Returns the facts a closure body starts with: those of the variables it captures.
    ///
    /// A captured target survives unless the closure rebinds a variable its receiver reads.
    fn captured_callable_facts(
        &mut self,
        params: &[(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
        variadic: &Option<String>,
        body: &[Stmt],
        captures: &[String],
    ) -> CallableFacts {
        let mut captured = CallableFacts::default();
        if captures.is_empty() {
            return captured;
        }
        let mut rebound = loop_assigned_local_names(None, body, None);
        rebound.extend(params.iter().map(|(name, ..)| name.clone()));
        rebound.extend(variadic.iter().cloned());
        let mut enclosing = CallableFacts::default();
        self.swap_callable_facts(&mut enclosing);
        for name in captures {
            captured.copy_binding(&enclosing, name, |target| {
                !receiver_reads(target, |variable| rebound.contains(variable))
            });
            if enclosing.callable_param_names.contains(name) {
                captured.callable_param_names.insert(name.clone());
            }
        }
        self.swap_callable_facts(&mut enclosing);
        captured
    }

    /// Runs `check` on a closure's body with only the captured callable facts visible.
    ///
    /// The facts the body ends with are kept for [`Checker::with_closure_return_frame`], and
    /// those of `capture_refs` are published to the enclosing body, whose variables they are.
    /// `enclosing_scope` is the storage scope the closure literal was written in.
    pub(crate) fn with_closure_body_frame<T>(
        &mut self,
        closure: &Expr,
        enclosing_scope: &str,
        check: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let ExprKind::Closure { params, variadic, body, captures, capture_refs, .. } =
            &closure.kind
        else {
            return check(self);
        };
        let captured = self.captured_callable_facts(params, variadic, body, captures);
        self.enter_callable_frame_with(captured);
        let result = check(self);
        let facts = self.exit_callable_frame();
        if !capture_refs.is_empty() {
            let mut enclosing = CallableFacts::default();
            self.swap_callable_facts(&mut enclosing);
            for name in capture_refs {
                let known = enclosing.first_class_callable_targets.get(name).cloned();
                let known_array = enclosing.callable_array_targets.get(name).cloned();
                enclosing.copy_binding(&facts, name, |target| {
                    Some(target) == known.as_ref()
                        || Some(target) == known_array.as_ref()
                        || !receiver_reads(target, |_| true)
                });
            }
            self.swap_callable_facts(&mut enclosing);
        }
        let key = (enclosing_scope.to_string(), closure.span);
        self.closure_exit_callable_facts.insert(key, facts);
        result
    }

    /// Runs `infer` over a closure's return expressions with the facts its body ended with.
    ///
    /// The signature is resolved after the body walk closed its frame, but `return $f(1);`
    /// still reads the callable the body assigned to `$f`. A body that was not walked in this
    /// scope yet is read with its captured facts.
    pub(crate) fn with_closure_return_frame<T>(
        &mut self,
        params: &[(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
        variadic: &Option<String>,
        body: &[Stmt],
        captures: &[String],
        span: Span,
        infer: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let key = (self.current_loop_storage_scope.clone(), span);
        let mut facts = match self.closure_exit_callable_facts.get(&key) {
            Some(facts) => facts.clone(),
            None => self.captured_callable_facts(params, variadic, body, captures),
        };
        // Reading a signature must not republish what the body walk already published.
        facts.global_aliases.clear();
        self.enter_callable_frame_with(facts);
        let result = infer(self);
        self.exit_callable_frame();
        result
    }

    /// Records the signature a declared or already-observed callable parameter is called with.
    pub(crate) fn seed_callable_param_sig(&mut self, name: &str, sig: FunctionSig) {
        self.closure_return_types
            .insert(name.to_string(), sig.return_type.clone());
        self.callable_sigs.insert(name.to_string(), sig);
    }
}
