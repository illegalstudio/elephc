//! Purpose:
//! Handles function resolution specialization details for call checking.
//! Materializes signatures or specialized metadata used by argument validation and return inference.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution`
//!
//! Key details:
//! - Specialized and builtin signatures must expose the caller-visible parameter contract expected by call-argument planning.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType, TypeEnv};
use std::collections::HashSet;

use super::super::super::{Checker, FnDecl};

impl Checker {
    /// Walks an already resolved function again after the record of one of its callable
    /// parameters changed (a second caller's callback made it opaque).
    ///
    /// The body and the return type were inferred from the previous record, so
    /// `return $f($s)` would keep the first callback's result type for every caller. A function
    /// still being resolved, or a variant group, is left to its own walk.
    pub(crate) fn reresolve_after_callable_record_change(
        &mut self,
        name: &str,
    ) -> Result<(), CompileError> {
        if self.resolving_functions.contains(name) {
            return Ok(());
        }
        let (Some(stored_sig), Some(decl)) =
            (self.functions.get(name).cloned(), self.fn_decls.get(name).cloned())
        else {
            return Ok(());
        };
        self.resolve_function_signature(name, &decl, stored_sig.params.clone())?;
        Ok(())
    }

    /// Re-specializes a previously resolved function's signature when call-site type
    /// information allows more precise parameter types than the original declaration.
    ///
    /// For resolved (builtin or user-defined) functions, this performs call-site
    /// specialization: it infers actual argument types and updates the stored signature
    /// if the function was declared with inferred parameter types. For functions with
    /// multiple variants, all variants are updated to have identical signatures.
    ///
    /// Returns `Ok(true)` if specialization occurred, `Ok(false)` if the function
    /// was not found or no specialization was needed.
    pub(crate) fn respecialize_resolved_function_params_if_needed(
        &mut self,
        name: &str,
        args: &[Expr],
        caller_env: &TypeEnv,
    ) -> Result<bool, CompileError> {
        let Some(stored_sig) = self.functions.get(name).cloned() else {
            return Ok(false);
        };
        let resolving_variant_group = self
            .function_variant_groups
            .get(name)
            .is_some_and(|variants| {
                variants
                    .iter()
                    .any(|variant| self.resolving_functions.contains(variant))
            });
        if self.resolving_functions.contains(name) || resolving_variant_group {
            // A call to the function from inside its own body binds its parameters too: what it
            // passes is recorded and joined into the parameters before the body is walked again.
            if self.resolving_functions.contains(name) {
                self.record_recursive_call_widening(name, &stored_sig, args, caller_env)?;
            }
            return Ok(false);
        }

        let Some(param_types) =
            self.respecialized_param_types_for_call(name, &stored_sig, args, caller_env)?
        else {
            return Ok(false);
        };

        if let Some(decl) = self.fn_decls.get(name).cloned() {
            self.resolve_function_signature(name, &decl, param_types)?;
            return Ok(true);
        }

        let Some(variants) = self.function_variant_groups.get(name).cloned() else {
            return Ok(false);
        };

        for variant in &variants {
            if self.resolving_functions.contains(variant) {
                continue;
            }
            let decl = self.fn_decls.get(variant).cloned().ok_or_else(|| {
                CompileError::new(
                    crate::span::Span::dummy(),
                    &format!(
                        "Compiler error: function variant '{}' for '{}' has no declaration",
                        variant, name
                    ),
                )
            })?;
            let variant_param_types = param_types_for_decl(&decl, &param_types);
            self.resolve_function_signature(variant, &decl, variant_param_types)?;
        }

        let first_variant = variants.first().ok_or_else(|| {
            CompileError::new(
                crate::span::Span::dummy(),
                &format!("Function '{}' has no variants", name),
            )
        })?;
        let first_sig = self.functions.get(first_variant).cloned().ok_or_else(|| {
            CompileError::new(
                crate::span::Span::dummy(),
                &format!(
                    "Compiler error: function variant '{}' for '{}' has no signature",
                    first_variant, name
                ),
            )
        })?;
        for variant in variants.iter().skip(1) {
            let sig = self.functions.get(variant).cloned().ok_or_else(|| {
                CompileError::new(
                    crate::span::Span::dummy(),
                    &format!(
                        "Compiler error: function variant '{}' for '{}' has no signature",
                        variant, name
                    ),
                )
            })?;
            if sig != first_sig {
                let conflict_span = self.fn_decls.get(variant)
                    .map_or(crate::span::Span::dummy(), |decl| decl.span);
                return Err(CompileError::new(
                    conflict_span,
                    &format!(
                        "Function variants for '{}' must have identical signatures",
                        name
                    ),
                ));
            }
        }
        self.publish_function_signature(name.to_string(), first_sig);
        Ok(true)
    }

    /// Records the parameter types a call to the function being resolved needs.
    ///
    /// The call sits inside the body, so it cannot re-specialize the signature the body is being
    /// walked against; it used to be ignored, which left a parameter typed by the outer caller
    /// alone (`function f($a) { foreach ($a as $v) f($v); }` called with a list of ints kept
    /// `array<int>` while the recursive call passes an int, and the call read the int back as an
    /// array). Every undeclared parameter joins the type of the argument it receives; a spread
    /// makes the parameters it can bind `mixed`.
    /// `resolve_function_signature` applies the record and walks the body again.
    fn record_recursive_call_widening(
        &mut self,
        name: &str,
        stored_sig: &FunctionSig,
        args: &[Expr],
        caller_env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let regular_param_count = crate::types::call_args::regular_param_count(stored_sig);
        let mut widened = self
            .recursive_param_widenings
            .get(name)
            .cloned()
            .unwrap_or_else(|| stored_sig.params.clone());
        let mut bound = 0usize;
        for arg in args {
            let is_spread = matches!(arg.kind, ExprKind::Spread(_));
            let actual_ty = if is_spread {
                PhpType::Mixed
            } else {
                self.infer_type(arg, caller_env)?
            };
            let first = bound;
            // A spread binds every remaining regular parameter; any other argument binds one.
            let last = if is_spread { regular_param_count } else { bound + 1 };
            for index in first..last.min(regular_param_count) {
                let declared = stored_sig.declared_params.get(index).copied().unwrap_or(false);
                // A declared type is a contract the argument is checked against (a declared
                // `array` is then kept at the layout the outer callers gave it), not a guess.
                if declared {
                    continue;
                }
                if matches!(actual_ty, PhpType::Never)
                    || (matches!(actual_ty, PhpType::Void)
                        && !crate::codegen::sentinels::null_repr_is_tagged())
                {
                    continue;
                }
                if let Some((_, param_ty)) = widened.get_mut(index) {
                    *param_ty = Self::union_param_type(param_ty, &actual_ty);
                }
            }
            bound = last;
        }
        self.recursive_param_widenings.insert(name.to_string(), widened);
        Ok(())
    }

    /// Specializes an untyped user-defined function's signature from the actual argument
    /// types at a specific call site.
    ///
    /// For functions that were declared without explicit parameter type annotations,
    /// this infers concrete types from the call-site arguments and updates the stored
    /// signature in place. Handles both regular parameters and variadic parameters,
    /// including the special case of unknown-named variadic arguments which widen
    /// the variadic element type to `Iterable`.
    pub(crate) fn specialize_untyped_function_params(
        &mut self,
        name: &str,
        args: &[Expr],
        caller_env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let stored = self.functions.get(name).cloned();
        let regular_count = stored
            .as_ref()
            .map(crate::types::call_args::regular_param_count)
            .unwrap_or(0);
        let actual_arg_types = args
            .iter()
            .enumerate()
            .map(|(index, arg)| {
                match self.infer_type(arg, caller_env) {
                    Ok(ty) => Ok(ty),
                    Err(error)
                        if index < regular_count
                            && stored.as_ref().is_some_and(|sig| {
                                sig.ref_params.get(index).copied().unwrap_or(false)
                            })
                            && error.message.starts_with("Undefined variable: $") =>
                    {
                        Ok(PhpType::Mixed)
                    }
                    Err(error) => Err(error),
                }
            })
            .collect::<Result<Vec<_>, CompileError>>()?;
        let variadic_key = (name.to_string(), regular_count);
        let first_variadic_call = !self.param_specialization_seen.contains(&variadic_key);
        let variadic_has_unseen_callers = self.callable_param_has_unseen_callers(name);
        let variadic_is_declared = stored.as_ref().is_some_and(|sig| {
            sig.variadic.is_some() && sig.declared_params.last().copied().unwrap_or(false)
        });
        let variadic_tail_supplied = args.len() > regular_count;
        if let Some(stored_sig) = self.functions.get_mut(name) {
            let regular_param_count = crate::types::call_args::regular_param_count(stored_sig);
            let mut seen_idx = 0usize;
            for (arg, actual_ty) in args.iter().zip(actual_arg_types.iter()) {
                if matches!(arg.kind, ExprKind::Spread(_)) {
                    continue;
                }
                if seen_idx < regular_param_count
                    && !stored_sig
                        .declared_params
                        .get(seen_idx)
                        .copied()
                        .unwrap_or(false)
                    && !stored_sig.ref_params.get(seen_idx).copied().unwrap_or(false)
                    && stored_sig.params[seen_idx].1 == PhpType::Int
                    && *actual_ty != PhpType::Int
                {
                    stored_sig.params[seen_idx].1 = actual_ty.clone();
                }
                seen_idx += 1;
            }
            if stored_sig.variadic.is_some()
                && seen_idx > regular_param_count
                && !variadic_param_is_by_ref(stored_sig)
            {
                let regular_names: Vec<String> = stored_sig.params[..regular_param_count]
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect();
                if Self::has_unknown_named_variadic_arg(args, &regular_names) {
                    if let Some((_, variadic_ty)) = stored_sig.params.last_mut() {
                        *variadic_ty = PhpType::Iterable;
                    }
                } else if !variadic_is_declared {
                    if let Some((_, PhpType::Array(existing_elem_ty))) = stored_sig.params.last_mut() {
                        **existing_elem_ty = Self::variadic_element_after_call(
                            existing_elem_ty.as_ref(),
                            &actual_arg_types[regular_param_count..],
                            first_variadic_call,
                            variadic_has_unseen_callers,
                        );
                    }
                }
            }
        }
        if variadic_tail_supplied {
            self.param_specialization_seen.insert(variadic_key);
        }
        Ok(())
    }

    /// Computes the element type of an untyped variadic parameter after one more call.
    ///
    /// The collected tail is one array whose element type every call site shares, so the
    /// element is the join of every argument of every call: a call that mixes types, or two
    /// calls that disagree, give `mixed` (the first call's type used to stand for all of
    /// them, and a later call's string or float was read back as the first call's integer).
    /// The first call that supplies a tail replaces the placeholder instead of joining with
    /// it. A function a caller the checker cannot see can reach (`unseen_callers`) is `mixed`
    /// whatever the visible calls pass.
    pub(crate) fn variadic_element_after_call(
        existing: &PhpType,
        call_tail: &[PhpType],
        first_call: bool,
        unseen_callers: bool,
    ) -> PhpType {
        if unseen_callers {
            return PhpType::Mixed;
        }
        let mut joined = if first_call { PhpType::Never } else { existing.clone() };
        for ty in call_tail {
            joined = Self::join_variadic_element_types(&joined, ty);
        }
        if first_call && call_tail.is_empty() {
            return existing.clone();
        }
        Self::variadic_container_elem_ty(joined)
    }

    /// Joins two element types of one variadic tail: equal types stay, an element that never
    /// materializes (`Never`) defers to the other, and any other disagreement is `mixed`.
    fn join_variadic_element_types(a: &PhpType, b: &PhpType) -> PhpType {
        if a == b || matches!(b, PhpType::Never) {
            a.clone()
        } else if matches!(a, PhpType::Never) {
            b.clone()
        } else {
            PhpType::Mixed
        }
    }

    /// Infers concrete parameter types from actual argument types at a call site and
    /// returns them if they differ from the stored signature.
    ///
    /// This is the core specialization logic used by `respecialize_resolved_function_params_if_needed`.
    /// For each argument position with an inferred `Callable` type, it records the callable's
    /// signature against the parameter name for later use. For undeclared parameters with `Int`
    /// as a fallback type, it replaces the fallback with the actual argument type when the
    /// actual type is not itself `Int`, `Bool`, or `Void`.
    ///
    /// Returns `Some(param_types)` if any changes were made, `None` otherwise.
    fn respecialized_param_types_for_call(
        &mut self,
        name: &str,
        stored_sig: &FunctionSig,
        args: &[Expr],
        caller_env: &TypeEnv,
    ) -> Result<Option<Vec<(String, PhpType)>>, CompileError> {
        let regular_param_count = crate::types::call_args::regular_param_count(stored_sig);
        let mut param_types = stored_sig.params.clone();
        let mut changed = false;
        let mut seen_idx = 0usize;
        let mut variadic_tail_types: Vec<PhpType> = Vec::new();

        for arg in args {
            let supplied_reference = seen_idx < regular_param_count
                && stored_sig.ref_params.get(seen_idx).copied().unwrap_or(false)
                && !stored_sig
                    .defaults
                    .get(seen_idx)
                    .and_then(Option::as_ref)
                    .is_some();
            let actual_ty = match self.infer_type(arg, caller_env) {
                Ok(ty) => ty,
                Err(error)
                    if supplied_reference
                        && error.message.starts_with("Undefined variable: $") =>
                {
                    PhpType::Mixed
                }
                Err(error) => return Err(error),
            };
            // A spread can feed the variadic tail, and so can every argument past the regular
            // parameters: their types join into the tail's element below.
            if matches!(arg.kind, ExprKind::Spread(_)) || seen_idx >= regular_param_count {
                variadic_tail_types.push(actual_ty.clone());
            }
            if matches!(arg.kind, ExprKind::Spread(_)) {
                continue;
            }
            if seen_idx < regular_param_count && actual_ty == PhpType::Callable {
                if let Some((param_name, _)) = param_types.get(seen_idx) {
                    let key = (name.to_string(), param_name.clone());
                    changed |= match self.resolve_expr_callable_sig(arg, caller_env)? {
                        Some(sig) => self.record_callable_param_sig(key, sig),
                        // No known signature: the record must stop promising one.
                        None => self.poison_callable_param_sig(key),
                    };
                }
            }
            if seen_idx < regular_param_count && is_callable_array_type(&actual_ty) {
                if let Some((param_name, _)) = param_types.get(seen_idx) {
                    let key = (name.to_string(), param_name.clone());
                    changed |= match self.resolve_expr_callable_array_sig(arg, caller_env)? {
                        Some(sig) => self.record_callable_param_sig(key, sig),
                        None => self.poison_callable_param_sig(key),
                    };
                }
            }
            let undeclared_ref_param = seen_idx < regular_param_count
                && stored_sig.ref_params.get(seen_idx).copied().unwrap_or(false)
                && !stored_sig
                    .declared_params
                    .get(seen_idx)
                    .copied()
                    .unwrap_or(false);
            if undeclared_ref_param {
                if param_types[seen_idx].1 != PhpType::Mixed {
                    param_types[seen_idx].1 = PhpType::Mixed;
                    changed = true;
                }
                seen_idx += 1;
                continue;
            }
            // A written by-reference array type (`array<T> &`, `array<K, V> &`) is a storage
            // contract the caller's variable is converted to or refused against; it is never
            // sharpened or joined with what a call site passes.
            if seen_idx < regular_param_count
                && Self::is_written_reference_array_param(
                    &stored_sig.ref_params,
                    &stored_sig.param_type_exprs,
                    seen_idx,
                )
            {
                seen_idx += 1;
                continue;
            }
            // A DECLARED `array` hint is generic: it resolves to `Array(Mixed)` and is then
            // specialized to the first call site's concrete element type. That narrowing has to be
            // joined over ALL call sites, or a later `Array(Mixed)` argument is passed to a body
            // compiled for raw scalar slots and read back as a POINTER. The `declared_params` gate
            // below used to exclude it from the very widening machinery that exists to prevent
            // exactly this, because `array` is, technically, declared.
            //
            // `array` is the only PHP hint that resolves to an `Array`/`AssocArray` type, so a
            // declared parameter currently carrying one can only have come from a generic hint.
            let declared = stored_sig
                .declared_params
                .get(seen_idx)
                .copied()
                .unwrap_or(false);
            let generic_array_param = param_types
                .get(seen_idx)
                .is_some_and(|(_, ty)| {
                    matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. })
                });
            // A closure argument widens like any other. Skipping it kept a parameter first
            // called with an object (or a string callable) at that type, so the body read the
            // closure descriptor as an object or a function name.
            if seen_idx < regular_param_count
                && (!declared || generic_array_param)
                && !matches!(actual_ty, PhpType::Never)
                && (!matches!(actual_ty, PhpType::Void)
                    || crate::codegen::sentinels::null_repr_is_tagged())
            {
                let key = (name.to_string(), seen_idx);
                let seen = self.param_specialization_seen.contains(&key);
                if Self::is_generic_array_hint(&param_types[seen_idx].1)
                    && !seen
                    && is_specializable_array_argument(&actual_ty)
                {
                    // Discard the generic `array` hint exactly once, mirroring the `Int` fallback
                    // below: adopt the first call's concrete array type so an all-`array<int>`
                    // parameter is not immediately polluted back to `array<mixed>` by unioning with
                    // its own declaration. Exact PHP `array` arguments are a packed/hash union, not
                    // `Array(Mixed)`; adopting that union keeps by-reference `array` parameters
                    // array-typed instead of widening to `Mixed`. The seen set marks the discard,
                    // so every LATER call widens instead of re-adopting.
                    self.param_specialization_seen.insert(key);
                    let specialized = Self::specialize_generic_array_param_hint(
                        &param_types[seen_idx].1,
                        &actual_ty,
                    );
                    if param_types[seen_idx].1 != specialized {
                        param_types[seen_idx].1 = specialized;
                        changed = true;
                    }
                } else if param_types[seen_idx].1 == PhpType::Int && !seen {
                    // Discard the `Int` fallback exactly once: adopt the type of the
                    // first call so an all-`Str` (etc.) parameter is not polluted by
                    // unioning the fallback. The seen set marks the discard so a real
                    // later int call still widens instead of re-adopting.
                    self.param_specialization_seen.insert(key);
                    if param_types[seen_idx].1 != actual_ty {
                        param_types[seen_idx].1 = actual_ty.clone();
                        changed = true;
                    }
                } else {
                    // Widen to the union so heterogeneous call sites become `Mixed`
                    // rather than a single (wrong) type. A no-op for an already-`Mixed`
                    // or patched parameter (so e.g. `Generator::send`'s value stays
                    // `Mixed`).
                    let widened = Self::union_param_type(&param_types[seen_idx].1, &actual_ty);
                    if param_types[seen_idx].1 != widened {
                        param_types[seen_idx].1 = widened;
                        changed = true;
                    }
                }
            }
            seen_idx += 1;
        }

        let tail_needs_iterable = function_variadic_tail_needs_iterable(
            args,
            stored_sig,
            regular_param_count,
            caller_env,
            &self.reference_entry_locals,
            &self.active_external_ref_bindings,
        );
        // The element type of an untyped variadic is shared by every call site: it joins what
        // each call passes instead of keeping what the first call passed.
        let variadic_is_declared = stored_sig.declared_params.last().copied().unwrap_or(false);
        if stored_sig.variadic.is_some()
            && !variadic_param_is_by_ref(stored_sig)
            && !variadic_is_declared
            && !tail_needs_iterable
        {
            if let Some(variadic_index) = stored_sig.variadic.as_deref().and_then(|variadic_name| {
                param_types.iter().position(|(param_name, _)| param_name == variadic_name)
            }) {
                if let PhpType::Array(existing_elem) = param_types[variadic_index].1.clone() {
                    let key = (name.to_string(), regular_param_count);
                    let first_call = !self.param_specialization_seen.contains(&key);
                    let unseen_callers = self.callable_param_has_unseen_callers(name);
                    let updated = Self::variadic_element_after_call(
                        existing_elem.as_ref(),
                        &variadic_tail_types,
                        first_call,
                        unseen_callers,
                    );
                    if !variadic_tail_types.is_empty() {
                        self.param_specialization_seen.insert(key);
                    }
                    if updated != *existing_elem {
                        param_types[variadic_index].1 = PhpType::Array(Box::new(updated));
                        changed = true;
                    }
                }
            }
        }
        if !variadic_param_is_by_ref(stored_sig) && tail_needs_iterable {
            if let Some(variadic_name) = stored_sig.variadic.as_deref() {
                if let Some(variadic_index) = param_types
                    .iter()
                    .position(|(param_name, _)| param_name == variadic_name)
                {
                    if param_types[variadic_index].1 != PhpType::Iterable {
                        param_types[variadic_index].1 = PhpType::Iterable;
                        changed = true;
                    }
                }
            }
        }

        Ok(changed.then_some(param_types))
    }
}

/// Returns whether a call argument can specialize a generic `array` parameter.
///
/// Concrete packed and associative arrays are adopted as-is. Exact PHP `array` is a two-member
/// packed/hash union whose codegen representation is Mixed; treating that union as an array
/// shape lets `specialize_generic_array_param_hint` keep the array contract instead of
/// `union_param_type` widening it to Mixed.
fn is_specializable_array_argument(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. }) || ty.is_php_array()
}

/// Returns true when a call argument is an array whose elements are callable descriptors.
fn is_callable_array_type(ty: &PhpType) -> bool {
    match ty {
        PhpType::Array(elem_ty) => elem_ty.as_ref() == &PhpType::Callable,
        PhpType::AssocArray { value, .. } => value.as_ref() == &PhpType::Callable,
        _ => false,
    }
}

/// Returns whether a stored function signature has a by-reference variadic slot.
fn variadic_param_is_by_ref(sig: &FunctionSig) -> bool {
    let Some(variadic_name) = sig.variadic.as_ref() else {
        return false;
    };
    sig.params
        .iter()
        .position(|(name, _)| name == variadic_name)
        .and_then(|index| sig.ref_params.get(index))
        .copied()
        .unwrap_or(false)
}

/// Returns whether a function's variadic container must preserve string keys at runtime.
fn function_variadic_tail_needs_iterable(
    args: &[Expr],
    sig: &FunctionSig,
    regular_param_count: usize,
    env: &TypeEnv,
    reference_entry_locals: &HashSet<String>,
    external_ref_bindings: &HashSet<String>,
) -> bool {
    if sig.variadic.is_none() {
        return false;
    }
    if args.iter().any(|arg| {
        matches!(
            &arg.kind,
            ExprKind::Spread(inner)
                if function_spread_source_keeps_runtime_keys(
                    inner,
                    env,
                    reference_entry_locals,
                    external_ref_bindings,
                )
        )
    }) {
        return true;
    }
    args.iter().any(|arg| {
        matches!(
            &arg.kind,
            ExprKind::NamedArg { name, .. }
                if !sig
                    .params
                    .iter()
                    .take(regular_param_count)
                    .any(|(param_name, _)| param_name == name)
        )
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

/// Extracts parameter types from a generic `param_types` list, mapping them to the
/// parameter names declared in `decl`.
///
/// Positions are matched by index: positional parameters map directly, and if `decl`
/// has a variadic parameter, the final entry in `param_types` maps to it. Parameters
/// in `decl` that have no corresponding entry in `param_types` are omitted.
fn param_types_for_decl(
    decl: &FnDecl,
    param_types: &[(String, PhpType)],
) -> Vec<(String, PhpType)> {
    param_types
        .iter()
        .enumerate()
        .filter_map(|(idx, (_, ty))| {
            if let Some(name) = decl.params.get(idx) {
                Some((name.clone(), ty.clone()))
            } else if idx == decl.params.len() {
                decl.variadic
                    .as_ref()
                    .map(|name| (name.clone(), ty.clone()))
            } else {
                None
            }
        })
        .collect()
}
