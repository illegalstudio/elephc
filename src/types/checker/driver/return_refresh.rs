//! Purpose:
//! Settles the inferred returns of functions and methods together. A function body is first walked
//! before any method body, so an undeclared return that forwards a method's result starts from the
//! method's syntactic placeholder.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_pass()`.
//!
//! Key details:
//! - The method pass can change a method's inferred return, for example to `mixed` when an override
//!   returns another type (`crate::types::checker::override_returns`). Without another walk,
//!   `function g(A $o) { return $o->m(4); }` keeps `int` and its result is silently cast.
//! - A changed function return can in turn change a method that calls it, so both passes repeat
//!   until no function return moves. Only the last method pass reports its errors.

use std::collections::{BTreeMap, HashSet};

use crate::errors::CompileError;
use crate::types::traits::FlattenedClass;
use crate::types::PhpType;

use super::super::Checker;

/// Method passes one program may spend on settling function returns. Returns only move towards
/// `mixed`, but mutually recursive bodies could otherwise keep changing each other.
const MAX_RETURN_SETTLING_PASSES: usize = 8;

impl Checker {
    /// Checks method bodies and refreshes the functions that read them until neither changes an
    /// inferred function return.
    pub(super) fn type_check_methods_and_settle_function_returns(
        &mut self,
        methods: &[FlattenedClass],
        errors: &mut Vec<CompileError>,
    ) -> Result<(), CompileError> {
        let mut passes = 1;
        loop {
            let mut method_errors = Vec::new();
            self.type_check_methods_until_stable(methods, &mut method_errors)?;
            if !self.refresh_inferred_function_returns() || passes == MAX_RETURN_SETTLING_PASSES {
                errors.extend(method_errors);
                return Ok(());
            }
            passes += 1;
        }
    }

    /// Walks every completed function with an undeclared return again from its stored parameter
    /// types, and reports whether any of their returns changed.
    ///
    /// A body that no longer checks keeps its previous signature, as in
    /// `refresh_completed_inferred_callee`.
    fn refresh_inferred_function_returns(&mut self) -> bool {
        let before: BTreeMap<String, PhpType> = self
            .fn_decls
            .iter()
            .filter(|(name, decl)| {
                decl.return_type.is_none()
                    && decl.type_params.is_empty()
                    && !decl.internal_prelude
                    && self.completed_function_signatures.contains(*name)
            })
            .filter_map(|(name, _)| {
                self.functions.get(name).map(|sig| (name.clone(), sig.return_type.clone()))
            })
            .collect();
        // Function bodies are walked with the eval barrier off, as from the top level.
        let saved_eval_barrier = std::mem::replace(&mut self.eval_barrier_active, false);
        let saved_refreshed = self.refreshed_inferred_callees.replace(HashSet::new());
        for name in before.keys() {
            self.refresh_completed_inferred_callee(name);
        }
        self.refreshed_inferred_callees = saved_refreshed;
        self.eval_barrier_active = saved_eval_barrier;
        self.settle_variant_group_returns();
        self.widen_dynamic_only_passthrough_returns();
        before.iter().any(|(name, previous)| {
            self.functions.get(name).is_some_and(|sig| sig.return_type != *previous)
        })
    }

    /// Republishes include-variant groups after their variants were walked again.
    ///
    /// Every variant of a group shares one call signature. When the refreshed returns are the only
    /// difference left between undeclared variants, all of them return `mixed`.
    fn settle_variant_group_returns(&mut self) {
        let groups: Vec<Vec<String>> = self
            .function_variant_groups
            .iter()
            .filter(|(group, _)| self.functions.contains_key(*group))
            .map(|(_, variants)| variants.clone())
            .collect();
        for variants in groups {
            let returns: HashSet<_> = variants
                .iter()
                .filter_map(|name| self.functions.get(name))
                .filter(|sig| !sig.declared_return && !sig.by_ref_return)
                .map(|sig| sig.return_type.codegen_repr())
                .collect();
            if returns.len() > 1 {
                for name in &variants {
                    if let Some(sig) = self.functions.get_mut(name) {
                        if !sig.declared_return && !sig.by_ref_return {
                            sig.return_type = PhpType::Mixed;
                        }
                    }
                }
            }
            if let Some(first) = variants.first() {
                self.republish_groups_of_variant(first);
            }
        }
    }
}
