//! Purpose:
//! Refreshes the inferred return type of a function that returns what a method returns, or what a
//! property holds, once the method bodies have been checked.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl()`, in place of a single method pass.
//! - `crate::types::checker::inference::expr::calls_objects`, which records the readers.
//!
//! Key details:
//! - Functions are first walked from the top level, before any method body. A method without a
//!   declared return then has a syntactic guess, `int` when the returned expression says nothing,
//!   and `function f(C $c) { return $c->name(); }` kept that `int` for a string. A property
//!   without a declared type likewise has the type of its default until a method assigns it.
//! - Only the functions that read a member whose type changed are walked again. A walk reads
//!   the facts of the whole program, so repeating it for an unrelated function can only lose
//!   what its call sites proved.

use std::collections::{BTreeSet, HashMap};

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::ExprKind;
use crate::types::{traits::FlattenedClass, PhpType, TypeEnv};

use super::Checker;

/// Rounds of method bodies and callers, bounded because mutual recursion may not settle.
const MAX_ROUNDS: usize = 4;

/// Returns the key of a property, which cannot be the name of a method.
fn property_member(property: &str) -> String {
    format!("${property}")
}

impl Checker {
    /// Records that the function whose body is being walked reads the method or the property `kind`
    /// names, when that function's own return type is inferred.
    ///
    /// The name alone identifies the member: the receiver's class can be known only at run time.
    pub(super) fn record_member_reader(&mut self, kind: &ExprKind) {
        let Some(function) = self.current_function.as_ref() else { return };
        let members = match kind {
            ExprKind::MethodCall { method, .. } | ExprKind::NullsafeMethodCall { method, .. } => {
                [php_symbol_key(method), "__call".to_string()]
            }
            ExprKind::StaticMethodCall { method, .. } => {
                [php_symbol_key(method), "__callstatic".to_string()]
            }
            ExprKind::ClosureCall { .. } | ExprKind::ExprCall { .. } => {
                ["__invoke".to_string(), "__invoke".to_string()]
            }
            ExprKind::PropertyAccess { property, .. }
            | ExprKind::NullsafePropertyAccess { property, .. }
            | ExprKind::StaticPropertyAccess { property, .. } => {
                [property_member(property), "__get".to_string()]
            }
            _ => return,
        };
        if self
            .fn_decls
            .get(function)
            .is_none_or(|decl| decl.return_type.is_some() || decl.internal_prelude)
        {
            return;
        }
        let function = function.clone();
        for member in members {
            self.member_readers.entry(member).or_default().insert(function.clone());
        }
    }

    /// Checks every method body, and walks again the functions whose inferred return came from a
    /// member whose type the bodies settled.
    ///
    /// A function that changes can change what the methods calling it return, so both are
    /// repeated until no function changes.
    pub(super) fn check_methods_and_refresh_callers(
        &mut self,
        methods: &[FlattenedClass],
        errors: &mut Vec<CompileError>,
    ) -> Result<(), CompileError> {
        for _ in 0..MAX_ROUNDS {
            let before = self.inferred_member_types();
            self.type_check_methods_until_stable(methods, errors)?;
            if !errors.is_empty() {
                return Ok(());
            }
            let readers: BTreeSet<String> = self
                .inferred_member_types()
                .into_iter()
                .filter(|(member, ty)| before.get(member) != Some(ty))
                .filter_map(|((_, member), _)| self.member_readers.get(&member))
                .flatten()
                .cloned()
                .collect();
            let mut refreshed = false;
            for reader in readers {
                refreshed |= self.refresh_inferred_return(&reader);
            }
            if !refreshed {
                return Ok(());
            }
            self.widen_dynamic_only_passthrough_returns();
        }
        Ok(())
    }

    /// Returns the return type of every method and the type of every property that declares none,
    /// keyed by class and member.
    fn inferred_member_types(&self) -> HashMap<(String, String), PhpType> {
        let mut types = HashMap::new();
        for (class, info) in self.classes.iter().filter(|(_, info)| !info.is_internal) {
            for (method, sig) in info.methods.iter().chain(&info.static_methods) {
                if !sig.declared_return {
                    types.insert((class.clone(), method.clone()), sig.return_type.clone());
                }
            }
            for (slot, (property, ty)) in info.properties.iter().enumerate() {
                if !info.property_slot_is_declared(slot, property) {
                    types.insert((class.clone(), property_member(property)), ty.clone());
                }
            }
            for (property, ty) in &info.static_properties {
                if !info.declared_static_properties.contains(property) {
                    types.insert((class.clone(), property_member(property)), ty.clone());
                }
            }
        }
        types
    }

    /// Walks a completed function again with the parameter types its call sites settled, then the
    /// functions that read its result, and reports whether its return type changed.
    ///
    /// When a walk fails, every signature keeps its previous value, so a function that already
    /// checked is not refused. A `global` variable reads as `mixed`: the top-level types now
    /// describe the end of the program, not the calls.
    fn refresh_inferred_return(&mut self, name: &str) -> bool {
        if !self.completed_function_signatures.contains(name) {
            return false;
        }
        let (Some(decl), Some(sig)) =
            (self.fn_decls.get(name).cloned(), self.functions.get(name).cloned())
        else {
            return false;
        };
        let signatures = self.functions.clone();
        let completed = self.completed_function_signatures.clone();
        let failures = self.failed_function_body_errors.clone();
        let globals = std::mem::replace(&mut self.top_level_env, TypeEnv::new());
        let eval_barrier = std::mem::replace(&mut self.eval_barrier_active, false);
        let result = self
            .resolve_function_signature(name, &decl, sig.params.clone())
            .and_then(|_| self.refresh_readers_of_changed_return(name, &sig.return_type));
        self.eval_barrier_active = eval_barrier;
        self.top_level_env = globals;
        if result.is_err() {
            self.functions = signatures;
            self.completed_function_signatures = completed;
            self.failed_function_body_errors = failures;
            return false;
        }
        self.functions.get(name).is_some_and(|fresh| fresh.return_type != sig.return_type)
    }
}
