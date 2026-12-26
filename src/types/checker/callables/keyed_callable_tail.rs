//! Purpose:
//! Decides which functions and methods read their by-value variadic collector as PHP's exact
//! `array`, because some call unpacks a source into them that is only bound at run time.
//!
//! Called from:
//! - `Checker::infer_type()` reports the calls (`observe_runtime_unpack_call`).
//! - `callables::keyed_closure_tail::check_with_keyed_collectors()` turns the reports into
//!   families and checks the program again with them installed.
//! - `crate::types::checker::driver` installs the methods' storage before any body is walked.
//!
//! Key details:
//! - A declared `int ...$rest` is stored as `array<int>`, which cannot hold the string-keyed
//!   entries an unpacked `array` may deliver. A keyed collector is passed as the descriptor
//!   container (`array<mixed>`, possibly a hash) and its body reads it as an exact `array`.
//! - Virtual dispatch calls every implementation through one ABI, so a method moves together
//!   with each related class and interface that has it. An include variant group moves whole.
//! - The key of a function is its canonical name; the key of a method is `Class::method` with
//!   the folded method name.

use std::collections::{BTreeSet, HashSet};

use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind, StaticReceiver};
use crate::types::call_args::regular_param_count;
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::Checker;

/// Builds the key a method is recorded and installed under.
pub(crate) fn method_key(class: &str, method: &str) -> String {
    format!("{class}::{}", php_symbol_key(method))
}

/// Returns whether `sig` declares a by-value variadic of its own and takes nothing by reference,
/// which are the signatures the run-time argument binder fills.
fn collects_by_value(sig: &FunctionSig) -> bool {
    sig.variadic.is_some()
        && !crate::func_args::sig_collects_surplus_args(sig)
        && !sig.ref_params.iter().any(|by_ref| *by_ref)
}

impl Checker {
    /// Returns whether the function or method under `key` has a keyed collector in this check.
    pub(crate) fn has_keyed_collector(&self, key: &str) -> bool {
        self.keyed_variadic_callables.contains(key)
    }

    /// Records the callee of a direct call that unpacks a source with run-time keys.
    pub(crate) fn observe_runtime_unpack_call(&mut self, expr: &Expr, env: &TypeEnv) {
        let args = match &expr.kind {
            ExprKind::FunctionCall { args, .. }
            | ExprKind::MethodCall { args, .. }
            | ExprKind::NullsafeMethodCall { args, .. }
            | ExprKind::StaticMethodCall { args, .. }
            | ExprKind::NewObject { args, .. }
            | ExprKind::NewDynamic { args, .. }
            | ExprKind::NewScopedObject { args, .. } => args,
            _ => return,
        };
        if !args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
            return;
        }
        for (callee, fixed) in self.source_variadic_callees(expr, env) {
            if self.runtime_unpack_callees.contains(&callee) {
                continue;
            }
            if self.unpacks_at_run_time(args, fixed, env) {
                self.runtime_unpack_callees.insert(callee);
            }
        }
    }

    /// Returns whether EIR lowering binds an unpack of `args` while it iterates the source.
    ///
    /// It does so for a boxed value, for a literal with a nested unpack and, when one of the
    /// `fixed` parameters may come from the source, for whatever is not provably a list. The
    /// last test errs towards `true`: a keyed collector also holds a list.
    fn unpacks_at_run_time(&mut self, args: &[Expr], fixed: usize, env: &TypeEnv) -> bool {
        args.iter().enumerate().any(|(index, arg)| {
            let ExprKind::Spread(source) = &arg.kind else { return false };
            let ty = match &source.kind {
                ExprKind::ArrayLiteralMixed(_) => return true,
                // `f(...[1, ...$rest])`: what the literal unpacks is only known once it is built.
                ExprKind::ArrayLiteral(_) if crate::types::call_args::literal_unpacks_value(source) => {
                    return true;
                }
                ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_) => return false,
                _ => self.infer_type(source, env).map(|ty| ty.codegen_repr()),
            };
            match ty {
                Ok(PhpType::Mixed) => true,
                Ok(PhpType::AssocArray { .. }) => index < fixed,
                Ok(PhpType::Array(_)) => index < fixed && !matches!(
                    source.kind,
                    ExprKind::Variable(_) | ExprKind::ArrayAccess { .. } | ExprKind::ErrorSuppress(_)
                ),
                _ => false,
            }
        })
    }

    /// Returns the `(class, name)` of each source callee with a by-value variadic that a direct
    /// call can name, with its number of fixed parameters; the class of a free function is empty.
    fn source_variadic_callees(
        &mut self,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Vec<((String, String), usize)> {
        let (classes, method) = match &expr.kind {
            ExprKind::FunctionCall { name, .. } => {
                let name = self
                    .canonical_function_name_folded(name.as_str())
                    .unwrap_or_else(|| name.as_str().to_string());
                let declared = self.fn_decls.contains_key(&name)
                    || self.function_variant_groups.contains_key(&name);
                let sig = self.functions.get(&name).filter(|sig| declared && collects_by_value(sig));
                let fixed = sig.map(regular_param_count);
                return fixed.map(|fixed| ((String::new(), name), fixed)).into_iter().collect();
            }
            ExprKind::MethodCall { object, method, .. }
            | ExprKind::NullsafeMethodCall { object, method, .. } => {
                let receiver = self.infer_type(object, env).unwrap_or(PhpType::Void);
                (self.receiver_classes(&receiver), method.as_str())
            }
            ExprKind::StaticMethodCall { receiver, method, .. } => {
                (self.scoped_class(receiver).into_iter().collect(), method.as_str())
            }
            ExprKind::NewObject { class_name, .. } => {
                (vec![class_name.as_str().to_string()], "__construct")
            }
            // `new $class(...)` can construct any class.
            ExprKind::NewDynamic { .. } => (self.classes.keys().cloned().collect(), "__construct"),
            ExprKind::NewScopedObject { receiver, .. } => {
                (self.scoped_class(receiver).into_iter().collect(), "__construct")
            }
            _ => return Vec::new(),
        };
        let method = php_symbol_key(method);
        classes.into_iter()
            .map(|class| class.trim_start_matches('\\').to_string())
            .filter_map(|class| {
                let fixed = self.method_signatures(&class, &method)
                    .filter(|sig| collects_by_value(sig))
                    .map(regular_param_count)
                    .max()?;
                Some(((class, method.clone()), fixed))
            })
            .collect()
    }

    /// Lists the classes a method call on a receiver of type `receiver` can dispatch to.
    ///
    /// Without a single static class the call is dispatched by method name, through the one
    /// signature every class declaring the method shares, so each of them is a callee.
    fn receiver_classes(&self, receiver: &PhpType) -> Vec<String> {
        let objects: Vec<&str> = match receiver {
            PhpType::Object(class) => vec![class.as_str()],
            PhpType::Union(members) => members.iter()
                .filter_map(|member| match member {
                    PhpType::Object(class) => Some(class.as_str()),
                    PhpType::Mixed => Some(""),
                    _ => None,
                })
                .collect(),
            PhpType::Mixed => vec![""],
            _ => return Vec::new(),
        };
        match objects.as_slice() {
            [class] if !class.is_empty() => vec![class.to_string()],
            [] => Vec::new(),
            _ => self.classes.keys().cloned().collect(),
        }
    }

    /// Resolves a static receiver that names a class without evaluating anything.
    fn scoped_class(&self, receiver: &StaticReceiver) -> Option<String> {
        match receiver {
            StaticReceiver::Dynamic(_) => None,
            _ => self.static_receiver_class_without_inference(receiver),
        }
    }

    /// Returns the instance and static signatures `class` (or an interface) has for `method`,
    /// skipping the classes elephc itself declares.
    fn method_signatures<'a>(
        &'a self,
        class: &str,
        method: &'a str,
    ) -> impl Iterator<Item = &'a FunctionSig> {
        let class_info = self.classes.get(class).filter(|info| !info.is_internal);
        let interface = self.interfaces.get(class)
            .filter(|info| info.declaration_span.line != 0);
        class_info.into_iter()
            .flat_map(move |info| [info.methods.get(method), info.static_methods.get(method)])
            .chain(interface.into_iter()
                .flat_map(move |info| [info.methods.get(method), info.static_methods.get(method)]))
            .flatten()
    }

    /// Expands every recorded callee to the declarations that must share its collector storage.
    ///
    /// A family in which only some implementations take the hidden actual-argument count has no
    /// one ABI to bind for, so it is left to the lowering that selects the implementation first.
    pub(crate) fn runtime_unpack_families(&self) -> BTreeSet<BTreeSet<String>> {
        self.runtime_unpack_callees.iter()
            .map(|(class, name)| if class.is_empty() {
                let variants = self.function_variant_groups.get(name).into_iter().flatten().cloned();
                std::iter::once(name.clone()).chain(variants).collect()
            } else {
                self.method_family(class, name)
            })
            .filter(|family: &BTreeSet<String>| {
                let mut counts = family.iter()
                    .filter_map(|key| key.rsplit_once("::"))
                    .flat_map(|(class, method)| self.method_signatures(class, method))
                    .map(crate::func_args::sig_has_hidden_argc_param);
                let first = counts.next();
                counts.all(|count| Some(count) == first)
            })
            .collect()
    }

    /// Returns the keys of `method` in every class and interface connected to `class` through
    /// inheritance links between types that have the method.
    fn method_family(&self, class: &str, method: &str) -> BTreeSet<String> {
        let has_method = |name: &str| self.method_signatures(name, method).next().is_some();
        let mut links: Vec<(&str, &str)> = Vec::new();
        for (name, info) in self.classes.iter().filter(|(name, _)| has_method(name)) {
            links.extend(info.parent.iter().chain(&info.interfaces)
                .map(|ancestor| (name.as_str(), ancestor.as_str())));
        }
        for (name, info) in self.interfaces.iter().filter(|(name, _)| has_method(name)) {
            links.extend(info.parents.iter().map(|parent| (name.as_str(), parent.as_str())));
        }
        links.retain(|(_, ancestor)| has_method(ancestor));
        let mut family = HashSet::from([class]);
        loop {
            let size = family.len();
            for (descendant, ancestor) in &links {
                if family.contains(descendant) || family.contains(ancestor) {
                    family.extend([*descendant, *ancestor]);
                }
            }
            if family.len() == size {
                break;
            }
        }
        family.into_iter().map(|name| method_key(name, method)).collect()
    }

    /// Gives every keyed method, in classes and interfaces alike, the descriptor container.
    ///
    /// Runs once the class tables are final and before any body or call is checked, so callers,
    /// bodies and dispatch tables all read one storage.
    pub(crate) fn install_keyed_method_collectors(&mut self) {
        if self.keyed_variadic_callables.is_empty() {
            return;
        }
        let keyed = std::mem::take(&mut self.keyed_variadic_callables);
        let tables = self.classes.iter_mut()
            .map(|(name, info)| (name, &mut info.methods, &mut info.static_methods))
            .chain(self.interfaces.iter_mut()
                .map(|(name, info)| (name, &mut info.methods, &mut info.static_methods)));
        for (class, methods, static_methods) in tables {
            for (method, sig) in methods.iter_mut().chain(static_methods.iter_mut()) {
                if keyed.contains(&method_key(class, method)) {
                    crate::types::signatures::promote_variadic_to_descriptor_container(sig);
                }
            }
        }
        self.keyed_variadic_callables = keyed;
    }
}
