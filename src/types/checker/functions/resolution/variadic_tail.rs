//! Purpose:
//! Decides the storage of an untyped by-value variadic parameter from the arguments its call
//! sites collect.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution::{call, specialization, signature}` and the
//!   variant-group resolution in `crate::types::checker::driver::functions`.
//!
//! Key details:
//! - One element type describes the whole collector, so arguments that disagree make it
//!   `array<mixed>`. PHP performs no conversion here, so the coercion order of `wider_type`
//!   (`string` absorbs `float`) must not decide it.
//! - The container only widens: `array<T>` → `array<mixed>`, which bounds every re-walk of the
//!   body. `callables::keyed_variadic_tail` decides when string keys require `array<mixed>`.
//! - A call reached while the callee's body is being walked cannot re-specialize it. Its tail is
//!   recorded and the body is walked again with the wider container.

use crate::errors::CompileError;
use crate::types::call_args::CallArgPlan;
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::super::{Checker, FnDecl};

impl Checker {
    /// Returns the container the tail collected by one call needs, or `None` when the call
    /// certainly collects nothing.
    ///
    /// The shared call plan decides which values reach the collector
    /// (`CallArgPlan::possible_variadic_args`); this only joins their types. A tail that can carry
    /// string keys is handled first, by `Checker::note_function_variadic_tail`.
    pub(super) fn variadic_tail_container(
        &mut self,
        plan: &CallArgPlan,
        env: &TypeEnv,
    ) -> Result<Option<PhpType>, CompileError> {
        let collected = plan.possible_variadic_args();
        let mut element: Option<PhpType> = None;
        for arg in &collected {
            let ty = if self.spreads_reference_entry_hash(arg, env) {
                PhpType::Mixed
            } else {
                variadic_element_storage(self.infer_type(arg, env)?)
            };
            // An empty literal unpacks no element.
            if ty == PhpType::Never {
                continue;
            }
            element = Some(match element {
                Some(current) => join_variadic_elements(current, ty),
                None => ty,
            });
        }
        Ok(element.map(|element| PhpType::Array(Box::new(element))))
    }

    /// Returns the collector's slot and its wider container when this call does not fit the
    /// stored one, or `None` when the stored container already describes the call.
    ///
    /// A declared element type is a contract and never moves for a disagreeing value; only a
    /// tail that can carry string keys moves its container to `array<mixed>`, and one that
    /// certainly does also marks the body, which must then be walked again. The `array<int>`
    /// placeholder of a function no call has filled yet is replaced once instead of joined.
    pub(super) fn widened_variadic_container(
        &mut self,
        name: &str,
        sig: &FunctionSig,
        plan: &CallArgPlan,
        env: &TypeEnv,
    ) -> Result<Option<(usize, PhpType)>, CompileError> {
        let Some(index) = crate::types::signatures::variadic_param_index(sig) else {
            return Ok(None);
        };
        if sig.ref_params.get(index).copied().unwrap_or(false) {
            return Ok(None);
        }
        let container = crate::types::signatures::descriptor_variadic_container();
        if self.note_function_variadic_tail(name, sig, &plan.possible_variadic_args(), env) {
            return Ok(Some((index, container)));
        }
        let stored = &sig.params[index].1;
        let declared = sig.declared_params.get(index).copied().unwrap_or(false);
        // Nothing widens the boxed container, and a declared element type stays.
        if declared || *stored == container {
            return Ok(None);
        }
        let Some(incoming) = self.variadic_tail_container(plan, env)? else {
            return Ok(None);
        };
        let first_tail = self.param_specialization_seen.insert((name.to_string(), index));
        let placeholder = PhpType::Array(Box::new(PhpType::Int));
        let widened = if first_tail && *stored == placeholder {
            incoming
        } else {
            join_variadic_containers(stored, incoming)
        };
        Ok((widened != *stored).then_some((index, widened)))
    }

    /// Records the tail of a call that reaches `name` while its body is being walked.
    ///
    /// A recursive call can collect what no outer call does (`r(2, 1)` whose body calls
    /// `r($n - 1, "s")`), and the walk's provisional signature cannot change under it.
    /// `resolve_function_signature` joins the recorded container and walks the body again. A
    /// call that names an include variant group is recorded for every variant, which must keep
    /// one signature.
    pub(super) fn record_in_flight_variadic_tail(
        &mut self,
        name: &str,
        sig: &FunctionSig,
        plan: &CallArgPlan,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let Some((_, container)) = self.widened_variadic_container(name, sig, plan, env)? else {
            return Ok(());
        };
        let targets = self
            .function_variant_groups
            .get(name)
            .cloned()
            .unwrap_or_else(|| vec![name.to_string()]);
        for target in targets {
            let joined = match self.in_flight_variadic_tails.get(&target) {
                Some(current) => join_variadic_containers(current, container.clone()),
                None => container.clone(),
            };
            self.in_flight_variadic_tails.insert(target, joined);
        }
        Ok(())
    }

    /// Joins the container recorded by in-flight calls into `param_types`, reporting whether the
    /// collector moved.
    pub(super) fn apply_in_flight_variadic_tail(
        &self,
        name: &str,
        decl: &FnDecl,
        param_types: &mut [(String, PhpType)],
    ) -> bool {
        let Some(recorded) = self.in_flight_variadic_tails.get(name) else {
            return false;
        };
        let Some((_, stored)) = param_types.get_mut(decl.params.len()) else {
            return false;
        };
        let widened = join_variadic_containers(stored, recorded.clone());
        if widened == *stored {
            return false;
        }
        *stored = widened;
        true
    }

    /// Resolves again the variants that completed before a sibling's recursive call widened the
    /// collector the whole group shares.
    pub(in crate::types::checker) fn reresolve_variants_behind_variadic_tail(
        &mut self,
        variants: &[String],
    ) -> Result<(), CompileError> {
        for variant in variants {
            if self.resolving_functions.contains(variant) {
                continue;
            }
            let (Some(decl), Some(sig)) =
                (self.fn_decls.get(variant).cloned(), self.functions.get(variant))
            else {
                continue;
            };
            let mut param_types = sig.params.clone();
            if self.apply_in_flight_variadic_tail(variant, &decl, &mut param_types) {
                self.resolve_function_signature(variant, &decl, param_types)?;
            }
        }
        Ok(())
    }
}

/// Maps one collected argument's type to an element type the collector can store.
///
/// An `iterable` value has no element layout of its own, and a lone `null` has no scalar slot.
fn variadic_element_storage(ty: PhpType) -> PhpType {
    if matches!(ty, PhpType::Iterable | PhpType::Void) {
        PhpType::Mixed
    } else {
        ty
    }
}

/// Joins two collected element types: equal types keep their storage, any others are boxed.
///
/// Two classes are boxed as well, like the elements of a list literal: reading both through the
/// first one's layout would misplace the second one's properties.
fn join_variadic_elements(left: PhpType, right: PhpType) -> PhpType {
    match (&left, &right) {
        _ if left == right => left,
        (PhpType::Never, _) => right,
        (_, PhpType::Never) => left,
        (PhpType::Bool, PhpType::False) | (PhpType::False, PhpType::Bool) => PhpType::Bool,
        _ => PhpType::Mixed,
    }
}

/// Joins two collector containers. `array<mixed>` holds a list or a hash, so it absorbs a list.
fn join_variadic_containers(stored: &PhpType, incoming: PhpType) -> PhpType {
    match (stored, incoming) {
        (PhpType::Array(left), PhpType::Array(right)) => {
            PhpType::Array(Box::new(join_variadic_elements((**left).clone(), *right)))
        }
        _ => stored.clone(),
    }
}
