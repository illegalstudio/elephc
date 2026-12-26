//! Purpose:
//! Decides which callables read their by-value variadic collector as PHP's exact `array`.
//! `array<mixed>` is the collector's ABI storage, but a call that passes string keys fills it
//! with a hash, while the builtin lowerings read `array<mixed>` as an indexed list.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl()` picks the callables.
//! - `Checker::infer_type()` reports the calls that may pass names to a callable value.
//! - Function and method call inference reports the collectors a call may fill with keys.
//! - `Checker::prepare_closure_signature_context_with_param_hints()`, the function body walk and
//!   the method pass type the bodies.
//!
//! Key details:
//! - Only the BODY view changes; callers and descriptors keep `descriptor_variadic_container()`.
//! - A closure value escapes, so its callers cannot be listed. Every variadic closure is a
//!   candidate once any call in the program may pass string keys to a callable value, and so is
//!   every function or method a descriptor names.
//! - A function or method is also a candidate when a direct call may pass it string keys. Its
//!   body may forward the collector, so the candidates are collected to a fixed point.
//! - Some builtins refuse an exact `array` at compile time. A callable whose exact view makes the
//!   program fail to check keeps its former storage, so no accepted program is refused.

use std::collections::HashSet;

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::super::Checker;

/// The outcome of one whole-program check. The checker is kept beside an error because it holds
/// the candidates the walk met.
type Checked = (Checker, Result<TypeEnv, CompileError>);

/// The callables whose body reads its variadic collector as an exact `array`.
#[derive(Clone, Debug, Default)]
pub struct ExactCollectors {
    /// Closure literals, by the span of the closure expression.
    pub closures: HashSet<Span>,
    /// Functions by canonical name, and methods as `Class::folded_method`.
    pub callables: HashSet<String>,
}

impl ExactCollectors {
    /// Returns whether no callable is selected.
    fn is_empty(&self) -> bool {
        self.closures.is_empty() && self.callables.is_empty()
    }

    /// Adds every callable of `other`, reporting whether the set grew.
    fn absorb(&mut self, other: ExactCollectors) -> bool {
        let before = self.closures.len() + self.callables.len();
        self.closures.extend(other.closures);
        self.callables.extend(other.callables);
        self.closures.len() + self.callables.len() > before
    }

    /// Splits the set into single-callable sets in a deterministic order.
    fn split(self) -> Vec<ExactCollectors> {
        let mut closures: Vec<Span> = self.closures.into_iter().collect();
        closures.sort_by_key(|span| (span.source_id(), span.line, span.col));
        let mut callables: Vec<String> = self.callables.into_iter().collect();
        callables.sort();
        let closures = closures.into_iter().map(|span| ExactCollectors {
            closures: HashSet::from([span]),
            ..ExactCollectors::default()
        });
        let callables = callables.into_iter().map(|name| ExactCollectors {
            callables: HashSet::from([name]),
            ..ExactCollectors::default()
        });
        closures.chain(callables).collect()
    }
}

/// Checks a program, then checks it again with the exact-`array` body view installed for the
/// callables that may receive string keys.
///
/// `check` runs one whole-program check with the given callables on the exact view. The first
/// run answers whenever no call may pass a string key to a variadic. When all candidates together
/// are refused, each is added on its own so that one body using a list-only builtin does not cost
/// the others their correct view.
///
/// The first run may itself refuse a function whose keyed collector is an `iterable`
/// (`count($xs)`, `f(...$xs)`), which the exact view accepts. Its error is reported unless the
/// program checks with every keyed function and method on the exact view.
pub(crate) fn check_with_keyed_closures(check: impl Fn(&ExactCollectors) -> Checked) -> Checked {
    let base = check(&ExactCollectors::default());
    let refused = base.1.is_err();
    let candidates_of = |checker: &Checker| {
        let mut candidates = checker.exact_collector_candidates();
        if refused {
            candidates.closures.clear();
        }
        candidates
    };
    let mut candidates = candidates_of(&base.0);
    if candidates.is_empty() {
        return base;
    }
    let exact = loop {
        let exact = check(&candidates);
        if !candidates.absorb(candidates_of(&exact.0)) {
            break exact;
        }
    };
    if exact.1.is_ok() {
        return exact;
    }
    let ordered = candidates.split();
    if refused || ordered.len() == 1 {
        return base;
    }
    let mut best = base;
    let mut kept = ExactCollectors::default();
    for candidate in ordered {
        let mut attempt = kept.clone();
        attempt.absorb(candidate);
        let exact = check(&attempt);
        if exact.1.is_ok() {
            best = exact;
            kept = attempt;
        }
    }
    best
}

impl Checker {
    /// Returns the callables this walk found whose collector may be filled with string keys.
    fn exact_collector_candidates(&self) -> ExactCollectors {
        let mut found = ExactCollectors {
            closures: HashSet::new(),
            callables: self.keyed_variadic_callables.clone(),
        };
        if self.callable_value_may_receive_names {
            found.closures.extend(self.variadic_closures.iter().copied());
            found.callables.extend(self.descriptor_variadic_callables.iter().cloned());
        }
        found
    }

    /// Returns the type a function or method body reads its by-value collector with, given the
    /// `storage` its signature publishes.
    pub(crate) fn callable_collector_body_type(&self, name: &str, storage: &PhpType) -> PhpType {
        if self.exact_collectors.callables.contains(name)
            && *storage == crate::types::signatures::descriptor_variadic_container()
        {
            PhpType::php_array()
        } else {
            storage.clone()
        }
    }

    /// Returns whether unpacking `source` may deliver string keys, or boxed values, that its
    /// static type does not rule out: PHP's exact `array`, a `mixed` value, and a list of
    /// `mixed` when `boxed_lists` asks for it.
    pub(crate) fn unpack_source_is_opaque(
        &mut self,
        source: &Expr,
        env: &TypeEnv,
        boxed_lists: bool,
    ) -> bool {
        match self.infer_type(source, env) {
            Ok(PhpType::Array(element)) => boxed_lists && element.codegen_repr() == PhpType::Mixed,
            Ok(ty) => ty.is_php_array() || ty == PhpType::Mixed,
            Err(_) => false,
        }
    }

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
        if self.exact_collectors.closures.contains(&span) {
            PhpType::php_array()
        } else {
            storage.clone()
        }
    }

    /// Notes a call through a callable value whose arguments may carry string keys.
    pub(crate) fn observe_callable_value_call(&mut self, expr: &Expr, env: &TypeEnv) {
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
    fn args_may_pass_names(&mut self, args: &[Expr], env: &TypeEnv) -> bool {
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
