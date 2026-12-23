//! Purpose:
//! Moves a declared scalar variadic (`string ...$r`) to storage that can hold names when a call
//! unpacks a source whose string keys are only known at run time.
//!
//! Called from:
//! - `Checker::check_function_call()`, method, static-method and constructor call inference.
//! - The checker driver, for a function whose body was still being checked at the call.
//!
//! Key details:
//! - PHP collects an unpacked name no parameter declares. `array<string>` storage has no keys,
//!   so the collector becomes `signatures::descriptor_variadic_container()`; the declared
//!   element type stays in the signature and EIR lowering converts each element to it.
//! - A method is selected at run time, so every declaration of the method name moves together:
//!   an override reading another container than its call sites fill would misread it.

use crate::parser::ast::{Expr, ExprKind};
use crate::types::checker::Checker;
use crate::types::param_binding::runtime_scalar_variadic_element;
use crate::types::signatures::promote_variadic_to_descriptor_container;
use crate::types::{PhpType, TypeEnv};

use crate::errors::CompileError;

impl Checker {
    /// Promotes the scalar variadic of function `name` when `args` unpack a source that may
    /// hold names. A function still being resolved is promoted once every function has a
    /// signature.
    pub(crate) fn promote_spread_function_variadic(
        &mut self,
        name: &str,
        args: &[Expr],
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        if !self.functions.get(name).is_some_and(|sig| runtime_scalar_variadic_element(sig).is_some())
            || !self.spreads_may_hold_names(args, env)
        {
            return Ok(());
        }
        if self.resolving_functions.contains(name) {
            self.pending_spread_variadics.insert(name.to_string());
            return Ok(());
        }
        self.promote_descriptor_variadic_container(name)
    }

    /// Promotes the functions whose promotion had to wait for their own resolution.
    pub(crate) fn promote_pending_spread_variadics(&mut self) -> Result<(), CompileError> {
        for name in std::mem::take(&mut self.pending_spread_variadics) {
            self.promote_descriptor_variadic_container(&name)?;
        }
        Ok(())
    }

    /// Promotes every declaration of the method `method_key` when one of them takes a scalar
    /// variadic and `args` unpack a source that may hold names.
    pub(crate) fn promote_spread_method_variadics(
        &mut self,
        method_key: &str,
        args: &[Expr],
        env: &TypeEnv,
    ) {
        if !args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
            return;
        }
        let elements: Vec<_> = self.classes.values()
            .flat_map(|class| [class.methods.get(method_key), class.static_methods.get(method_key)])
            .chain(self.interfaces.values().flat_map(|interface| {
                [interface.methods.get(method_key), interface.static_methods.get(method_key)]
            }))
            .flatten()
            .filter(|sig| sig.variadic.is_some())
            .map(runtime_scalar_variadic_element)
            .collect();
        let Some(declared) = elements.iter().flatten().next() else {
            return;
        };
        // A declaration that accepts more (`mixed ...$r`) receives its elements unconverted, so
        // the call needs a collector that holds both.
        let differs = elements.iter().any(|element| element.as_ref() != Some(declared));
        if !differs && !self.spreads_may_hold_names(args, env) {
            return;
        }
        for class in self.classes.values_mut() {
            for table in [&mut class.methods, &mut class.static_methods] {
                if let Some(sig) = table.get_mut(method_key) {
                    promote_variadic_to_descriptor_container(sig);
                }
            }
        }
        // An interface only enums implement keeps its declared storage: their calls have a binder
        // of their own, and an adapter reboxes the collector.
        let class_contracts: std::collections::HashSet<String> = self.classes.iter()
            .filter(|(name, _)| !self.enums.contains_key(*name))
            .flat_map(|(_, class)| class.interfaces.iter().cloned())
            .collect();
        for (name, interface) in &mut self.interfaces {
            if !class_contracts.contains(name) {
                continue;
            }
            for table in [&mut interface.methods, &mut interface.static_methods] {
                if let Some(sig) = table.get_mut(method_key) {
                    promote_variadic_to_descriptor_container(sig);
                }
            }
        }
    }

    /// Returns whether an unpacked argument can hold string keys the checker does not see.
    ///
    /// A list with a concrete element type and a hash keyed only by integers cannot. A literal
    /// is expanded by the call planner; only what it unpacks in turn matters.
    fn spreads_may_hold_names(&mut self, args: &[Expr], env: &TypeEnv) -> bool {
        args.iter().any(|arg| {
            let ExprKind::Spread(source) = &arg.kind else {
                return false;
            };
            let ty = match &source.kind {
                ExprKind::ArrayLiteral(items) => return self.spreads_may_hold_names(items, env),
                ExprKind::ArrayLiteralAssoc(_) => return false,
                ExprKind::Variable(name) => env.get(name).cloned(),
                _ => self.infer_type(source, env).ok(),
            };
            match ty {
                Some(PhpType::Array(element)) => element.codegen_repr() == PhpType::Mixed,
                Some(PhpType::AssocArray { key, .. }) => *key != PhpType::Int,
                Some(_) => true,
                None => false,
            }
        })
    }
}
