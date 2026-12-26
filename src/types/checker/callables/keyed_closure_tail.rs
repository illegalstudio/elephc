//! Purpose:
//! Decides which closures read their by-value variadic collector as PHP's exact `array`, and
//! repeats the whole-program check until that choice covers functions and methods too.
//! `array<mixed>` is the collector's ABI storage, but a call that passes string keys fills it
//! with a hash, while the builtin lowerings read `array<mixed>` as an indexed list.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl()` picks the closures.
//! - `Checker::infer_type()` reports the calls that may pass names to a callable value.
//! - `Checker::prepare_closure_signature_context_with_param_hints()` types the body.
//!
//! Key details:
//! - Only the BODY view changes; callers and descriptors keep `descriptor_variadic_container()`.
//! - A closure value escapes, so its callers cannot be listed. Every variadic closure is a
//!   candidate once any call in the program may pass string keys to a callable value.
//! - Some builtins refuse an exact `array` at compile time. A closure whose exact view makes the
//!   program fail to check keeps `array<mixed>`, so no accepted program is refused.
//! - `keyed_callable_tail` lists the functions and methods, whose direct callers are known.

use std::collections::{BTreeSet, HashSet};

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::super::Checker;

/// The outcome of one whole-program check.
type Checked = Result<(Checker, TypeEnv), CompileError>;

/// The declarations whose by-value variadic collector a check reads as PHP's exact `array`.
#[derive(Clone, Default)]
pub(crate) struct KeyedCollectors {
    /// Closures, by the span of their expression.
    pub(crate) closures: HashSet<Span>,
    /// Functions and methods, by the key `keyed_callable_tail` describes.
    pub(crate) callables: HashSet<String>,
}

/// One closure, or one group of functions or methods that must share its collector storage.
enum KeyedItem {
    Callables(BTreeSet<String>),
    Closure(Span),
}

impl KeyedCollectors {
    /// Adds the declarations of `item`.
    fn add(&mut self, item: &KeyedItem) {
        match item {
            KeyedItem::Closure(span) => {
                self.closures.insert(*span);
            }
            KeyedItem::Callables(keys) => self.callables.extend(keys.iter().cloned()),
        }
    }

    /// Returns whether every declaration of `item` is already included.
    fn includes(&self, item: &KeyedItem) -> bool {
        match item {
            KeyedItem::Closure(span) => self.closures.contains(span),
            KeyedItem::Callables(keys) => keys.iter().all(|key| self.callables.contains(key)),
        }
    }
}

/// Lists the declarations a finished check wants on the exact view, in a stable order.
fn wanted_items(checker: &Checker) -> Vec<KeyedItem> {
    let mut items: Vec<KeyedItem> =
        checker.runtime_unpack_families().into_iter().map(KeyedItem::Callables).collect();
    if checker.callable_value_may_receive_names {
        let mut spans: Vec<Span> = checker.variadic_closures.iter().copied().collect();
        spans.sort_by_key(|span| (span.source_id(), span.line, span.col));
        items.extend(spans.into_iter().map(KeyedItem::Closure));
    }
    items
}

/// Checks a program, then checks it again with the exact-`array` body view installed for the
/// closures, functions and methods whose collector may receive string keys.
///
/// `check` runs one whole-program check with the given declarations on the exact view. The
/// first run is authoritative: its errors are reported, and it answers whenever no collector
/// may receive a string key. When all candidates together are refused, each is added on its own
/// so that one body using a list-only builtin does not cost the others their correct view.
/// An exact collector can itself be unpacked into another callee, so the search repeats until a
/// check wants nothing new; every round installs or refuses a declaration, which bounds it.
pub(crate) fn check_with_keyed_collectors(check: impl Fn(&KeyedCollectors) -> Checked) -> Checked {
    let mut keyed = KeyedCollectors::default();
    let mut best = check(&keyed)?;
    let mut refused = KeyedCollectors::default();
    loop {
        let candidates: Vec<KeyedItem> = wanted_items(&best.0).into_iter()
            .filter(|item| !keyed.includes(item) && !refused.includes(item))
            .collect();
        if candidates.is_empty() {
            return Ok(best);
        }
        let mut together = keyed.clone();
        candidates.iter().for_each(|item| together.add(item));
        if let Ok(exact) = check(&together) {
            (best, keyed) = (exact, together);
            continue;
        }
        for item in &candidates {
            let mut alone = keyed.clone();
            alone.add(item);
            // The combined check just refused a single candidate; asking again changes nothing.
            match (candidates.len() > 1).then(|| check(&alone)) {
                Some(Ok(exact)) => (best, keyed) = (exact, alone),
                _ => refused.add(item),
            }
        }
    }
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
