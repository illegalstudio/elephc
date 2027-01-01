//! Purpose:
//! Finds the methods whose by-value variadic collector may receive string keys, gives them the
//! shared `array<mixed>` storage, and types their bodies with PHP's exact `array`.
//!
//! Called from:
//! - `Checker::infer_type()` reports every method and constructor call.
//! - `crate::types::checker::driver` installs the storage before any body is walked.
//! - `crate::types::checker::method_pass` types the collector in the body.
//!
//! Key details:
//! - The decision is made per method NAME. A call may run an override, an interface
//!   implementation or any class behind a `mixed` receiver, and all of them must agree on the
//!   collector the caller builds.
//! - Internal classes keep the container their synthesized bodies were written for.
//! - The declared element type stays in `param_type_exprs`, so arguments are still checked
//!   against it; only the storage moves.
//! - The body view is installed by the second walk of `super::keyed_closure_tail`.

use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::signatures::{promote_variadic_to_descriptor_container, variadic_param_index};
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::Checker;

/// Returns the slot of a collector that the source reads as an array of values.
///
/// By-reference elements are caller cells, and the synthesized `func_get_args()` collector is
/// never read by the source.
fn by_value_collector_index(sig: &FunctionSig) -> Option<usize> {
    let index = variadic_param_index(sig)?;
    (!sig.ref_params.get(index).copied().unwrap_or(false)
        && sig.params[index].0 != crate::func_args::HIDDEN_ARGS_PARAM)
        .then_some(index)
}

impl Checker {
    /// Returns whether `class_name` is provided by the compiler rather than by the program.
    pub(crate) fn is_compiler_provided_class(&self, class_name: &str) -> bool {
        self.internal_class_decls.contains(class_name)
            || self.classes.get(class_name).is_some_and(|info| info.is_internal)
    }

    /// Notes a method or constructor call that may put string keys in the callee's variadic tail,
    /// and moves every method it can reach to storage that holds them.
    ///
    /// Runs before the call is checked, so the call already sees the moved storage.
    pub(crate) fn observe_keyed_method_call(&mut self, expr: &Expr, env: &TypeEnv) {
        let (method, args) = match &expr.kind {
            ExprKind::MethodCall { method, args, .. }
            | ExprKind::NullsafeMethodCall { method, args, .. }
            | ExprKind::StaticMethodCall { method, args, .. } => (php_symbol_key(method), args),
            ExprKind::NewObject { args, .. }
            | ExprKind::NewDynamic { args, .. }
            | ExprKind::NewDynamicObject { args, .. }
            | ExprKind::NewScopedObject { args, .. } => ("__construct".to_string(), args),
            _ => return,
        };
        if self.observed_keyed_methods.contains(&method)
            || !args.iter().any(|arg| {
                matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_))
            })
            || !self.source_method_signatures(&method)
                .any(|sig| by_value_collector_index(sig).is_some())
        {
            return;
        }
        let mut unpacks_keys = false;
        let mut unpacks_boxed = false;
        for arg in args {
            let ExprKind::Spread(source) = &arg.kind else {
                continue;
            };
            match self.infer_type(source, env) {
                // A list. A collector holding a hash behind `array<mixed>` is no exception: its
                // body sees the exact `array` once the walk that selects it has run.
                Ok(PhpType::Array(element)) => {
                    unpacks_boxed |= element.codegen_repr() == PhpType::Mixed;
                }
                _ => unpacks_keys = true,
            }
        }
        let may_receive_keys = unpacks_keys
            || self.source_method_signatures(&method).any(|sig| {
                by_value_collector_index(sig).is_some_and(|index| {
                    args.iter().any(|arg| {
                        matches!(&arg.kind, ExprKind::NamedArg { name, .. }
                            if !sig.params[..index].iter().any(|(param, _)| param == name))
                    })
                })
            });
        if unpacks_boxed && !may_receive_keys {
            // Boxed elements do not fit a narrower collector, whatever their keys.
            self.store_keyed_method_collectors(&method);
        }
        if may_receive_keys {
            self.store_keyed_method_collectors(&method);
            self.observed_keyed_methods.insert(method);
        }
    }

    /// Notes that a callable value may run the variadic method `method`.
    pub(crate) fn observe_descriptor_variadic_method(&mut self, method: &str) {
        let method = php_symbol_key(method);
        if !self.descriptor_variadic_methods.contains(&method)
            && self.source_method_signatures(&method)
                .any(|sig| by_value_collector_index(sig).is_some())
        {
            self.descriptor_variadic_methods.insert(method);
        }
    }

    /// Iterates over every signature the program's own classes and interfaces give `method`.
    fn source_method_signatures<'a>(
        &'a self,
        method: &'a str,
    ) -> impl Iterator<Item = &'a FunctionSig> + 'a {
        self.classes
            .iter()
            .filter(|(name, _)| !self.is_compiler_provided_class(name))
            .flat_map(move |(_, info)| [info.methods.get(method), info.static_methods.get(method)])
            .chain(self.interfaces.values().flat_map(move |info| {
                [info.methods.get(method), info.static_methods.get(method)]
            }))
            .flatten()
    }

    /// Gives the methods installed for the exact body view their storage before any body is
    /// walked, so no call is checked against the narrower one.
    pub(crate) fn install_keyed_method_storage(&mut self) {
        for method in self.keyed_variadic_methods.clone() {
            self.store_keyed_method_collectors(&method);
        }
    }

    /// Moves the collector of every source method named `method` to `array<mixed>`.
    fn store_keyed_method_collectors(&mut self, method: &str) {
        let internal = &self.internal_class_decls;
        for (name, info) in self.classes.iter_mut() {
            if info.is_internal || internal.contains(name) {
                continue;
            }
            for table in [&mut info.methods, &mut info.static_methods] {
                if let Some(sig) = table.get_mut(method) {
                    promote_variadic_to_descriptor_container(sig);
                }
            }
        }
        for info in self.interfaces.values_mut() {
            for table in [&mut info.methods, &mut info.static_methods] {
                if let Some(sig) = table.get_mut(method) {
                    promote_variadic_to_descriptor_container(sig);
                }
            }
        }
    }

    /// Returns the type the body of `class_name::method` reads its collector with, and records
    /// the bodies that take the exact `array` view for lowering.
    pub(crate) fn method_collector_body_type(
        &mut self,
        class_name: &str,
        method: &str,
        storage: PhpType,
    ) -> PhpType {
        let exact = self.keyed_variadic_methods.contains(method)
            && storage == crate::types::signatures::descriptor_variadic_container()
            && !self.is_compiler_provided_class(class_name)
            && self.classes.get(class_name).is_some_and(|info| {
                info.methods
                    .get(method)
                    .or_else(|| info.static_methods.get(method))
                    .is_some_and(|sig| by_value_collector_index(sig).is_some())
            });
        if !exact {
            return storage;
        }
        self.exact_collector_methods.insert((class_name.to_string(), method.to_string()));
        PhpType::php_array()
    }

    /// Returns the methods this walk found that may be entered with a hash in their collector.
    pub(super) fn keyed_method_candidates(&self) -> std::collections::HashSet<String> {
        let mut candidates = self.observed_keyed_methods.clone();
        if self.callable_value_may_receive_names {
            candidates.extend(self.descriptor_variadic_methods.iter().cloned());
        }
        candidates
    }
}
