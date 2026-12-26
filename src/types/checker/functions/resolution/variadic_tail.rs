//! Purpose:
//! Decides the storage of a by-value variadic parameter from the arguments its call sites collect.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution::{call, specialization, signature}` and the
//!   variant-group resolution in `crate::types::checker::driver::functions`.
//!
//! Key details:
//! - One element type describes the whole collector, so arguments that disagree make it
//!   `array<mixed>`. PHP performs no conversion here, so the coercion order of `wider_type`
//!   (`string` absorbs `float`) must not decide it.
//! - The container only widens: `array<T>` → `array<mixed>` → `iterable`, which bounds every
//!   re-walk of the body.
//! - A declared element type is a contract. Its collector moves only for a tail that carries
//!   string keys, because the caller hands such a tail over as a hash.
//! - A call reached while the callee's body is being walked cannot re-specialize it. Its tail is
//!   recorded and the body is walked again with the wider container.

use std::collections::HashSet;

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::call_args::CallArgPlan;
use crate::types::signatures::descriptor_variadic_container;
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::super::{Checker, FnDecl};

impl Checker {
    /// Returns the container the tail collected by one call needs, or `None` when the call
    /// certainly collects nothing.
    ///
    /// The shared call plan decides which values reach the collector
    /// (`CallArgPlan::possible_variadic_args`); this only joins their types.
    pub(super) fn variadic_tail_container(
        &mut self,
        name: &str,
        plan: &CallArgPlan,
        env: &TypeEnv,
    ) -> Result<Option<PhpType>, CompileError> {
        let collected = plan.possible_variadic_args();
        match self.variadic_tail_keys(&collected, false, env) {
            TailKeys::Named => return Ok(Some(self.keyed_function_container(name))),
            TailKeys::Opaque => {
                self.note_keyed_function_collector(name);
                return Ok(Some(descriptor_variadic_container()));
            }
            TailKeys::List => {}
        }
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

    /// Returns the container a declared `T ...$xs` starts with at the function's first call.
    ///
    /// A named or keyed tail reaches the callee as a hash, which a body compiled for `array<T>`
    /// would read as an indexed block. `widened_variadic_container` covers the later calls, but a
    /// call inside a function body is checked only once, so the first call has to decide as well.
    /// It starts with the descriptor container (`array<mixed>`), which dispatches on the runtime
    /// heap kind like `iterable` and, unlike it, still accepts `count($xs)` and `$xs[$key]`.
    pub(super) fn declared_variadic_container(
        &mut self,
        name: &str,
        element: PhpType,
        plan: &CallArgPlan,
        env: &TypeEnv,
    ) -> PhpType {
        let typed = element.codegen_repr() != PhpType::Mixed;
        if self.variadic_tail_keys(&plan.possible_variadic_args(), typed, env) == TailKeys::List {
            return PhpType::Array(Box::new(element));
        }
        self.note_keyed_function_collector(name);
        descriptor_variadic_container()
    }

    /// Returns the container a definitely keyed tail moves `name`'s collector to, and notes the
    /// function as one to check with the exact `array` body view.
    ///
    /// That view needs the descriptor container. Until it is installed the collector is an
    /// `iterable`, which refuses at compile time what would misread a hash.
    fn keyed_function_container(&mut self, name: &str) -> PhpType {
        self.note_keyed_function_collector(name);
        if self.exact_collectors.callables.contains(name) {
            descriptor_variadic_container()
        } else {
            PhpType::Iterable
        }
    }

    /// Records that a call may fill `name`'s collector with string keys. A call that names an
    /// include variant group reaches every variant.
    fn note_keyed_function_collector(&mut self, name: &str) {
        let variants = self.function_variant_groups.get(name).cloned().unwrap_or_default();
        self.keyed_variadic_callables.extend(variants);
        self.keyed_variadic_callables.insert(name.to_string());
    }

    /// Classifies the string keys a tail made of the `collected` arguments can carry here.
    ///
    /// `typed` tells that the collector stores a concrete element type, which a list of `mixed`
    /// values does not fit either.
    fn variadic_tail_keys(&mut self, collected: &[Expr], typed: bool, env: &TypeEnv) -> TailKeys {
        if variadic_tail_needs_iterable(
            collected,
            env,
            &self.reference_entry_locals,
            &self.active_external_ref_bindings,
        ) {
            return TailKeys::Named;
        }
        let opaque = collected.iter().any(|arg| match &arg.kind {
            ExprKind::Spread(source) => self.unpack_source_is_opaque(source, env, typed),
            _ => false,
        });
        if opaque { TailKeys::Opaque } else { TailKeys::List }
    }

    /// Returns the collector's slot and its wider container when this call does not fit the
    /// stored one, or `None` when the stored container already describes the call.
    ///
    /// A declared element type is a contract and never moves for a disagreeing value; only a
    /// tail that carries, or may carry, string keys moves its container. The `array<int>`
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
        let stored = &sig.params[index].1;
        let declared = sig.declared_params.get(index).copied().unwrap_or(false);
        let incoming = if declared {
            let typed = !matches!(stored, PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed);
            match self.variadic_tail_keys(&plan.possible_variadic_args(), typed, env) {
                TailKeys::List => return Ok(None),
                TailKeys::Named => self.keyed_function_container(name),
                TailKeys::Opaque => {
                    self.note_keyed_function_collector(name);
                    descriptor_variadic_container()
                }
            }
        } else {
            let Some(incoming) = self.variadic_tail_container(name, plan, env)? else {
                return Ok(None);
            };
            incoming
        };
        let first_tail = self.param_specialization_seen.insert((name.to_string(), index));
        let placeholder = PhpType::Array(Box::new(PhpType::Int));
        let widened = if first_tail && !declared && *stored == placeholder {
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

/// The string keys a call's variadic tail can carry.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TailKeys {
    /// Only positional values.
    List,
    /// An unpacked source whose static type does not tell a list from a hash.
    Opaque,
    /// Named arguments, or an unpacked hash.
    Named,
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

/// Joins two collector containers. `iterable` holds string keys as well, so it absorbs a list.
fn join_variadic_containers(stored: &PhpType, incoming: PhpType) -> PhpType {
    match (stored, incoming) {
        (PhpType::Array(left), PhpType::Array(right)) => {
            PhpType::Array(Box::new(join_variadic_elements((**left).clone(), *right)))
        }
        (_, PhpType::Iterable) => PhpType::Iterable,
        _ => stored.clone(),
    }
}

/// Returns whether a call's variadic tail must preserve string keys at runtime.
fn variadic_tail_needs_iterable(
    collected: &[Expr],
    env: &TypeEnv,
    reference_entry_locals: &HashSet<String>,
    external_ref_bindings: &HashSet<String>,
) -> bool {
    collected.iter().any(|arg| match &arg.kind {
        ExprKind::Spread(inner) => function_spread_source_keeps_runtime_keys(
            inner,
            env,
            reference_entry_locals,
            external_ref_bindings,
        ),
        ExprKind::NamedArg { .. } => true,
        _ => false,
    })
}

/// Returns whether a spread source can carry string keys into a variadic function tail.
///
/// A hash keyed only by integers unpacks positionally, like a list, when its values have one
/// concrete type, so a sorted list still fills a typed variadic. It keeps the boxed `iterable`
/// tail, as every hash did before, when its values are `mixed` (lowering can only convert
/// values the checker proved to be the variadic's scalar) or when an entry of it is bound by
/// reference somewhere in the body (lowering then holds its values boxed, which the checked
/// value type does not show), or when it is a by-reference parameter or capture of the body
/// (code outside it can store other values, and a closure's capture keeps the type it had when
/// the closure was checked).
fn function_spread_source_keeps_runtime_keys(
    expr: &Expr,
    env: &TypeEnv,
    reference_entry_locals: &HashSet<String>,
    external_ref_bindings: &HashSet<String>,
) -> bool {
    match &expr.kind {
        ExprKind::Variable(name) => match env.get(name) {
            Some(PhpType::AssocArray { key, value }) => {
                **key != PhpType::Int
                    || matches!(value.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
                    || reference_entry_locals.contains(name)
                    || external_ref_bindings.contains(name)
            }
            Some(PhpType::Iterable) => true,
            _ => false,
        },
        ExprKind::ArrayLiteralAssoc(_) => true,
        _ => matches!(
            crate::types::checker::infer_expr_type_syntactic(expr),
            PhpType::AssocArray { .. } | PhpType::Iterable
        ),
    }
}
