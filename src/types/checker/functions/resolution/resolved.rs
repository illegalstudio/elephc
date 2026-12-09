//! Purpose:
//! Validates normalized calls against resolved function signatures.
//!
//! Called from:
//! - `Checker::check_function_call()` and function-variant resolution.
//!
//! Key details:
//! - Arity, by-reference lvalues, regular parameters, and variadic tails share one validation path.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType, TypeEnv};

use crate::types::checker::Checker;

impl Checker {
    /// Checks a function call where arguments are already normalized (named,
    /// spread, and order resolved) against a function already present in
    /// `self.functions`.
    ///
    /// Used by variant-group resolution and other paths that have a pre-resolved
    /// signature and do not need re-specialization or deprecation warnings.
    /// `default_args` preserves the planner's distinction between declaration defaults
    /// and explicit caller arguments, which alone require a by-reference lvalue.
    /// `descriptor_projections` preserves which normalized values came from spread slots.
    pub(crate) fn check_function_call_pre_normalized(
        &mut self,
        name: &str,
        normalized_args: &[Expr],
        default_args: &[bool],
        descriptor_projections: &[bool],
        span: crate::span::Span,
        caller_env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let sig = self
            .functions
            .get(name)
            .cloned()
            .ok_or_else(|| self.unresolved_function_call_error(name, span))?;
        let effective_sig = Self::callable_sig_for_declared_params(&sig, &sig.declared_params);
        self.check_normalized_resolved_function_call(
            name,
            &sig,
            &effective_sig,
            normalized_args,
            default_args,
            descriptor_projections,
            span,
            caller_env,
        )
    }

    /// Validates a resolved, normalized function call against its effective
    /// signature: arity constraints, by-ref argument validation, and type
    /// compatibility for each argument position (regular and variadic).
    /// Default-backed slots bind temporary cells instead of aliasing caller storage.
    ///
    /// Does **not** re-specialize or check deprecation — those are handled by
    /// the caller before dispatching here. Returns the signature's return type
    /// on success.
    pub(super) fn check_normalized_resolved_function_call(
        &mut self,
        name: &str,
        sig: &FunctionSig,
        effective_sig: &FunctionSig,
        args: &[Expr],
        default_args: &[bool],
        descriptor_projections: &[bool],
        span: crate::span::Span,
        caller_env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let record_events_at_entry = self.callable_param_record_events;
        let effective_arg_count = args
            .iter()
            .filter(|a| !matches!(a.kind, ExprKind::Spread(_)))
            .count();
        let has_spread = args.iter().any(|a| matches!(a.kind, ExprKind::Spread(_)));
        let required = effective_sig.defaults.iter().filter(|d| d.is_none()).count();
        if effective_sig.ref_params.iter().any(|is_ref| *is_ref) && has_spread {
            return Err(CompileError::new(
                span,
                &format!(
                    "Function '{}' cannot be invoked with spread arguments when it has pass-by-reference parameters",
                    name
                ),
            ));
        }
        // A php-internal function the prelude supplies refuses a surplus argument
        // (`xml_parse($p, $d, true, 4)` is an `ArgumentCountError`) even when the backtrace pass
        // gave its declaration the hidden surplus collector: that collector is an ABI detail of
        // frame capture, not a variadic php declares, so the call is counted against the
        // PHP-visible signature.
        // The count-only hidden argc (a signature with optional parameters and no variadic) is the
        // same kind of ABI detail: it must neither widen the accepted range nor show in the message.
        let internal_surplus_refused = (crate::func_args::sig_collects_surplus_args(effective_sig)
            || crate::func_args::sig_carries_count_only_argc(effective_sig))
            && self.callee_is_php_internal(name);
        let visible_sig;
        let (required, effective_sig_params_len) = if internal_surplus_refused {
            visible_sig = crate::func_args::php_visible_signature(effective_sig);
            (
                visible_sig.defaults.iter().filter(|d| d.is_none()).count(),
                visible_sig.params.len(),
            )
        } else {
            (required, effective_sig.params.len())
        };
        if !has_spread {
            if effective_sig.variadic.is_some() && !internal_surplus_refused {
                if effective_arg_count < required {
                    return Err(CompileError::new(
                        span,
                        &format!(
                            "Function '{}' expects at least {} arguments, got {}",
                            name, required, effective_arg_count
                        ),
                    ));
                }
            } else if effective_arg_count < required
                || effective_arg_count > effective_sig_params_len
            {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "Function '{}' expects {} arguments, got {}",
                        name,
                        Self::format_fixed_or_range_arity(
                            required,
                            // The count-only hidden argc is an ABI detail, not a php parameter.
                            effective_sig_params_len
                                - usize::from(
                                    !internal_surplus_refused
                                        && crate::func_args::sig_carries_count_only_argc(effective_sig),
                                ),
                        ),
                        effective_arg_count
                    ),
                ));
            }
        }
        let regular_param_count = crate::types::call_args::regular_param_count(effective_sig);
        let variadic_index = crate::types::signatures::variadic_param_index(effective_sig);
        let variadic_elem_ty = self.variadic_argument_element_type(
            effective_sig,
            span,
            &format!("Function '{}'", name),
        )?;
        if descriptor_projections
            .iter()
            .enumerate()
            .any(|(index, projected)| {
                *projected
                    && effective_sig
                        .ref_params
                        .get(index)
                        .copied()
                        .unwrap_or(false)
            })
        {
            return Err(CompileError::new(
                span,
                &format!(
                    "Function '{}' cannot be invoked with spread arguments when it has pass-by-reference parameters",
                    name
                ),
            ));
        }
        // Spreads and named arguments decide which parameter a spread element binds, so a
        // possible callable literal anywhere in the planned arguments is recorded.
        let call_declares_callable = Self::call_declares_callable(
            &Self::declared_spread_targets(effective_sig, 0, regular_param_count),
            variadic_elem_ty.as_ref(),
        );
        let mut param_idx = 0usize;
        for arg in args {
            if call_declares_callable {
                self.record_static_callable_literals(arg);
            }
            let supplied_reference_for_inference = param_idx < regular_param_count
                && effective_sig.ref_params.get(param_idx).copied().unwrap_or(false)
                && !default_args.get(param_idx).copied().unwrap_or(false);
            // PHP creates an undefined variable when it is passed to a by-reference parameter.
            // The reference writes a fresh value, so there is no undefined read to diagnose.
            let actual_ty = match self.infer_type(arg, caller_env) {
                Ok(ty) => ty,
                Err(error)
                    if supplied_reference_for_inference
                        && error.message.starts_with("Undefined variable: $") =>
                {
                    PhpType::Mixed
                }
                Err(error) => return Err(error),
            };
            let can_widen_by_ref_local = self.by_ref_argument_can_widen_local_to_mixed(arg)
                || self.boxed_reference_promotion_pending(arg, span);
            if matches!(arg.kind, ExprKind::Spread(_)) {
                self.record_spread_scalar_guard_arg_site(
                    effective_sig, param_idx, regular_param_count, arg.span,
                );
                continue;
            }
            if param_idx < regular_param_count {
                let supplied_reference = effective_sig.ref_params.get(param_idx).copied().unwrap_or(false)
                    && !default_args.get(param_idx).copied().unwrap_or(false);
                let descriptor_projected = descriptor_projections
                    .get(param_idx)
                    .copied()
                    .unwrap_or(false);
                if supplied_reference && descriptor_projected {
                    return Err(CompileError::new(
                        span,
                        &format!(
                            "Function '{}' cannot be invoked with spread arguments when it has pass-by-reference parameters",
                            name
                        ),
                    ));
                }
                if supplied_reference {
                    // The callee holds a reference to this local from here on, and it can
                    // escape, so the local is never kill/retype eligible in this body.
                    self.record_reference_alias_root(arg);
                    // A by-reference parameter a named argument SKIPPED receives its own
                    // declared default, which is no caller expression at all: php binds it to a
                    // fresh variable. `f(1, c: 2)` over `function f($a, &$b = null, $c = 1)`
                    // refused to compile.
                    let injected_default = super::super::call_validation::is_injected_declared_default(
                        &effective_sig,
                        param_idx,
                        arg,
                    );
                    let lvalue = !injected_default && self.is_by_ref_argument_lvalue(arg, caller_env)?;
                    let expected_ty = if effective_sig
                        .declared_params
                        .get(param_idx)
                        .copied()
                        .unwrap_or(false)
                    {
                        effective_sig.params.get(param_idx).map(|(_, ty)| ty)
                    } else {
                        // An inferred parameter type is not a PHP declaration; an undeclared
                        // by-reference parameter is `mixed` and must bind a live property cell.
                        Some(&crate::types::PhpType::Mixed)
                    };
                    let property_place = match expected_ty {
                        Some(expected_ty) => {
                            (matches!(
                                arg.kind,
                                ExprKind::PropertyAccess { .. } | ExprKind::ArrayAccess { .. }
                            ) && self.property_ref_argument_supported(
                                arg,
                                expected_ty,
                                caller_env,
                            )?)
                                || self.by_ref_property_place(arg, expected_ty, caller_env)?
                        }
                        None => false,
                    };
                    if !injected_default
                        && !property_place
                        && !lvalue
                        && !self.record_by_ref_call_result(arg)
                    {
                        let param_name = effective_sig
                            .params
                            .get(param_idx)
                            .map(|(name, _)| name.as_str())
                            .unwrap_or("arg");
                        return Err(CompileError::new(
                            arg.span,
                            &format!(
                                "Function '{}' parameter ${} must be passed a variable",
                                name, param_name
                            ),
                        ));
                    }
                }
                if let Some((param_name, expected_ty)) = effective_sig.params.get(param_idx) {
                    self.binding_position = param_idx + 1;
                    self.forget_definite_param_mismatch(arg);
                    // A literal name handed to a `string` parameter of a callable-returning
                    // function, or to a `mixed` one that may forward it to a `callable`
                    // parameter, is a callable name php calls: the runtime dispatch has to link
                    // its builtin. The first call of a function records it in `check_function_call`;
                    // every later call reaches this resolved path.
                    if !supplied_reference
                        && matches!(arg.kind, ExprKind::StringLiteral(_))
                        && (expected_ty.codegen_repr() == PhpType::Mixed
                            || (expected_ty.codegen_repr() == PhpType::Str
                                && (sig.return_type.is_callable_like()
                                    || sig.return_type.declares_callable())))
                    {
                        self.record_declared_callable_literal_name(arg, caller_env);
                    }
                    let runtime_unboxed_callable = expected_ty.codegen_repr() == PhpType::Callable
                        && actual_ty.codegen_repr() == PhpType::Mixed
                        && descriptor_projected
                        && !supplied_reference;
                    let proven_callable_array = expected_ty.codegen_repr() == PhpType::Callable
                        && !supplied_reference
                        && !Self::types_compatible(expected_ty, &actual_ty)
                        && !self.type_accepts(expected_ty, &actual_ty)
                        && self
                            .callable_array_param_target(arg, caller_env)?
                            .is_some();
                    let tracks_boxed_reference_output = supplied_reference
                        && (effective_sig
                            .declared_params
                            .get(param_idx)
                            .copied()
                            .unwrap_or(false)
                            || matches!(expected_ty, PhpType::Mixed));
                    if tracks_boxed_reference_output {
                        let layout_contract = crate::types::is_written_reference_array_param(
                            &effective_sig.ref_params,
                            &effective_sig.param_type_exprs,
                            param_idx,
                        );
                        self.require_boxed_by_ref_storage(
                            expected_ty,
                            &actual_ty,
                            arg,
                            caller_env,
                            can_widen_by_ref_local,
                            layout_contract,
                            &format!("Function '{}' parameter ${}", name, param_name),
                        )?;
                        self.record_boxed_reference_output(
                            arg,
                            expected_ty,
                            &actual_ty,
                            span,
                            caller_env,
                            layout_contract,
                        )?;
                    }
                    // PHP's parameter binding only applies to a *declared* parameter type.
                    // An inferred parameter's "expected" type is just what earlier call sites
                    // produced, so coercing against it would invent a conversion PHP does not
                    // perform.
                    if !runtime_unboxed_callable
                        && !proven_callable_array
                        && effective_sig
                        .declared_params
                        .get(param_idx)
                        .copied()
                        .unwrap_or(false)
                    {
                        if !supplied_reference {
                            // A by-value list is rebuilt as the declared hash; refuse what
                            // cannot be.
                            self.require_packed_argument_hash_storage(
                                expected_ty,
                                &actual_ty,
                                arg.span,
                                &format!("Function '{}' parameter ${}", name, param_name),
                            )?;
                        }
                        self.require_bound_param_arg_type(
                            expected_ty,
                            &actual_ty,
                            arg,
                            caller_env,
                            &format!("Function '{}' parameter ${}", name, param_name),
                            Some((name, param_name.as_str())),
                            supplied_reference,
                            param_idx + 1,
                        )?;
                    } else if !runtime_unboxed_callable && !proven_callable_array {
                        self.require_compatible_arg_type(
                            expected_ty,
                            &actual_ty,
                            arg.span,
                            &format!("Function '{}' parameter ${}", name, param_name),
                        )?;
                    }
                }
            } else {
                // An argument collected by a by-REFERENCE variadic (`&...$xs`) is bound by
                // reference exactly like a regular by-ref parameter's. Its flag sits at
                // `regular_param_count` in `ref_params` (the signature's last slot).
                if variadic_index
                    .and_then(|index| effective_sig.ref_params.get(index))
                    .copied()
                    .unwrap_or(false)
                {
                    self.validate_by_ref_variadic_argument(
                        arg,
                        &actual_ty,
                        caller_env,
                        span,
                        &format!("Function '{}'", name),
                        effective_sig.variadic.as_deref().unwrap_or("args"),
                        false,
                    )?;
                }
                self.binding_position = 0;
                if let (Some(vname), Some(expected_ty)) =
                    (effective_sig.variadic.as_ref(), variadic_elem_ty.as_ref())
                {
                    // Same split as a regular parameter: PHP's binding coercion applies only to a
                    // DECLARED variadic type hint, so an inferred one keeps the plain
                    // compatibility check. The collector's own slot is the one
                    // `variadic_param_index` names.
                    if variadic_index
                        .and_then(|index| effective_sig.declared_params.get(index))
                        .copied()
                        .unwrap_or(false)
                    {
                        // A mismatch php throws when the call runs is recorded; no later
                        // compile-time check may refuse the same argument.
                        let deferred = self.require_strict_types_param_binding_deferred(
                            expected_ty,
                            &actual_ty,
                            arg,
                            &format!("Function '{}' variadic parameter ${}", name, vname),
                            param_idx + 1,
                        )?;
                        if !deferred {
                        self.require_declared_callable_variadic_arg(
                            expected_ty,
                            &actual_ty,
                            arg,
                            caller_env,
                            &format!("Function '{}' variadic parameter ${}", name, vname),
                            variadic_index
                                .and_then(|index| effective_sig.ref_params.get(index))
                                .copied()
                                .unwrap_or(false),
                        )?;
                        self.require_bound_param_arg_type(
                            expected_ty,
                            &actual_ty,
                            arg,
                            caller_env,
                            &format!("Function '{}' variadic parameter ${}", name, vname),
                            None,
                            variadic_index
                                .and_then(|index| effective_sig.ref_params.get(index))
                                .copied()
                                .unwrap_or(false),
                            0,
                        )?;
                        }
                    } else {
                        self.require_declared_callable_variadic_arg(
                            expected_ty,
                            &actual_ty,
                            arg,
                            caller_env,
                            &format!("Function '{}' variadic parameter ${}", name, vname),
                            variadic_index
                                .and_then(|index| effective_sig.ref_params.get(index))
                                .copied()
                                .unwrap_or(false),
                        )?;
                        self.require_compatible_arg_type(
                            expected_ty,
                            &actual_ty,
                            arg.span,
                            &format!("Function '{}' variadic parameter ${}", name, vname),
                        )?;
                    }
                    let declared = variadic_index
                        .and_then(|index| effective_sig.declared_params.get(index))
                        .copied()
                        .unwrap_or(false);
                    let by_reference = variadic_index
                        .and_then(|index| effective_sig.ref_params.get(index))
                        .copied()
                        .unwrap_or(false);
                    if declared && !by_reference {
                        // A collected list is rebuilt as the element hash, or refused.
                        self.require_packed_argument_hash_storage(
                            expected_ty,
                            &actual_ty,
                            arg.span,
                            &format!("Function '{}' variadic parameter ${}", name, vname),
                        )?;
                    }
                }
            }
            param_idx += 1;
        }
        // Binding an argument can change a callable parameter's merged record, which walks the
        // callee again; the result type is then the one that walk inferred, not the one the
        // signature read at entry carried.
        if self.callable_param_record_events != record_events_at_entry {
            if let Some(fresh) = self.functions.get(name) {
                return Ok(fresh.return_type.clone());
            }
        }
        Ok(sig.return_type.clone())
    }
}
