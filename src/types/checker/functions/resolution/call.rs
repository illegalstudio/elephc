//! Purpose:
//! Resolves direct function calls, forward declarations, variants, externs, and builtin fallback.
//!
//! Called from:
//! - Expression inference whenever PHP source invokes a named function.
//!
//! Key details:
//! - Named and spread arguments are normalized before specialization and type validation.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType, TypeEnv};
use crate::fast_hash::{FastSet as HashSet};

use crate::types::checker::{Checker, FnDecl};

impl Checker {
    /// Whether this call's unpack lands on a by-reference parameter suffix of a user function
    /// (declared or already resolved): the rule lowering routes the call by
    /// (`crate::types::call_args::spread_reaches_by_ref_suffix`).
    fn spread_reaches_user_by_ref_suffix(&self, name: &str, args: &[Expr]) -> bool {
        if let Some(sig) = self.functions.get(name) {
            return crate::types::call_args::spread_reaches_by_ref_suffix(sig, args);
        }
        let Some(decl) = self.fn_decls.get(name) else {
            return false;
        };
        let Some((positional, limit)) = crate::types::call_args::spread_binding_window(
            args, |param| decl.params.iter().position(|declared| declared == param),
        ) else {
            return false;
        };
        crate::types::call_args::by_ref_suffix_start_of(
            |index| decl.ref_params.get(index).copied().unwrap_or(false),
            decl.params.len(),
            decl.variadic.as_ref().map(|_| decl.variadic_by_ref),
            positional,
        )
        .is_some_and(|start| start < limit)
    }

    /// Determines the element type for a variadic parameter's container.
    ///
    /// If the element type is `Iterable`, returns `Mixed` since iterables can
    /// hold heterogeneous values at runtime. Otherwise returns the element type unchanged.
    pub(super) fn variadic_container_elem_ty(elem_ty: PhpType) -> PhpType {
        if matches!(elem_ty, PhpType::Iterable) {
            PhpType::Mixed
        } else {
            elem_ty
        }
    }

    /// Reports whether `arg` unpacks an int-keyed hash local whose checked value type may not
    /// describe its storage.
    ///
    /// Lowering holds every value of a hash with an entry bound by reference boxed, while its
    /// checked value type is still the source's. A by-reference parameter or capture can hold
    /// values stored by code outside the body. An untyped variadic either fills first must
    /// collect `mixed` values.
    pub(super) fn spreads_reference_entry_hash(
        &self,
        arg: &Expr,
        env: &crate::types::TypeEnv,
    ) -> bool {
        let ExprKind::Spread(inner) = &arg.kind else {
            return false;
        };
        let ExprKind::Variable(name) = &inner.kind else {
            return false;
        };
        (self.reference_entry_locals.contains(name)
            || self.active_external_ref_bindings.contains(name))
            && matches!(
                env.get(name),
                Some(PhpType::AssocArray { key, .. }) if **key == PhpType::Int
            )
    }

    /// Returns true if any named argument in `args` does not correspond to a
    /// declared regular (non-variadic) parameter in `regular_params`.
    ///
    /// Used to decide whether a variadic parameter should receive type `Iterable`
    /// (when unknown named args may flow into it) or `Array<elem>` (when all
    /// named args are known).
    pub(super) fn has_unknown_named_variadic_arg(args: &[Expr], regular_params: &[String]) -> bool {
        args.iter().any(|arg| {
            matches!(
                &arg.kind,
                ExprKind::NamedArg { name, .. } if !regular_params.iter().any(|param| param == name)
            )
        })
    }

    /// Returns true when a spread argument that lands in the variadic tail can carry string keys.
    ///
    /// `collect(...$hash)` into `function collect(...$args)` binds each string key as a named
    /// extra, so the variadic slot must be able to hold a hash, exactly like the unknown named
    /// argument case of [`Self::has_unknown_named_variadic_arg`]. Only a source typed as a hash or
    /// as `iterable` is treated as keyed; a list-typed source stays a plain `array<T>` tail.
    pub(crate) fn variadic_tail_spread_keeps_keys(
        &mut self,
        args: &[Expr],
        regular_param_count: usize,
        env: &TypeEnv,
    ) -> bool {
        args.iter().enumerate().any(|(index, arg)| {
            index >= regular_param_count
                && matches!(
                    &arg.kind,
                    ExprKind::Spread(inner)
                        if matches!(
                            self.infer_type(inner, env).map(|ty| ty.codegen_repr()),
                            Ok(PhpType::AssocArray { .. } | PhpType::Iterable)
                        )
                )
        })
    }

    /// Resolves a function call by name, normalizes arguments (named, spread),
    /// validates arity and types, applies specialization if needed, and returns
    /// the function's return type.
    ///
    /// Handles three lookup paths:
    /// - Declared functions already in `self.functions`
    /// - Function variant groups (which may emit a provisional signature)
    /// - Forward declarations from `fn_decls` (where type hints are resolved here)
    ///
    /// Emits a deprecation warning if the function is deprecated.
    /// Re-specializes resolved function parameters when the call site demands it.
    /// Builds the diagnostic for a call that resolved to no declared function, builtin signature,
    /// variant group, or extern. When `name` is a procedural date/time alias (which the name
    /// resolver desugars only at its supported arities), reaching this point means the call's
    /// argument count was out of range, so report a precise arity error — matching
    /// `function_exists()`, which already recognizes these names — instead of the misleading
    /// "Undefined function". Non-alias names keep the plain "Undefined function" diagnostic.
    pub(in crate::types::checker) fn unresolved_function_call_error(&self, name: &str, span: crate::span::Span) -> CompileError {
        if let Some((min, max)) = crate::name_resolver::date_procedural_alias_arity(name) {
            let bare = name.rsplit('\\').next().unwrap_or(name);
            let message = if min == max {
                format!(
                    "{}() takes exactly {} argument{}",
                    bare,
                    min,
                    if min == 1 { "" } else { "s" }
                )
            } else if max == min + 1 {
                format!("{}() takes {} or {} arguments", bare, min, max)
            } else {
                format!("{}() takes {} to {} arguments", bare, min, max)
            };
            return CompileError::new(span, &message);
        }
        // Under `--strict-php`, a name that would resolve to an extension builtin
        // lands here as undefined. Name the disabled extension so users understand
        // why a working non-strict program stopped compiling.
        let bare = name.rsplit('\\').next().unwrap_or(name);
        let key = crate::names::php_symbol_key(bare);
        if crate::types::checker::builtins::strict_php_hidden_builtin(&key) {
            return CompileError::new(
                span,
                &format!(
                    "Undefined function: {} ({}() exists as an elephc extension; it is disabled by --strict-php)",
                    name, key
                ),
            );
        }
        CompileError::new(span, &format!("Undefined function: {}", name))
    }

    /// Accepts an unresolved direct function call until runtime, matching PHP lookup timing.
    ///
    /// The checker still validates argument expressions so nested source errors remain visible;
    /// EIR lowering later emits the PHP-compatible `Error` before evaluating those arguments.
    fn try_late_bound_undefined_call(
        &mut self,
        name: &str,
        args: &[Expr],
        caller_env: &TypeEnv,
    ) -> Result<Option<PhpType>, CompileError> {
        if !crate::types::checker::builtins::is_late_bound_undefined_function(name) {
            return Ok(None);
        }
        // A date/calendar alias called with the wrong number of arguments is a known function
        // the resolver declined to rewrite, not an undefined one: php reports the arity
        // (`gregoriantojd() expects exactly 3 arguments, 2 given`), never "undefined function".
        if crate::name_resolver::date_procedural_alias_arity(name).is_some() {
            return Ok(None);
        }
        // PHP resolves the function before evaluating its arguments. The lowering path therefore
        // emits the runtime Error without lowering argument expressions or their side effects.
        let _ = (args, caller_env);
        Ok(Some(PhpType::Mixed))
    }

    /// Checks a function call, including externs, declared functions, variants,
    /// builtins, call-argument normalization, and return-type inference.
    pub fn check_function_call(
        &mut self,
        name: &str,
        args: &[Expr],
        span: crate::span::Span,
        caller_env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        if !self.can_name_function(name) {
            return Err(self.unresolved_function_call_error(name, span));
        }
        if let Some(extern_name) = self.canonical_extern_function_name_folded(name) {
            return self.check_extern_function_call(&extern_name, args, span, caller_env);
        }
        let canonical_name = self
            .canonical_function_name_folded(name)
            .unwrap_or_else(|| name.to_string());
        let name = canonical_name.as_str();
        // A call site that actually PASSES something is what replaces an untyped parameter's
        // `Int` placeholder, so it is also what makes the pass-through return widening
        // unnecessary. Recorded here rather than inferred from `functions` membership: a
        // first-class callable reference (`h(...)`) resolves the signature without passing
        // anything (issue #576).
        //
        // An empty argument list is excluded for the same reason. `opt()` on
        // `function opt($b = null) { return $b; }` is a real call that teaches `$b` nothing, so
        // the parameter keeps the type its default implies and the return still needs widening
        // for the dynamic callers. This stays coarse for a call that fills SOME untyped
        // parameters and not others — it marks on any argument rather than per parameter.
        if !args.is_empty() {
            self.functions_called_directly.insert(canonical_name.clone());
        }

        // A generic declaration is a template and never has a signature of its own. Resolve
        // the call against the instantiation its arguments select, creating that instantiation
        // on first use; from there it is an ordinary monomorphic function and every existing
        // path below applies to it unchanged.
        if self
            .fn_decls
            .get(name)
            .is_some_and(|decl| !decl.type_params.is_empty())
        {
            let instantiated = self.instantiate_generic_call(name, args, span, caller_env)?;
            return self.check_function_call(&instantiated, args, span, caller_env);
        }

        // A PHPDoc function template keeps its plain declaration under the written name (php's
        // symbol); the annotated reading lives in a hidden twin. A direct call by name may use
        // the twin's instantiation: a free function cannot be overridden, so the call is
        // statically resolved. Every other way to reach the function (string callable,
        // reflection, `function_exists`) sees the plain declaration.
        let twin = format!("{}{}", name, crate::generics::DOC_TWIN_SUFFIX);
        if self
            .fn_decls
            .get(&twin)
            .is_some_and(|decl| !decl.type_params.is_empty())
        {
            let instantiated = self.instantiate_generic_call(&twin, args, span, caller_env)?;
            return self.check_function_call(&instantiated, args, span, caller_env);
        }

        // `identity<int>(41)` — the type arguments were WRITTEN, and the parser put them in the
        // name. Decoding them back out of the name is what keeps one spelling: the same string
        // the inferred path builds with `instantiated_name`, and the same one every diagnostic
        // prints. The request is recorded on every call, exactly as the inferred path does, so
        // the splice fixpoint and the reachability pruner both see it.
        if let Some((written_base, written)) = written_generic_call(name) {
            // `id<int>(…)` on a PHPDoc function template names the hidden twin (see above).
            let twin_base = format!("{}{}", written_base, crate::generics::DOC_TWIN_SUFFIX);
            let base = if self
                .fn_decls
                .get(&twin_base)
                .is_some_and(|decl| !decl.type_params.is_empty())
            {
                twin_base
            } else {
                written_base
            };
            if self
                .fn_decls
                .get(base.as_str())
                .is_some_and(|decl| !decl.type_params.is_empty())
            {
                let instantiated =
                    self.instantiate_written_generic_call(&base, &written, span)?;
                // Unlike the inferred path, the name that arrived here IS the instantiated one,
                // so resolving it again would re-enter this branch forever. Falling through
                // instead lands on the declaration this call just created, which is ordinary and
                // monomorphic. A differing spelling — the arguments normalized to something the
                // programmer did not write — is the only case with somewhere else to go.
                if instantiated != name {
                    return self.check_function_call(&instantiated, args, span, caller_env);
                }
            }
        }

        // `f(...$refs)` into by-reference parameters: php binds each one to its unpacked element.
        // Lowering sends this call through the descriptor invoker (as `call_user_func()` does),
        // which binds reference markers per parameter, so it is checked exactly like that call.
        if self.spread_reaches_user_by_ref_suffix(name, args) {
            for arg in args {
                self.infer_descriptor_call_arg_type(arg, caller_env)?;
            }
            let target = crate::parser::ast::CallableTarget::Function(
                crate::names::Name::unqualified(name),
            );
            // Resolved, not specialized from this call: specializing re-checks the call as a
            // plain one, which is the refusal this path replaces.
            let sig = self.resolve_first_class_callable_sig(&target, span, caller_env)?;
            let result = self.check_known_callable_call_allowing_by_ref_spread(
                &sig, args, span, caller_env, &format!("Function '{}'", name),
            )?;
            self.record_by_ref_unpack_outputs(&sig, args, span, caller_env);
            return Ok(result);
        }

        self.refresh_completed_inferred_callee(name);
        if self.failed_body_rewalk_is_due(name) {
            return self.rewalk_failed_function_body_at_call(name, args, span, caller_env);
        }

        if let Some(decl) = self.fn_decls.get(name) {
            if decl.internal_prelude {
                check_prelude_function_arity(name, args, decl.variadic.is_some(), span)?;
            }
        }

        if let Some(mut sig) = self.functions.get(name).cloned() {
            if let Some(reason) = sig.deprecation.as_deref() {
                let message = if reason.is_empty() {
                    format!("Call to deprecated function: {}()", name)
                } else {
                    format!("Call to deprecated function: {}() — {}", name, reason)
                };
                self.warnings
                    .push(crate::errors::CompileWarning::new(span, &message));
            }
            let mut effective_sig =
                Self::callable_sig_for_declared_params(&sig, &sig.declared_params);
            let strict_validation = self.prelude_strict_adapter_signature(Some(name), None, None, &effective_sig);
            let validation_sig = strict_validation.as_ref().unwrap_or(&effective_sig);
            // Before planning: the plan rewrites a literal unpack into spread-element
            // projections that the resolved binding loop leaves to runtime.
            self.require_strict_types_static_spread_bindings(
                validation_sig,
                args,
                span,
                caller_env,
                &format!("Function '{}'", name),
            )?;
            let plan = self.plan_named_call_args(
                validation_sig,
                args,
                span,
                &format!("Function '{}'", name),
                caller_env,
            )?;
            self.validate_callable_spread_elements(
                validation_sig,
                args,
                &plan,
                caller_env,
                &format!("Function '{}'", name),
            )?;
            let defaults = plan.default_argument_mask();
            let descriptor_projections = plan.descriptor_projection_mask();
            let normalized_args = plan.normalized_args();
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
            if self.respecialize_resolved_function_params_if_needed(
                name,
                &normalized_args,
                caller_env,
            )? {
                sig = self.functions.get(name).cloned().ok_or_else(|| {
                    CompileError::new(span, &format!("Undefined function: {}", name))
                })?;
                effective_sig =
                    Self::callable_sig_for_declared_params(&sig, &sig.declared_params);
            }
            let strict_validation = self.prelude_strict_adapter_signature(Some(name), None, None, &effective_sig);
            let validation_sig = strict_validation.as_ref().unwrap_or(&effective_sig);
            return self.check_normalized_resolved_function_call(
                name,
                &sig,
                validation_sig,
                &normalized_args,
                &defaults,
                &descriptor_projections,
                span,
                caller_env,
            );
        }

        if self.function_variant_groups.contains_key(name) {
            let ensure_error = self
                .ensure_function_variant_group_signature(name, span)
                .err();
            if let Some(error) = ensure_error.as_ref() {
                if !self.functions.contains_key(name) {
                    return Err(error.clone());
                }
            }
            let provisional_sig = self.functions.get(name).cloned();
            let result = self.check_function_call(name, args, span, caller_env);
            if let Some(error) = ensure_error {
                if provisional_sig == self.functions.get(name).cloned() {
                    return Err(error);
                }
            }
            return result;
        }

        if self.eval_barrier_active {
            self.require_valid_unresolved_call_argument_order(args, &format!("Function '{name}'"))?;
            for arg in args {
                self.infer_type(arg, caller_env)?;
            }
            return Ok(PhpType::Mixed);
        }

        let decl = match self.fn_decls.get(name).cloned() {
            Some(decl) => decl,
            None => {
                if let Some(mixed) = self.try_late_bound_undefined_call(name, args, caller_env)? {
                    return Ok(mixed);
                }
                return Err(self.unresolved_function_call_error(name, span));
            }
        };
        let normalization_sig = FunctionSig { decl_line: 0,
            params: decl
                .params
                .iter()
                .enumerate()
                .map(|(idx, param_name)| {
                    let ty = decl
                        .param_types
                        .get(idx)
                        .and_then(|type_ann| type_ann.as_ref())
                        .and_then(|type_ann| self.resolve_type_expr(type_ann, decl.span).ok())
                        .unwrap_or(PhpType::Int);
                    (param_name.clone(), ty)
                })
                .chain(
                    decl.variadic
                        .iter()
                        .cloned()
                        .map(|name| {
                            let elem_ty = if decl.variadic_by_ref {
                                PhpType::Mixed
                            } else {
                                PhpType::Int
                            };
                            (name, PhpType::Array(Box::new(elem_ty)))
                        }),
                )
                .collect(),
            param_type_exprs: decl
                .param_types
                .iter()
                .cloned()
                .chain(decl.variadic.iter().map(|_| decl.variadic_type.clone()))
                .collect(),
            param_attributes: decl.param_attributes.clone(),
            defaults: decl.defaults.clone(),
            return_type: PhpType::Int,
            declared_return: decl.return_type.is_some(),
            by_ref_return: false,
            ref_params: decl.ref_params.clone(),
            declared_params: decl
                .param_types
                .iter()
                .map(|type_ann| type_ann.is_some())
                .chain(decl.variadic.iter().map(|_| decl.variadic_type.is_some()))
                .collect(),
            variadic: decl.variadic.clone(),
            deprecation: None,
            is_generator: false,
        };
        let plan = self.plan_named_call_args(
            &normalization_sig,
            args,
            span,
            &format!("Function '{}'", name),
            caller_env,
        )?;
        self.validate_callable_spread_elements(
            &normalization_sig,
            args,
            &plan,
            caller_env,
            &format!("Function '{}'", name),
        )?;
        let defaults = plan.default_argument_mask();
        let descriptor_projections = plan.descriptor_projection_mask();
        let normalized_args = plan.normalized_args();
        let args = normalized_args.as_slice();
        let effective_arg_count = args
            .iter()
            .filter(|a| !matches!(a.kind, ExprKind::Spread(_)))
            .count();
        let has_spread = args.iter().any(|a| matches!(a.kind, ExprKind::Spread(_)));
        let required = decl.defaults.iter().filter(|d| d.is_none()).count();
        if decl.ref_params.iter().any(|is_ref| *is_ref) && has_spread {
            return Err(CompileError::new(
                span,
                &format!(
                    "Function '{}' cannot be invoked with spread arguments when it has pass-by-reference parameters",
                    name
                ),
            ));
        }
        if !has_spread {
            if decl.variadic.is_some() {
                if effective_arg_count < required {
                    return Err(CompileError::new(
                        span,
                        &format!(
                            "Function '{}' expects at least {} arguments, got {}",
                            name, required, effective_arg_count
                        ),
                    ));
                }
            } else if effective_arg_count < required || effective_arg_count > decl.params.len() {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "Function '{}' expects {} arguments, got {}",
                        name,
                        Self::format_fixed_or_range_arity(required, decl.params.len()),
                        effective_arg_count
                    ),
                ));
            }
        }

        // Spreads and named arguments decide which parameter a spread element binds, so a
        // possible callable literal anywhere in the planned arguments is recorded.
        let call_declares_callable = decl
            .param_types
            .iter()
            .flatten()
            .chain(decl.variadic_type.iter())
            .any(crate::parser::ast::TypeExpr::declares_callable);
        let mut param_types = Vec::new();
        let mut arg_idx = 0;
        for arg in args {
            if call_declares_callable {
                self.record_static_callable_literals(arg);
            }
            let ty = self.infer_type(arg, caller_env)?;
            if let ExprKind::Spread(_) = &arg.kind {
                for i in arg_idx..decl.params.len() {
                    // The hidden count slot is not a php parameter: no unpacked element binds
                    // to it, so no spread check applies; its storage type is still recorded.
                    if decl.params[i] == crate::func_args::HIDDEN_ARGC_PARAM {
                        param_types.push((decl.params[i].clone(), PhpType::Int));
                        continue;
                    }
                    if let Some(type_ann) = decl.param_types.get(i).and_then(|t| t.as_ref()) {
                        let declared_ty = self.resolve_declared_param_storage_hint(
                            type_ann,
                            decl.span,
                            &format!("Function '{}' parameter ${}", name, decl.params[i]),
                            decl.ref_params.get(i).copied().unwrap_or(false),
                        )?;
                        // The fileinfo prelude widens its ABI slot so its body can raise PHP's
                        // own TypeError. The CALL still binds against the declaration, which is
                        // what `declare(strict_types=1)` compares.
                        self.require_strict_types_param_binding(
                            &declared_ty,
                            &ty,
                            arg.span,
                            &format!("Function '{}' parameter ${}", name, decl.params[i]),
                        )?;
                        let declared_ty = if self
                            .fn_decls
                            .get(name)
                            .is_some_and(|decl| decl.internal_prelude)
                        {
                            crate::fileinfo_prelude::abi::widened_function_param(name, i)
                                .unwrap_or(declared_ty)
                        } else {
                            declared_ty
                        };
                        // `validate_callable_spread_elements` above has already established that
                        // this spread is eligible for runtime descriptor validation. Only that
                        // projected Mixed value may be unboxed into a declared Callable slot, and
                        // never into a by-reference binding whose lvalue identity cannot come from
                        // a descriptor projection.
                        let descriptor_projected_callable = matches!(arg.kind, ExprKind::Spread(_))
                            && !decl.ref_params.get(i).copied().unwrap_or(false)
                            && declared_ty.codegen_repr() == PhpType::Callable
                            && ty.codegen_repr() == PhpType::Mixed;
                        // A boxed unpack slot bound to a class-like or `array` parameter is
                        // checked at run time by EIR lowering (`boxed_slot_object_param`), which
                        // is also what a call checked after this signature is resolved relies on.
                        let runtime_checked_slot = !decl.ref_params.get(i).copied().unwrap_or(false)
                            && crate::types::object_boundary::runtime_param_boundary(&declared_ty, &ty)
                                .is_some();
                        if !descriptor_projected_callable && !runtime_checked_slot {
                            self.require_compatible_arg_type(
                                &declared_ty,
                                &ty,
                                arg.span,
                                &format!("Function '{}' parameter ${}", name, decl.params[i]),
                            )?;
                        }
                        // A spread element bound to a declared scalar is checked at run time
                        // from its value; record the spread so the call stays observable.
                        if matches!(declared_ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool) {
                            self.record_scalar_guard_arg_site(arg.span);
                        }
                        // Storage, once validated: see `Checker::callable_param_storage`.
                        let declared_ty =
                            Self::callable_param_storage(declared_ty, &decl.body, &decl.params[i]);
                        param_types.push((decl.params[i].clone(), declared_ty));
                    } else if matches!(ty, PhpType::Never) {
                        let param_ty = decl
                            .defaults
                            .get(i)
                            .and_then(|default| default.as_ref())
                            .map(|default| self.infer_type(default, caller_env))
                            .transpose()?
                            .unwrap_or(PhpType::Int);
                        param_types.push((decl.params[i].clone(), param_ty));
                    } else {
                        param_types.push((decl.params[i].clone(), ty.clone()));
                    }
                }
                arg_idx = decl.params.len();
            } else if arg_idx < decl.params.len() {
                let supplied_reference = decl.ref_params.get(arg_idx).copied().unwrap_or(false)
                    && !defaults.get(arg_idx).copied().unwrap_or(false);
                let can_widen_by_ref_local = self.by_ref_argument_can_widen_local_to_mixed(arg)
                    || self.boxed_reference_promotion_pending(arg, span);
                if supplied_reference
                    && descriptor_projections
                        .get(arg_idx)
                        .copied()
                        .unwrap_or(false)
                {
                    return Err(CompileError::new(
                        span,
                        &format!(
                            "Function '{}' cannot be invoked with spread arguments when it has pass-by-reference parameters",
                            name
                        ),
                    ));
                }
                if ty == PhpType::Callable {
                    let key = (name.to_string(), decl.params[arg_idx].clone());
                    match self.resolve_expr_callable_sig(arg, caller_env)? {
                        Some(sig) => {
                            self.record_callable_param_sig(key, arg.span, sig);
                        }
                        // A callback with no known signature must not leave another caller's
                        // record standing as if it described this one too.
                        None => {
                            self.poison_callable_param_sig(key);
                        }
                    }
                }
                if is_callable_array_type(&ty) {
                    let key = (name.to_string(), decl.params[arg_idx].clone());
                    match self.resolve_expr_callable_array_sig(arg, caller_env)? {
                        Some(sig) => {
                            self.record_callable_param_sig(key, arg.span, sig);
                        }
                        None => {
                            self.poison_callable_param_sig(key);
                        }
                    }
                }
                let param_name = decl
                    .params
                    .get(arg_idx)
                    .map(String::as_str)
                    .unwrap_or("arg");
                let declared_ty = decl
                    .param_types
                    .get(arg_idx)
                    .and_then(|annotation| annotation.as_ref())
                    .map(|annotation| {
                        self.resolve_declared_param_storage_hint(
                            annotation,
                            decl.span,
                            &format!("Function '{}' parameter ${}", name, param_name),
                            decl.ref_params.get(arg_idx).copied().unwrap_or(false),
                        )
                    })
                    .transpose()?;
                // The fileinfo prelude widens its ABI slot so its body can raise PHP's own
                // TypeError. The CALL still binds against the declaration, which is what
                // `declare(strict_types=1)` compares.
                if let Some(declared) = declared_ty.as_ref() {
                    self.require_strict_types_param_binding_deferred(
                        declared,
                        &ty,
                        arg,
                        &format!("Function '{}' parameter ${}", name, param_name),
                        arg_idx + 1,
                    )?;
                }
                let declared_ty = if self
                    .fn_decls
                    .get(name)
                    .is_some_and(|decl| decl.internal_prelude)
                {
                    declared_ty.map(|ty| {
                        crate::fileinfo_prelude::abi::widened_function_param(name, arg_idx)
                            .unwrap_or(ty)
                    })
                } else {
                    declared_ty
                };
                if supplied_reference {
                    // The callee holds a reference to this local from here on, and it can
                    // escape, so the local is never kill/retype eligible in this body.
                    self.record_reference_alias_root(arg);
                    // A by-reference parameter a named argument SKIPPED receives its own
                    // declared default, which is no caller expression at all: php binds it to a
                    // fresh variable (see `call_validation::is_injected_declared_default`).
                    let injected_default = decl
                        .defaults
                        .get(arg_idx)
                        .and_then(Option::as_ref)
                        .is_some_and(|default| default.span == arg.span && default == arg);
                    let lvalue = !injected_default && self.is_by_ref_argument_lvalue(arg, caller_env)?;
                    let property_place = match declared_ty.as_ref() {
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
                        // An undeclared by-reference parameter is PHP `mixed`: a property place
                        // must bind its live cell, which `property_ref_argument_supported`
                        // records (and widens) for an untyped slot.
                        None => {
                            (matches!(
                                arg.kind,
                                ExprKind::PropertyAccess { .. } | ExprKind::ArrayAccess { .. }
                            ) && self.property_ref_argument_supported(
                                arg,
                                &crate::types::PhpType::Mixed,
                                caller_env,
                            )?)
                                || self.by_ref_property_place(
                                    arg,
                                    &crate::types::PhpType::Mixed,
                                    caller_env,
                                )?
                        }
                    };
                    if !injected_default
                        && !property_place
                        && !lvalue
                        && !self.record_by_ref_call_result(arg)
                    {
                        let param_name = decl
                            .params
                            .get(arg_idx)
                            .map(String::as_str)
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
                if let Some(declared_ty) = declared_ty {
                    self.binding_position = arg_idx + 1;
                    self.forget_definite_param_mismatch(arg);
                    // A `string` handed to a function that declares a `callable` return may come
                    // back as that callable (`return $name;`), so a literal name there is a
                    // callable literal too: the runtime dispatch has to link its builtin, as PHP
                    // would call it.
                    if !supplied_reference
                        && declared_ty.codegen_repr() == PhpType::Str
                        && decl
                            .return_type
                            .as_ref()
                            .is_some_and(crate::types::checker::type_expr_declares_callable)
                    {
                        self.record_declared_callable_literal_name(arg, caller_env);
                    }
                    // A literal handed to a `mixed` parameter may be forwarded to a callable
                    // parameter, where PHP calls the function it names: the runtime dispatch has
                    // to link that builtin, so the literal is recorded as a callable name.
                    if !supplied_reference && declared_ty.codegen_repr() == PhpType::Mixed {
                        self.record_declared_callable_literal_name(arg, caller_env);
                    }
                    // A tracked two-slot callable array crosses a declared `callable` boundary
                    // as the descriptor EIR lowering materializes for this exact argument. The
                    // already-resolved call validator applies the same exception; the first call
                    // must not reject the underlying `Array(Mixed)` before it can publish the
                    // function signature and reach that shared validator.
                    let proven_callable_array = declared_ty.codegen_repr() == PhpType::Callable
                        && !supplied_reference
                        && !Self::types_compatible(&declared_ty, &ty)
                        && !self.type_accepts(&declared_ty, &ty)
                        && self
                            .callable_array_param_target(arg, caller_env)?
                            .is_some();
                    if supplied_reference {
                        let layout_contract = crate::types::is_written_reference_array_param(
                            &decl.ref_params,
                            &decl.param_types,
                            arg_idx,
                        );
                        self.require_boxed_by_ref_storage(
                            &declared_ty,
                            &ty,
                            arg,
                            caller_env,
                            can_widen_by_ref_local,
                            layout_contract,
                            &format!("Function '{}' parameter ${}", name, param_name),
                        )?;
                        self.record_boxed_reference_output(
                            arg,
                            &declared_ty,
                            &ty,
                            span,
                            caller_env,
                            layout_contract,
                        )?;
                    }
                    if !supplied_reference {
                        // A by-value list is rebuilt as the declared hash; refuse what cannot be.
                        self.require_packed_argument_hash_storage(
                            &declared_ty,
                            &ty,
                            arg.span,
                            &format!("Function '{}' parameter ${}", name, param_name),
                        )?;
                    }
                    if !proven_callable_array {
                        self.require_bound_param_arg_type(
                            &declared_ty,
                            &ty,
                            arg,
                            caller_env,
                            &format!("Function '{}' parameter ${}", name, param_name),
                            Some((name, decl.params[arg_idx].as_str())),
                            supplied_reference,
                            arg_idx + 1,
                        )?;
                    }
                    self.require_bound_param_arg_type(
                        &declared_ty,
                        &ty,
                        arg,
                        caller_env,
                        &format!("Function '{}' parameter ${}", name, param_name),
                        Some((name, decl.params[arg_idx].as_str())),
                        decl.ref_params.get(arg_idx).copied().unwrap_or(false),
                        arg_idx + 1,
                    )?;
                    // A written by-reference array type is a storage contract, not a hint.
                    let specialized_ty = if Self::is_written_reference_array_param(
                        &decl.ref_params,
                        &decl.param_types,
                        arg_idx,
                    ) {
                        declared_ty.clone()
                    } else {
                        Self::specialize_generic_array_param_hint(&declared_ty, &ty)
                    };
                    // Storage, once validated: a `callable` read as a value keeps the value
                    // (`Checker::callable_param_storage`), as the declaration pass decided.
                    let specialized_ty = Self::callable_param_storage(
                        specialized_ty,
                        &decl.body,
                        &decl.params[arg_idx],
                    );
                    param_types.push((decl.params[arg_idx].clone(), specialized_ty));
                    arg_idx += 1;
                    continue;
                }
                // An untyped by-reference parameter is semantically mixed. Its frame must use
                // that canonical cell shape across every call site instead of specializing to
                // the current payload and later misreading a managed associative entry.
                let storage_ty = if supplied_reference {
                    PhpType::Mixed
                } else {
                    ty.clone()
                };
                if supplied_reference {
                    let param_name = decl
                        .params
                        .get(arg_idx)
                        .map(String::as_str)
                        .unwrap_or("arg");
                    self.require_boxed_by_ref_storage(
                        &storage_ty,
                        &ty,
                        arg,
                        caller_env,
                        can_widen_by_ref_local,
                        false,
                        &format!("Function '{}' parameter ${}", name, param_name),
                    )?;
                    self.record_boxed_reference_output(
                        arg,
                        &storage_ty,
                        &ty,
                        span,
                        caller_env,
                        false,
                    )?;
                }
                param_types.push((decl.params[arg_idx].clone(), storage_ty));
                arg_idx += 1;
            } else {
                // A by-REFERENCE variadic (`&...$xs`) binds every collected argument by
                // reference, so each names a local that is aliased for the rest of the body.
                // `decl.params` excludes the variadic, which is why this cannot be handled by
                // the regular-parameter branch above.
                if decl.variadic_by_ref {
                    self.validate_by_ref_variadic_argument(
                        arg,
                        &ty,
                        caller_env,
                        span,
                        &format!("Function '{}'", name),
                        decl.variadic.as_deref().unwrap_or("args"),
                        false,
                    )?;
                }
                // Argument collected into the variadic parameter: bind its declared element
                // type (`int ...$xs`) against every passed argument using the same weak/strict
                // rules as a regular declared parameter.
                self.binding_position = 0;
                if let Some(declared) = &decl.variadic_type {
                    let vname = decl.variadic.as_deref().unwrap_or_default();
                    let elem_ty = self.resolve_declared_param_type_hint(
                        declared,
                        decl.span,
                        &format!("Function '{}' variadic parameter ${}", name, vname),
                    )?;
                    self.require_declared_callable_variadic_arg(
                        &elem_ty,
                        &ty,
                        arg,
                        caller_env,
                        &format!("Function '{}' variadic parameter ${}", name, vname),
                        decl.variadic_by_ref,
                    )?;
                    self.require_bound_param_arg_type(
                        &elem_ty,
                        &ty,
                        arg,
                        caller_env,
                        &format!("Function '{}' variadic parameter ${}", name, vname),
                        None,
                        decl.variadic_by_ref,
                        0,
                    )?;
                    if !decl.variadic_by_ref {
                        // A collected list is rebuilt as the element hash, or refused.
                        self.require_packed_argument_hash_storage(
                            &elem_ty,
                            &ty,
                            arg.span,
                            &format!("Function '{}' variadic parameter ${}", name, vname),
                        )?;
                    }
                }
                arg_idx += 1;
            }
        }

        for i in arg_idx..decl.params.len() {
            if let Some(default_expr) = &decl.defaults[i] {
                let deferred_scope_error =
                    crate::types::deferred_defaults::deferred_error_message(default_expr).is_some();
                if let Some(type_ann) = decl.param_types.get(i).and_then(|t| t.as_ref()) {
                    let by_ref = decl.ref_params.get(i).copied().unwrap_or(false);
                    let declared_ty = self.resolve_declared_param_storage_hint(
                        type_ann,
                        decl.span,
                        &format!("Function '{}' parameter ${}", name, decl.params[i]),
                        by_ref,
                    )?;
                    let default_ty = if deferred_scope_error {
                        declared_ty.clone()
                    } else {
                        self.infer_type(default_expr, caller_env)?
                    };
                    self.require_compatible_arg_type(
                        &declared_ty,
                        &default_ty,
                        default_expr.span,
                        &format!("Function '{}' parameter ${}", name, decl.params[i]),
                    )?;
                    param_types.push((decl.params[i].clone(), declared_ty));
                } else {
                    let ty = if deferred_scope_error {
                        PhpType::Mixed
                    } else {
                        self.infer_type(default_expr, caller_env)?
                    };
                    // An untyped by-reference parameter is semantically mixed (see the
                    // supplied-argument branch above): its OMITTED default must keep the same
                    // canonical cell shape, or a `&$q = null` parameter is specialized to
                    // `Void` and the caller's by-reference cell is built for a type that pushes
                    // no payload, corrupting the frame.
                    //
                    // A `null` default does not make a BY-VALUE parameter null-only either:
                    // PHP still accepts any value there, so it stays mixed. Typing it `Void`
                    // narrowed the body to a type no argument can satisfy and rejected
                    // `new C($m)` / `strlen($m)` after an `is_null($m)` guard.
                    let ty = if decl.ref_params.get(i).copied().unwrap_or(false)
                        || matches!(ty, PhpType::Void | PhpType::Never)
                    {
                        PhpType::Mixed
                    } else {
                        ty                    };
                    param_types.push((decl.params[i].clone(), ty));
                }
            }
        }

        if let Some(ref vp) = decl.variadic {
            if decl.variadic_by_ref {
                param_types.push((vp.clone(), PhpType::Array(Box::new(PhpType::Mixed))));
            } else if let Some(declared) = &decl.variadic_type {
                // A declared element type (`int ...$xs`) constrains every collected argument;
                // it takes precedence over inference so call validation enforces the hint.
                let elem_ty = self.resolve_declared_param_type_hint(
                    declared,
                    decl.span,
                    &format!("Variadic parameter ${}", vp),
                )?;
                param_types.push((vp.clone(), PhpType::Array(Box::new(elem_ty))));
            } else if Self::has_unknown_named_variadic_arg(args, &decl.params)
                || self.variadic_tail_spread_keeps_keys(args, decl.params.len(), caller_env)
            {
                param_types.push((vp.clone(), PhpType::Iterable));
            } else {
                let variadic_elem_ty = if args.len() > decl.params.len() {
                    // A real first element: record it, so a later call's respecialization joins
                    // with it instead of discarding it as the `int` fallback (`w(1); w("s")`
                    // handed the body "1"). A spread contributes its ELEMENTS' type.
                    self.param_specialization_seen
                        .insert((name.to_string(), decl.params.len()));
                    let first = &args[decl.params.len()];
                    if self.spreads_reference_entry_hash(first, caller_env) {
                        PhpType::Mixed
                    } else {
                        match &first.kind {
                            ExprKind::Spread(inner) => match self
                                .infer_type(inner, caller_env)
                                .unwrap_or(PhpType::Mixed)
                                .codegen_repr()
                            {
                                PhpType::Array(elem) => *elem,
                                PhpType::AssocArray { value, .. } => *value,
                                _ => PhpType::Mixed,
                            },
                            _ => self.infer_type(first, caller_env).unwrap_or(PhpType::Int),
                        }
                    }
                } else {
                    PhpType::Int
                };
                let variadic_elem_ty = Self::variadic_container_elem_ty(variadic_elem_ty);
                param_types.push((vp.clone(), PhpType::Array(Box::new(variadic_elem_ty))));
            }
        }

        self.resolve_function_signature(name, &decl, param_types)
    }
}

impl Checker {
    /// Walks the body of a failed untyped-parameter function again when a callback or a
    /// first-class callable reaches it, from the arguments that invocation passes, instead of
    /// reading the provisional signature its failed walk left.
    ///
    /// The driver marks such a function for `rewalk_failed_function_body_at_call`, which a
    /// direct call reaches through `check_function_call`. `array_map(f(...), $xs)`,
    /// `call_user_func('f', 1)` or `$h = f(...); $h(1)` read the signature instead, so the final
    /// pass never walked the body again and a real error went with the dropped initial one. An
    /// error this walk raises belongs to the calling statement of the final pass and is
    /// reported. A first-class callable call is not a direct call, so the walk leaves
    /// `functions_called_directly` (which decides the pass-through return widening) as it was.
    /// A callback builtin's opaque placeholder argument is no settled type, so arguments that
    /// hold one keep the provisional signature (`callback_args_have_opaque_placeholder`).
    pub(in crate::types::checker) fn rewalk_marked_callable_target(
        &mut self,
        name: &str,
        args: &[Expr],
        span: crate::span::Span,
        caller_env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let name = self
            .canonical_function_name_folded(name)
            .unwrap_or_else(|| name.to_string());
        if !self.failed_body_rewalk_is_due(name.as_str())
            || crate::types::checker::builtins::callback_args_have_opaque_placeholder(
                args, caller_env,
            )
        {
            return Ok(());
        }
        let called_directly = self.functions_called_directly.contains(name.as_str());
        let result = self.rewalk_failed_function_body_at_call(&name, args, span, caller_env);
        if !called_directly {
            self.functions_called_directly.remove(name.as_str());
        }
        result.map(|_| ())
    }

    /// Walks the failed body of a marked function again for `call_user_func_array` over a
    /// variable argument list, from the declaration's initial parameter types with every
    /// untyped by-value parameter bound to the list's value type, and returns the errors that
    /// still hold.
    ///
    /// A spread of the list cannot bind a by-reference parameter, and its binder types an
    /// untyped variadic tail `array<int>` beside a regular parameter, which refuses
    /// `$rest[0][0]` over a list of arrays; binding the parameters directly avoids both. The
    /// walk runs once the final pass has settled property and return types, so a stale error
    /// vanishes and a real one is reported for the calling statement. By-reference and
    /// declared parameters keep their initial types. Completed callees with an inferred return
    /// are refreshed as for any other re-walk (`refresh_completed_inferred_callee`).
    ///
    /// A variable list has no static length, so an untyped by-value parameter with a default
    /// holds its default for a short list and a list value for a longer one; neither binding
    /// alone checks the body soundly (`function f(&$r, $m = [1])` indexes `$m`, while
    /// `function f($n = 0, &$r)` over `[[1], 2]` indexes `$n`). Such a function is not
    /// re-walked here and keeps its mark, so a later call with concrete arguments walks it.
    pub(in crate::types::checker) fn rewalk_marked_function_from_initial_params(
        &mut self,
        name: &str,
        list_value_ty: &PhpType,
    ) -> Result<(), CompileError> {
        if !self.failed_body_rewalk_is_due(name) {
            return Ok(());
        }
        let Some(decl) = self.fn_decls.get(name).cloned() else {
            return Ok(());
        };
        let has_untyped_defaulted_by_value_param = (0..decl.params.len()).any(|idx| {
            decl.param_types.get(idx).is_some_and(Option::is_none)
                && !decl.ref_params.get(idx).copied().unwrap_or(false)
                && decl.defaults.get(idx).is_some_and(Option::is_some)
        });
        if has_untyped_defaulted_by_value_param {
            return Ok(());
        }
        self.rewalk_failed_body_at_next_call.remove(name);
        let param_types = self.list_value_param_types(name, &decl, list_value_ty)?;
        let outer_walk = self.refreshed_inferred_callees.is_none();
        if outer_walk {
            self.refreshed_inferred_callees = Some(HashSet::default());
        }
        let result = self.resolve_function_signature(name, &decl, param_types);
        if outer_walk {
            self.refreshed_inferred_callees = None;
        }
        result.map(|_| ())
    }

    /// Returns the declaration's initial parameter types with every untyped by-value
    /// parameter bound to `list_value_ty`, the value type of a variable argument list, and an
    /// untyped by-value variadic tail bound to an array of it. By-reference and declared
    /// parameters keep their initial types.
    pub(in crate::types::checker) fn list_value_param_types(
        &mut self,
        name: &str,
        decl: &FnDecl,
        list_value_ty: &PhpType,
    ) -> Result<Vec<(String, PhpType)>, CompileError> {
        let mut param_types = self.initial_function_param_types(name, decl)?;
        for (idx, (_, ty)) in param_types.iter_mut().enumerate().take(decl.params.len()) {
            let untyped = decl.param_types.get(idx).is_some_and(Option::is_none);
            let by_ref = decl.ref_params.get(idx).copied().unwrap_or(false);
            if untyped && !by_ref {
                *ty = list_value_ty.clone();
            }
        }
        if decl.variadic.is_some() && decl.variadic_type.is_none() && !decl.variadic_by_ref {
            if let Some((_, ty)) = param_types.get_mut(decl.params.len()) {
                *ty = PhpType::Array(Box::new(list_value_ty.clone()));
            }
        }
        Ok(param_types)
    }

    /// Reports whether a call reaching `name` now has to walk its failed body again
    /// (`rewalk_failed_function_body_at_call`) instead of reading its provisional signature.
    ///
    /// Under the eval barrier a call to a function without a signature returns `mixed` without
    /// walking the body, so a walk started there would consume the mark and check nothing; the
    /// mark stays for the next call outside the barrier (`function o() { eval(""); f(1); }`).
    fn failed_body_rewalk_is_due(&self, name: &str) -> bool {
        self.rewalk_failed_body_at_next_call.contains(name)
            && !self.eval_barrier_active
            && !self.resolving_functions.contains(name)
            && self.fn_decls.contains_key(name)
    }

    /// Returns the errors of `error` that the latest failed walk of a function body raised, so a
    /// callback check that discards its call's result still reports them.
    ///
    /// A string callback whose function has no signature yet is resolved through
    /// `check_function_call` from checker-only placeholder arguments, and its result was
    /// discarded whole. A body error then reached no statement, so the driver never walked the
    /// body again and `array_map('f', $xs)` compiled a body that `f(1)` refuses. Only errors
    /// recorded for a failed body come back; an argument refusal of the placeholders stays
    /// discarded as before. Every failed body is searched, not only the callback's own name: a
    /// generic template walks and records its instantiation (`id<int>`) instead.
    pub(in crate::types::checker) fn failed_callback_body_errors(
        &self,
        error: &CompileError,
    ) -> Option<CompileError> {
        let recorded: Vec<&CompileError> = self
            .failed_function_body_errors
            .iter()
            .filter(|(name, _)| !self.completed_function_signatures.contains(*name))
            .flat_map(|(_, errors)| errors)
            .collect();
        let body_errors: Vec<CompileError> = error
            .flatten()
            .into_iter()
            .filter(|error| {
                recorded.iter().any(|seen| {
                    seen.span == error.span
                        && seen.file == error.file
                        && seen.message == error.message
                })
            })
            .collect();
        (!body_errors.is_empty()).then(|| CompileError::from_many(body_errors))
    }

    /// Walks the body of a failed untyped-parameter function again from this call's settled
    /// argument types, as the first call did, instead of reusing its provisional signature.
    ///
    /// The driver marks the function (`recheck_failed_function_bodies`) when its failed walk
    /// raised an initial top-level error the final pass may drop as stale. The provisional
    /// signature is set aside so the call resolves through the first-call path, which binds
    /// every untyped parameter to its argument type; a clean walk publishes the full
    /// signature, and a failed one leaves its own provisional signature and returns the body
    /// errors to the calling statement. The previous signature, and the mark, come back only
    /// when the walk published none.
    fn rewalk_failed_function_body_at_call(
        &mut self,
        name: &str,
        args: &[Expr],
        span: crate::span::Span,
        caller_env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        self.rewalk_failed_body_at_next_call.remove(name);
        let provisional = self.remove_function_signature(name);
        let outer_walk = self.refreshed_inferred_callees.is_none();
        if outer_walk {
            self.refreshed_inferred_callees = Some(HashSet::default());
        }
        let result = self.check_function_call(name, args, span, caller_env);
        if outer_walk {
            self.refreshed_inferred_callees = None;
        }
        if !self.functions.contains_key(name) {
            // The call failed before walking the body (an arity refusal), so the next call
            // still has to walk it.
            self.rewalk_failed_body_at_next_call.insert(name.to_string());
            if let Some(sig) = provisional {
                self.publish_function_signature(name.to_string(), sig);
            }
        }
        result
    }

    /// Walks a completed callee with an inferred return once more, from its stored parameter
    /// types, when a failed body is being walked again, so the caller reads a return type built
    /// from the settled property types.
    ///
    /// `function b(int $n) { return C::$v; }` completes with a `void` return when the first
    /// pass reaches it before `C::$v = [9]`, and a caller indexing `b($n)[0]` would fail again
    /// on that stale return although the final pass drops its error. A clean walk keeps the
    /// refreshed signature; a failed one restores the previous signature and completion, so a
    /// function that already checked is never failed by a later assignment. Each callee is
    /// refreshed once per re-walk, and outside one this does nothing.
    fn refresh_completed_inferred_callee(&mut self, name: &str) {
        let Some(refreshed) = self.refreshed_inferred_callees.as_ref() else {
            return;
        };
        if refreshed.contains(name)
            || !self.completed_function_signatures.contains(name)
            || self.resolving_functions.contains(name)
        {
            return;
        }
        let (Some(decl), Some(sig)) =
            (self.fn_decls.get(name).cloned(), self.functions.get(name).cloned())
        else {
            return;
        };
        if sig.declared_return {
            return;
        }
        if let Some(refreshed) = self.refreshed_inferred_callees.as_mut() {
            refreshed.insert(name.to_string());
        }
        if self.resolve_function_signature(name, &decl, sig.params.clone()).is_err() {
            self.failed_function_body_errors.remove(name);
            self.publish_function_signature(name.to_string(), sig);
            self.completed_function_signatures.insert(name.to_string());
        }
    }
}

/// Splits a call name that carries WRITTEN type arguments into its template and its arguments.
///
/// `identity<int>` is what the parser produces for `identity<int>(41)`, and it is the same
/// spelling `generics::instantiated_name` produces for the inferred form — so decoding it with
/// the language's own type grammar (`generics::instantiated_type`) is exact, including for
/// nested arguments like `wrap<Box<int>>`.
///
/// Returns `None` for an ordinary name, which costs one `contains` on the common path.
fn written_generic_call(name: &str) -> Option<(String, Vec<crate::parser::ast::TypeExpr>)> {
    if !name.contains('<') {
        return None;
    }
    match crate::generics::instantiated_type(name)? {
        crate::parser::ast::TypeExpr::GenericClass { name, args } => {
            Some((name.as_str().to_string(), args))
        }
        _ => None,
    }
}

/// Returns true when a call argument is an array whose elements are callable descriptors.
fn is_callable_array_type(ty: &PhpType) -> bool {
    match ty {
        PhpType::Array(elem_ty) => elem_ty.as_ref() == &PhpType::Callable,
        PhpType::AssocArray { value, .. } => value.as_ref() == &PhpType::Callable,
        _ => false,
    }
}

/// Returns the statically known positional argument count.
///
/// Returns `None` when a spread's length is not knowable at compile time. String-keyed
/// arrays map to named arguments and are left to the call planner.
fn static_positional_arg_count(args: &[crate::parser::ast::Expr]) -> Option<usize> {
    if args.iter().any(|arg| matches!(arg.kind, crate::parser::ast::ExprKind::NamedArg { .. })) {
        return None;
    }
    if !args.iter().any(|arg| matches!(arg.kind, crate::parser::ast::ExprKind::Spread(_))) {
        return Some(args.len());
    }
    // Reuse the shared literal-array/nested-unpack rules instead of maintaining a second copy
    // in the checker. The helper declines dynamic spreads and nested unpacks.
    crate::types::call_args::expand_planned_positional_spreads(args).map(|expanded| expanded.len())
}

/// Enforces the PHP-internal maximum arity for a compiler-injected prelude function.
///
/// PHP user functions tolerate surplus positional arguments, but the internal functions a
/// prelude models (`token_get_all`, `token_name`, …) do not. The neutral contract owns the
/// boundary, so this uses the same minimum/maximum fields as the registry-backed builtins.
fn check_prelude_function_arity(
    name: &str,
    args: &[crate::parser::ast::Expr],
    declared_variadic: bool,
    span: crate::span::Span,
) -> Result<(), CompileError> {
    let Some(contract) = elephc_builtin_contract::lookup(name) else {
        return Ok(());
    };
    if contract.kind != elephc_builtin_contract::BuiltinKind::PreludeProvided {
        return Ok(());
    }
    // A named argument needs the call planner, and a dynamic spread length is only known
    // at run time. A statically sized array spread is different: its positional count is
    // final here, and PHP internals reject surplus elements before the call runs.
    if args.iter().any(|arg| matches!(
        arg.kind,
        crate::parser::ast::ExprKind::NamedArg { .. }
    )) {
        return Ok(());
    }
    let Some(arg_count) = static_positional_arg_count(args) else {
        return Ok(());
    };
    let required = contract.min_args.unwrap_or_else(|| {
        contract.params.iter().take_while(|param| param.default.is_none()).count()
    });
    let maximum = contract.max_args.or_else(|| {
        (contract.variadic.is_none()).then_some(contract.params.len())
    });
    // Too-few arguments already have a canonical message on the ordinary user-function path;
    // this check exists only because PHP internals reject surplus arguments that a user
    // function would accept.
    // A variadic prelude declaration deliberately accepts extra positional arguments so its
    // body can raise PHP's exact runtime ArgumentCountError.
    let Some(maximum) = maximum.filter(|_| !declared_variadic) else {
        return Ok(());
    };
    if arg_count <= maximum {
        return Ok(());
    }
    let expected = if required == maximum {
        format!("{maximum}")
    } else {
        format!("{required} to {maximum}")
    };
    Err(CompileError::new(
        span,
        &format!("Function '{}' expects {} arguments, got {}", name, expected, arg_count),
    ))
}
