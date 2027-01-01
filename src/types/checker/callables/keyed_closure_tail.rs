//! Purpose:
//! Decides which closures and methods read their by-value variadic collector as PHP's exact `array`.
//! `array<mixed>` is the collector's ABI storage, but a call that passes string keys fills it
//! with a hash, while the builtin lowerings read `array<mixed>` as an indexed list.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl()` picks the callables.
//! - `Checker::infer_type()` reports the calls that may pass names to a callable value.
//! - `Checker::prepare_closure_signature_context_with_param_hints()` types the body.
//!
//! Key details:
//! - Only the BODY view changes; callers and descriptors keep `descriptor_variadic_container()`.
//! - A closure value escapes, so its callers cannot be listed. Every variadic closure is a
//!   candidate once any call in the program may pass string keys to a callable value.
//! - Methods are selected by name from the calls that reach them; see `super::keyed_method_tail`.
//! - Some builtins refuse an exact `array` at compile time. A callable whose exact view makes the
//!   program fail to check keeps `array<mixed>`, so no accepted program is refused.

use std::collections::HashSet;

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::super::Checker;

/// The outcome of one whole-program check.
type Checked = Result<(Checker, TypeEnv), CompileError>;

/// The callables whose bodies read their by-value variadic collector as an exact `array`.
#[derive(Clone, Default)]
pub(crate) struct KeyedCollectors {
    /// Closure literals, by span.
    pub(crate) closures: HashSet<Span>,
    /// Methods, by folded name; see `super::keyed_method_tail`.
    pub(crate) methods: HashSet<String>,
}

impl KeyedCollectors {
    /// Returns the callables that one finished walk found may be entered with string keys.
    fn candidates(checker: &Checker) -> Self {
        Self {
            closures: if checker.callable_value_may_receive_names {
                checker.variadic_closures.clone()
            } else {
                HashSet::new()
            },
            methods: checker.keyed_method_candidates(),
        }
    }

    /// Adds the callables of `other`, reporting whether any was new.
    fn extend(&mut self, other: Self) -> bool {
        let before = self.len();
        self.closures.extend(other.closures);
        self.methods.extend(other.methods);
        self.len() != before
    }

    /// Returns how many callables are selected.
    fn len(&self) -> usize {
        self.closures.len() + self.methods.len()
    }

    /// Splits the selection into single callables, in a stable order.
    fn singles(self) -> Vec<Self> {
        let mut closures: Vec<Span> = self.closures.into_iter().collect();
        closures.sort_by_key(|span| (span.source_id(), span.line, span.col));
        let mut methods: Vec<String> = self.methods.into_iter().collect();
        methods.sort();
        closures
            .into_iter()
            .map(|span| Self { closures: HashSet::from([span]), ..Self::default() })
            .chain(methods.into_iter().map(|method| Self {
                methods: HashSet::from([method]),
                ..Self::default()
            }))
            .collect()
    }
}

/// Checks a program, then checks it again with the exact-`array` body view installed for the
/// closures and methods that may receive string keys.
///
/// `check` runs one whole-program check with the given callables on the exact view. The first
/// run is authoritative: its errors are reported, and it answers whenever no call may pass a
/// string key to one of them. A body with the exact view can forward its keys to further
/// callables, so the selection grows until a walk finds no new one. When the selection is
/// refused, each callable is added on its own so that one body using a list-only builtin does
/// not cost the others their correct view.
pub(crate) fn check_with_keyed_collectors(check: impl Fn(&KeyedCollectors) -> Checked) -> Checked {
    let base = check(&KeyedCollectors::default())?;
    let mut selected = KeyedCollectors::candidates(&base.0);
    if selected.len() == 0 {
        return Ok(base);
    }
    while let Ok(exact) = check(&selected) {
        if !selected.extend(KeyedCollectors::candidates(&exact.0)) {
            return Ok(exact);
        }
    }
    if selected.len() == 1 {
        return Ok(base);
    }
    let mut best = base;
    let mut kept = KeyedCollectors::default();
    for single in selected.singles() {
        let mut attempt = kept.clone();
        attempt.extend(single);
        if let Ok(exact) = check(&attempt) {
            best = exact;
            kept = attempt;
        }
    }
    Ok(best)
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
        if self.keyed_variadic_closures.contains(&span) {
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
