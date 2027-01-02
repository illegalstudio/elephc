//! Purpose:
//! Finds the variadic methods a call may hand string keys, and gives their collectors storage
//! that can hold them.
//!
//! Called from:
//! - `super::keyed_closure_tail`, which observes calls and drives the repeated checks.
//! - `crate::types::checker::driver`, once every class signature exists.
//! - `crate::types::checker::method_pass`, to type a method body's collector.
//!
//! Key details:
//! - Methods are selected by name, not by receiver class. A parent, its overrides and the
//!   interfaces they implement share one call ABI, so their collectors must change together.
//! - A call through a callable value may reach any method, so it selects all of them.
//! - Compiler-injected classes keep the storage their generated bodies were written for.
//! - Overrides that store equal elements differently (`Closure` and `object`) are selected too,
//!   and are refused when their collectors cannot share storage.
//! - By-reference collectors hold caller cells and are left alone.

use std::collections::BTreeSet;

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::signatures::{promote_variadic_to_descriptor_container, variadic_param_index};
use crate::types::{FunctionSig, TypeEnv};

use super::super::schema::validation::declaration_is_source;
use super::super::Checker;

/// The method names that some call may hand string keys.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct KeyedMethodNames {
    /// Whether an unresolvable call may reach every method.
    all: bool,
    keys: BTreeSet<String>,
    /// Names with a body that cannot read an exact `array`; they are never selected.
    refused: BTreeSet<String>,
}

impl KeyedMethodNames {
    /// Returns whether the method with this folded key is selected.
    fn contains(&self, key: &str) -> bool {
        !self.refused.contains(key) && (self.all || self.keys.contains(key))
    }

    /// Returns the names selected by either set.
    pub(super) fn union(&self, other: &Self) -> Self {
        Self {
            all: self.all || other.all,
            keys: self.keys.union(&other.keys).cloned().collect(),
            refused: self.refused.union(&other.refused).cloned().collect(),
        }
    }

    /// Withdraws the name of `method` (`Class::key`), in every class that has it.
    pub(super) fn refuse(&mut self, method: &str) {
        let key = method.rsplit("::").next().unwrap_or(method);
        self.refused.insert(key.to_string());
    }
}

/// Returns whether `sig` has a source-written collector that receives values.
fn has_value_collector(sig: &FunctionSig) -> bool {
    variadic_param_index(sig).is_some_and(|index| {
        sig.params[index].0 != crate::func_args::HIDDEN_ARGS_PARAM
            && !sig.ref_params.get(index).copied().unwrap_or(false)
    })
}

impl Checker {
    /// Notes a method or constructor call whose arguments may carry string keys.
    pub(super) fn observe_keyed_method_call(&mut self, expr: &Expr, env: &TypeEnv) {
        let (method, args) = match &expr.kind {
            ExprKind::MethodCall { method, args, .. }
            | ExprKind::NullsafeMethodCall { method, args, .. }
            | ExprKind::StaticMethodCall { method, args, .. } => (method.as_str(), args),
            ExprKind::NewObject { args, .. }
            | ExprKind::NewDynamic { args, .. }
            | ExprKind::NewScopedObject { args, .. } => ("__construct", args),
            _ => return,
        };
        let key = php_symbol_key(method);
        if !self.keyed_method_names.contains(&key) && self.args_may_pass_names(args, env) {
            self.keyed_method_names.insert(key);
        }
    }

    /// Asks for `array<mixed>` collectors in every method named `key`, because its declarations
    /// store the same values differently. `unshared_error` is reported if that is impossible.
    pub(crate) fn request_shared_method_storage(
        &mut self, key: String, unshared_error: Option<CompileError>,
    ) {
        if let Some(error) = unshared_error {
            self.unshared_collector_errors.push((key.clone(), error));
        }
        self.keyed_method_names.insert(key);
    }

    /// Returns the errors of methods that needed shared storage and did not get it. A name no
    /// class implements has no body that could misread its elements.
    pub(super) fn unshared_collector_failures(&self) -> Vec<CompileError> {
        self.unshared_collector_errors.iter()
            .filter(|(key, _)| {
                let mut name = KeyedMethodNames::default();
                name.keys.insert(key.clone());
                !self.keyed_collectors.storage.contains(key)
                    && self.keyed_method_bodies(&name).next().is_some()
            })
            .map(|(_, error)| error.clone())
            .collect()
    }

    /// Returns the methods this walk saw a call that may pass string keys to.
    pub(super) fn keyed_method_calls(&self) -> KeyedMethodNames {
        KeyedMethodNames {
            all: self.callable_value_may_receive_names,
            keys: self.keyed_method_names.iter().cloned().collect(),
            refused: BTreeSet::new(),
        }
    }

    /// Lists the source methods (`Class::key`) selected by `names` that have a by-value collector.
    pub(super) fn keyed_method_bodies<'a>(
        &'a self,
        names: &'a KeyedMethodNames,
    ) -> impl Iterator<Item = String> + 'a {
        self.classes.iter().flat_map(move |(class, info)| {
            info.methods.iter().map(|entry| (entry, &info.method_declaring_classes))
                .chain(info.static_methods.iter().map(|entry| (entry, &info.static_method_declaring_classes)))
                .filter(move |((key, sig), owners)| {
                    names.contains(key)
                        && has_value_collector(sig)
                        && owners.get(*key).is_none_or(|owner| owner == class)
                        && !info.is_internal
                        && declaration_is_source(self, class)
                })
                .map(move |((key, _), _)| format!("{class}::{key}"))
        })
    }

    /// Moves the selected collectors onto the storage that may hold a hash. Runs before any
    /// body is checked, so every body and call site sees one contract.
    pub(crate) fn promote_keyed_method_storage(&mut self) {
        let names = self.keyed_collectors.storage.clone();
        if names == KeyedMethodNames::default() { return; }
        let selected = |owner: Option<&String>, fallback: &str, key: &str| {
            let owner = owner.map_or(fallback, String::as_str);
            names.contains(key) && declaration_is_source(self, owner)
                && !self.classes.get(owner).is_some_and(|info| info.is_internal)
        };
        let mut classes = Vec::new();
        for (class, info) in &self.classes {
            for (is_static, methods, owners) in [
                (false, &info.methods, &info.method_declaring_classes),
                (true, &info.static_methods, &info.static_method_declaring_classes),
            ] {
                classes.extend(methods.iter()
                    .filter(|(key, sig)| has_value_collector(sig) && selected(owners.get(*key), class, key))
                    .map(|(key, _)| (class.clone(), is_static, key.clone())));
            }
        }
        let mut interfaces = Vec::new();
        for (interface, info) in &self.interfaces {
            for (is_static, methods, owners) in [
                (false, &info.methods, &info.method_declaring_interfaces),
                (true, &info.static_methods, &info.static_method_declaring_interfaces),
            ] {
                interfaces.extend(methods.iter()
                    .filter(|(key, sig)| has_value_collector(sig) && selected(owners.get(*key), interface, key))
                    .map(|(key, _)| (interface.clone(), is_static, key.clone())));
            }
        }
        for (class, is_static, key) in classes {
            let info = self.classes.get_mut(&class).expect("listed above");
            let methods = if is_static { &mut info.static_methods } else { &mut info.methods };
            promote_variadic_to_descriptor_container(methods.get_mut(&key).expect("listed above"));
        }
        for (interface, is_static, key) in interfaces {
            let info = self.interfaces.get_mut(&interface).expect("listed above");
            let methods = if is_static { &mut info.static_methods } else { &mut info.methods };
            promote_variadic_to_descriptor_container(methods.get_mut(&key).expect("listed above"));
        }
    }
}
