//! Purpose:
//! Moves a method's by-value variadic collector (`string ...$xs`) onto storage that can hold
//! string keys, once a call site passes a named or keyed tail, or unpacks an array whose keys
//! are only known at run time.
//!
//! Called from:
//! - Class, static, interface and constructor call inference in
//!   `crate::types::checker::inference::objects`.
//!
//! Key details:
//! - The caller hands a keyed tail over as a hash. A body compiled for `array<T>` reads that
//!   hash's header as an indexed block, so it crashes or silently yields wrong elements.
//! - Only the storage moves, to `crate::types::signatures::descriptor_variadic_container`; the
//!   declared element type stays in `param_type_exprs` and still validates every argument.
//! - Every override a dispatch can select moves with the method. The method ABI adapters bridge an
//!   `array<T>` caller to an `array<mixed>` implementation, but not the reverse.
//! - The moved methods are noted for the exact `array` body view
//!   (`crate::types::checker::callables::keyed_closure_tail`). An undeclared collector moves here
//!   only once that view is installed; until then its call sites use `iterable`.
//! - Changed class signatures make `type_check_methods_until_stable` check the bodies again.

use crate::parser::ast::{Expr, ExprKind};
use crate::types::signatures::{
    descriptor_variadic_container, has_by_value_collector, variadic_param_index,
};
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::super::Checker;
use super::methods::method_variadic_tail_needs_iterable;

impl Checker {
    /// Widens the collector of `owner::method_key`, and of every override and inherited copy
    /// below `owner`, when the arguments of this call may fill it with string keys.
    ///
    /// Does nothing when `owner` has no such method.
    pub(super) fn widen_method_variadic(
        &mut self,
        owner: &str,
        method_key: &str,
        is_static: bool,
        args: &[Expr],
        env: &TypeEnv,
    ) {
        let sig = self.classes.get(owner).and_then(|class_info| {
            let methods = if is_static { &class_info.static_methods } else { &class_info.methods };
            methods.get(method_key)
        });
        let Some(sig) = sig.filter(|sig| has_by_value_collector(sig)).cloned() else {
            return;
        };
        if self.collector_may_receive_keys(&sig, args, env) {
            self.note_keyed_method_family(owner, method_key, is_static, collector_is_declared(&sig));
        }
    }

    /// Widens an interface method's collector, and that of every implementation an
    /// interface-typed receiver can select, when this call may fill it with string keys.
    pub(super) fn widen_interface_method_variadic(
        &mut self,
        interface_name: &str,
        method_key: &str,
        args: &[Expr],
        env: &TypeEnv,
    ) {
        let Some(sig) = self
            .interfaces
            .get(interface_name)
            .and_then(|interface_info| interface_info.methods.get(method_key))
            .filter(|sig| has_by_value_collector(sig))
            .cloned()
        else {
            return;
        };
        if !self.collector_may_receive_keys(&sig, args, env) {
            return;
        }
        let implementers: Vec<String> = self
            .classes
            .iter()
            .filter(|(_, info)| info.interfaces.iter().any(|name| name == interface_name))
            .map(|(name, info)| {
                info.method_impl_classes.get(method_key).unwrap_or(name).clone()
            })
            .collect();
        let declared = collector_is_declared(&sig);
        let moves = declared || implementers.iter().any(|owner| self.method_view_is_exact(owner, method_key));
        if let Some(sig) = self
            .interfaces
            .get_mut(interface_name)
            .and_then(|interface_info| interface_info.methods.get_mut(method_key))
            .filter(|_| moves)
        {
            move_collector_to_descriptor_container(sig);
        }
        for owner in implementers {
            self.note_keyed_method_family(&owner, method_key, false, declared);
        }
    }

    /// Returns whether the body of `owner::method_key` reads its collector as an exact `array`.
    pub(super) fn method_view_is_exact(&self, owner: &str, method_key: &str) -> bool {
        self.exact_collectors.callables.contains(&format!("{owner}::{method_key}"))
    }

    /// Notes `owner::method_key` and every descendant's entry for that method as keyed, and moves
    /// their collectors onto the descriptor container when the element type is declared or the
    /// body already has the exact view.
    fn note_keyed_method_family(
        &mut self,
        owner: &str,
        method_key: &str,
        is_static: bool,
        declared: bool,
    ) {
        let moves = declared || self.method_view_is_exact(owner, method_key);
        for class_name in self.class_and_descendants(owner) {
            self.keyed_variadic_callables.insert(format!("{class_name}::{method_key}"));
            let sig = self.classes.get_mut(&class_name).filter(|_| moves).and_then(|class_info| {
                let methods =
                    if is_static { &mut class_info.static_methods } else { &mut class_info.methods };
                methods.get_mut(method_key)
            });
            if let Some(sig) = sig {
                move_collector_to_descriptor_container(sig);
            }
        }
    }

    /// Returns whether `args` may put string keys into the collector of `sig`, or boxed values a
    /// declared element type cannot store.
    fn collector_may_receive_keys(&mut self, sig: &FunctionSig, args: &[Expr], env: &TypeEnv) -> bool {
        let regular = crate::types::call_args::regular_param_count(sig);
        if method_variadic_tail_needs_iterable(args, sig, regular, env) {
            return true;
        }
        let typed = collector_is_declared(sig)
            && variadic_param_index(sig).is_some_and(|index| {
                !matches!(&sig.params[index].1, PhpType::Array(element)
                    if element.codegen_repr() == PhpType::Mixed)
            });
        args.iter().any(|arg| match &arg.kind {
            ExprKind::Spread(source) => self.unpack_source_is_opaque(source, env, typed),
            _ => false,
        })
    }
}

/// Gives a by-value collector exactly the descriptor container.
///
/// A nullable or union element (`?string ...$xs`) already has boxed storage, but the exact body
/// view and its entry check are selected by the container type itself.
fn move_collector_to_descriptor_container(sig: &mut FunctionSig) {
    if let Some(index) = variadic_param_index(sig).filter(|_| has_by_value_collector(sig)) {
        sig.params[index].1 = descriptor_variadic_container();
    }
}

/// Returns whether the variadic of `sig` declares an element type.
fn collector_is_declared(sig: &FunctionSig) -> bool {
    variadic_param_index(sig)
        .and_then(|index| sig.declared_params.get(index))
        .copied()
        .unwrap_or(false)
}
