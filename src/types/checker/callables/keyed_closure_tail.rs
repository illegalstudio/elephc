//! Purpose:
//! Decides which closures and methods read their by-value variadic collector as PHP's exact
//! `array`. `array<mixed>` is the collector's ABI storage, but a call that passes string keys
//! fills it with a hash, while the builtin lowerings read `array<mixed>` as an indexed list.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl()` picks the closures and methods.
//! - `Checker::infer_type()` reports the calls that may pass names to a callable value.
//! - `Checker::prepare_closure_signature_context_with_param_hints()` types the body.
//!
//! Key details:
//! - Only the BODY view changes; callers and descriptors keep `descriptor_variadic_container()`.
//! - A closure value escapes, so its callers cannot be listed. Every variadic closure is a
//!   candidate once any call in the program may pass string keys to a callable value.
//! - Methods are chosen by name; see `super::keyed_method_tail`.
//! - Some builtins refuse an exact `array` at compile time. A closure whose exact view makes
//!   the program fail to check keeps `array<mixed>`. A method returns to its declared storage,
//!   with every method of its name: codegen refuses more on `array<mixed>` than on `array<int>`.
//!   So no accepted program is refused, except an override that needs the shared storage.

use std::collections::{BTreeSet, HashSet};

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::super::Checker;
use super::keyed_method_tail::KeyedMethodNames;

/// The outcome of one whole-program check.
type Checked = Result<(Checker, TypeEnv), CompileError>;

/// The collectors one whole-program check assumes may hold string keys.
#[derive(Clone, Default)]
pub(crate) struct KeyedCollectors {
    /// Methods whose collector is stored as `array<mixed>` in every class and interface.
    pub(crate) storage: KeyedMethodNames,
    /// Closures whose body reads the collector as an exact `array`.
    pub(crate) closures: HashSet<Span>,
    /// Methods (`Class::key`) whose body reads the collector as an exact `array`.
    pub(crate) methods: HashSet<String>,
}

/// One body that may take the exact-`array` view.
#[derive(Clone)]
enum Body {
    Closure(Span),
    Method(String),
}

impl KeyedCollectors {
    /// Returns this choice with the exact view added for `bodies`.
    fn with_bodies(&self, bodies: &[Body]) -> Self {
        let mut next = self.clone();
        for body in bodies {
            match body {
                Body::Closure(span) => { next.closures.insert(*span); }
                Body::Method(method) => { next.methods.insert(method.clone()); }
            }
        }
        next
    }
}

/// Checks a program, then checks it again with keyed storage and the exact-`array` body view
/// installed for the closures and methods that may receive string keys.
///
/// The first run is authoritative: its errors are reported, and it answers whenever no call may
/// pass a string key. A keyed collector is no longer a proven list, so a body that forwards it
/// may reveal more keyed methods; the set only grows, which ends the loop.
///
/// Overrides that would misread each other's elements without shared storage are an error.
pub(crate) fn check_with_keyed_collectors(check: impl Fn(&KeyedCollectors) -> Checked) -> Checked {
    let checked = settle_keyed_collectors(check)?;
    let failures = checked.0.unshared_collector_failures();
    if failures.is_empty() { Ok(checked) } else { Err(CompileError::from_many(failures)) }
}

/// Finds the largest set of keyed collectors the program still checks with.
fn settle_keyed_collectors(check: impl Fn(&KeyedCollectors) -> Checked) -> Checked {
    let mut checked = check(&KeyedCollectors::default())?;
    let mut storage = KeyedMethodNames::default();
    let mut refused_closures = HashSet::new();
    loop {
        let wanted = storage.union(&checked.0.keyed_method_calls());
        if wanted == storage || keyed_bodies(&checked.0, &wanted, &refused_closures).is_empty() {
            return Ok(checked);
        }
        storage = wanted;
        // Each round either accepts every body left or refuses at least one more.
        loop {
            let bodies = keyed_bodies(&checked.0, &storage, &refused_closures);
            let plan = KeyedCollectors { storage: storage.clone(), ..Default::default() };
            if let Ok(exact) = check(&plan.with_bodies(&bodies)) {
                checked = exact;
                break;
            }
            let Ok(stored) = check(&plan) else {
                // Keyed storage itself is refused: only closures, which always have it, remain.
                let closures: Vec<Body> = bodies.into_iter()
                    .filter(|body| matches!(body, Body::Closure(_))).collect();
                let plan = KeyedCollectors::default();
                let plain = check(&plan)?;
                return Ok(adopt_exact_bodies(&check, plan, plain, &closures).0);
            };
            let (best, refused) = adopt_exact_bodies(&check, plan, stored, &bodies);
            checked = best;
            let mut storage_changed = false;
            for body in refused {
                match body {
                    Body::Closure(span) => { refused_closures.insert(span); }
                    Body::Method(method) => {
                        storage.refuse(&method);
                        storage_changed = true;
                    }
                }
            }
            if !storage_changed {
                break;
            }
        }
    }
}

/// Lists, in a stable order, the bodies whose collector may hold string keys and that have not
/// refused the exact view.
fn keyed_bodies(
    checker: &Checker,
    storage: &KeyedMethodNames,
    refused_closures: &HashSet<Span>,
) -> Vec<Body> {
    let mut closures: Vec<Span> = if checker.callable_value_may_receive_names {
        checker.variadic_closures.difference(refused_closures).copied().collect()
    } else {
        Vec::new()
    };
    closures.sort_by_key(|span| (span.source_id(), span.line, span.col));
    let methods: BTreeSet<String> = checker.keyed_method_bodies(storage).collect();
    closures.into_iter().map(Body::Closure).chain(methods.into_iter().map(Body::Method)).collect()
}

/// Adds the exact view to as many of `bodies` as the program still checks with, halving a
/// refused group so that one body using a list-only builtin does not cost the others theirs. Also returns the refused bodies.
fn adopt_exact_bodies(
    check: &impl Fn(&KeyedCollectors) -> Checked,
    mut plan: KeyedCollectors,
    mut best: (Checker, TypeEnv),
    bodies: &[Body],
) -> ((Checker, TypeEnv), Vec<Body>) {
    let mut refused = Vec::new();
    let mut groups = vec![bodies];
    while let Some(group) = groups.pop() {
        if group.is_empty() { continue; }
        let candidate = plan.with_bodies(group);
        match check(&candidate) {
            Ok(exact) => {
                best = exact;
                plan = candidate;
            }
            Err(_) if group.len() > 1 => {
                let (first, second) = group.split_at(group.len() / 2);
                groups.push(second);
                groups.push(first);
            }
            Err(_) => refused.extend_from_slice(group),
        }
    }
    (best, refused)
}

impl Checker {
    /// Records the closure at `span` as one whose collector may be filled with string keys, and
    /// returns the type its body reads that collector with.
    pub(crate) fn closure_collector_body_type(
        &mut self,
        name: &str,
        by_ref: bool,
        span: Span,
        storage: &PhpType,
    ) -> PhpType {
        // By-reference elements are caller cells, and the synthesized `func_get_args()`
        // collector is never read as a PHP array by the source.
        if by_ref || name == crate::func_args::HIDDEN_ARGS_PARAM || !span.identifies_a_node() {
            return storage.clone();
        }
        self.variadic_closures.insert(span);
        if self.keyed_collectors.closures.contains(&span) {
            PhpType::php_array()
        } else {
            storage.clone()
        }
    }

    /// Notes a call through a callable value whose arguments may carry string keys.
    pub(crate) fn observe_callable_value_call(&mut self, expr: &Expr, env: &TypeEnv) {
        self.observe_keyed_method_call(expr, env);
        if self.callable_value_may_receive_names {
            return;
        }
        let may_pass_names = match &expr.kind {
            ExprKind::ClosureCall { args, .. } | ExprKind::ExprCall { args, .. } => {
                self.args_may_pass_names(args, env)
            }
            ExprKind::NullsafeDynamicMethodCall { args, .. } => self.args_may_pass_names(args, env),
            ExprKind::MethodCall { method, args, .. }
            | ExprKind::NullsafeMethodCall { method, args, .. } => {
                match php_symbol_key(method).as_str() {
                    "__invoke" | "call" | "invoke" | "start" => self.args_may_pass_names(args, env),
                    "invokeargs" => self.container_args_may_pass_names(args, env),
                    _ => false,
                }
            }
            ExprKind::FunctionCall { name, args } => {
                match php_symbol_key(name.as_str().trim_start_matches('\\')).as_str() {
                    "call_user_func" | "forward_static_call" | "register_shutdown_function" => {
                        self.args_may_pass_names(args, env)
                    }
                    "call_user_func_array" | "forward_static_call_array" | "iterator_apply" => {
                        self.container_args_may_pass_names(args, env)
                    }
                    "eval" => true,
                    _ => false,
                }
            }
            _ => false,
        };
        self.callable_value_may_receive_names = may_pass_names;
    }

    /// Returns whether a call's own arguments can deliver a string key.
    pub(super) fn args_may_pass_names(&mut self, args: &[Expr], env: &TypeEnv) -> bool {
        args.iter().any(|arg| match &arg.kind {
            ExprKind::NamedArg { .. } => true,
            ExprKind::Spread(source) => !self.is_proven_list(source, env),
            _ => false,
        })
    }

    /// Returns whether a call that takes the callee's arguments as one container (its last
    /// argument) can deliver a string key.
    fn container_args_may_pass_names(&mut self, args: &[Expr], env: &TypeEnv) -> bool {
        let Some(last) = args.last() else {
            return false;
        };
        let container = match &last.kind {
            ExprKind::NamedArg { .. } | ExprKind::Spread(_) => return true,
            _ => last,
        };
        !self.is_proven_list(container, env)
    }

    /// Returns whether `source` certainly holds a list. `array<mixed>` proves nothing, because a
    /// collector or a descriptor container may hold a hash behind that type.
    fn is_proven_list(&mut self, source: &Expr, env: &TypeEnv) -> bool {
        if let ExprKind::ArrayLiteral(items) = &source.kind {
            return !items.iter().any(|item| matches!(item.kind, ExprKind::Spread(_)));
        }
        matches!(
            self.infer_type(source, env),
            Ok(PhpType::Array(element)) if element.codegen_repr() != PhpType::Mixed
        )
    }
}
