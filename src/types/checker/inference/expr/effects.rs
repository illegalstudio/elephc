//! Purpose:
//! Infers expression effects forms for the checker.
//! Handles type facts and diagnostics for expression shapes that need more than scalar/operator inference.
//!
//! Called from:
//! - `crate::types::checker::inference::expr`
//!
//! Key details:
//! - Expression inference shares environments with statement checking, so variable and effect updates must stay synchronized.
//! - Call surfaces that own runtime iteration visit spread-source effects without imposing the
//!   ordinary direct-call array-only constraint before their authoritative checker runs.

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{BinOp, CallableTarget, Expr, ExprKind, StaticReceiver};
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::super::builtins::out_params;
use super::super::super::null_probe;
use super::super::super::Checker;
use super::buffer_merges::buffer_merge_result_type;
use super::merge_match_arm_result_type;
use super::null_coalesce::{
    coalesce_default_type, null_coalesce_buffer_merge_type, null_coalesce_result_type,
    operand_is_never_null,
};

/// Returns what a local holds after `++`/`--`, or `None` when the update cannot retype it.
///
/// An `int` becomes `int|float`, because PHP promotes at the boundary — `PHP_INT_MAX++` is
/// `float(9.223372036854776E+18)` in php-src and in elephc — and NOT `mixed`, which is what this
/// used to say. The difference is not cosmetic: `mixed` is the top type, so every value derived
/// from a counter became `mixed` too, and `for ($i = 0; …) { $out[] = $i; }` could not even be
/// DESCRIBED as a list of numbers. `int|float` keeps the same boxed storage (`codegen_repr` maps
/// both to `Mixed`) while saying something true, which is what a diagnostic and a downstream
/// inference can both use.
///
/// A `string` stays `mixed`: `"9"++` is `int(10)`, `"a"++` is `"b"` and `""++` is `"1"`, so the
/// result genuinely spans three types and none of them is knowable here.
/// A fixed tagged reference remains Int on normal continuation; overflow exits.
fn incremented_local_type(checker: &Checker, current: Option<&PhpType>, fixed_tagged_reference: bool) -> Option<PhpType> {
    if let Some(ty) = current {
        if let Some(plan) = crate::types::object_operators::binary_plan_with_classes(
            &BinOp::Add, ty, &PhpType::Int, &checker.classes,
        ) {
            let result = plan.result_type(&BinOp::Add);
            if result.is_int_float_union() { return Some(result); }
        }
    }
    match current {
        Some(PhpType::Int) if fixed_tagged_reference => Some(PhpType::Int),
        Some(PhpType::Int) => Some(PhpType::Union(vec![PhpType::Int, PhpType::Float])),
        Some(PhpType::Str) => Some(PhpType::Mixed),
        _ => None,
    }
}

impl Checker {
    /// Merges array layout changes from a conditionally evaluated boolean operand.
    pub(crate) fn merge_short_circuit_storage_effects(env: &mut TypeEnv, branch: &TypeEnv) {
        merge_array_storage_effects(env, branch);
    }

    /// Infers the type of an expression while tracking assignment effects through the environment.
    ///
    /// Handles expression forms where variable assignments within sub-expressions must be
    /// visible to later parts of the same expression (e.g., `$a = 1, $a + 2` in ternary/loop contexts).
    /// For most expressions, simply delegates to `infer_type`; for control-flow expressions
    /// (ternary, null coalesce, match), clones the environment to isolate branch-specific bindings
    /// from influencing other branches.
    ///
    /// # Arguments
    /// * `expr` - The expression to infer
    /// * `env` - The type environment, mutated in-place for side-effectful sub-expressions
    ///
    /// # Returns
    /// The inferred `PhpType` on success, or a `CompileError` if type checking fails.
    ///
    /// # Key details
    /// - Assignment expressions call `check_assignment_expression` to properly register the binding.
    /// - Binary `&&`/`||` clone the environment before the right branch to prevent assignments
    ///   in the left branch from leaking into the right branch (PHP semantics).
    /// - Ternary, null coalesce, and match clone the environment per branch so assignments
    ///   do not leak across arms; match/ternary result types then reuse `infer_type`'s
    ///   Mixed-aware branch merge (not the Str-absorbing syntactic join).
    /// - `preg_replace_callback` argument at index 1 is skipped (special handling for capture groups).
    pub(crate) fn infer_type_with_assignment_effects(
        &mut self,
        expr: &Expr,
        env: &mut TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let result = match &expr.kind {
            ExprKind::Throw(value) => {
                let thrown = self.infer_type_with_assignment_effects(value, env)?;
                self.validate_finally_throw_type(&thrown, expr.span)?;
                self.record_finally_throw(&thrown, value, env);
                Ok(PhpType::Void)
            }
            ExprKind::Closure { capture_refs, .. } => {
                for name in capture_refs {
                    self.invalidate_local_flow_narrowing(name, env);
                }
                let result = self.infer_type(expr, env);
                if result.is_ok() { self.definitely_bound_locals.extend(capture_refs.iter().cloned()); }
                result
            }
            ExprKind::Variable(name) if self.eval_barrier_active && !env.contains_key(name) => {
                env.insert(name.clone(), PhpType::Mixed);
                Ok(PhpType::Mixed)
            }
            ExprKind::Assignment {
                target,
                value,
                result_target,
                prelude,
                ..
            } => {
                let ty = self.check_assignment_expression(
                    target,
                    value,
                    result_target.as_deref(),
                    prelude,
                    expr.span,
                    env,
                )?;
                // A write through to a property (directly or via one of its elements)
                // invalidates every property narrowing.
                match &target.kind {
                    ExprKind::Variable(name) => {
                        Self::purge_property_narrowings_for_root(env, name)
                    }
                    _ if assignment_may_write_property(target) => {
                        Self::purge_property_narrowings(env)
                    }
                    _ => {}
                }
                Ok(ty)
            }
            ExprKind::PreIncrement(name) | ExprKind::PreDecrement(name) => {
                let old_ty = env.get(name).cloned();
                let fixed_tagged_reference = self.has_fixed_tagged_reference_storage(name, env);
                let result_ty = self.infer_type(expr, env)?;
                // A declared scalar local binds the step's result back to its declared type.
                if self.record_declared_scalar_step(name, expr.span, env) {
                    return Ok(result_ty);
                }
                if let Some(updated) = incremented_local_type(self, old_ty.as_ref(), fixed_tagged_reference) {
                    self.record_local_storage_effect(name, &updated);
                    env.insert(name.clone(), updated);
                }
                Ok(result_ty)
            }
            ExprKind::PostIncrement(name) | ExprKind::PostDecrement(name) => {
                let old_ty = env.get(name).cloned();
                let fixed_tagged_reference = self.has_fixed_tagged_reference_storage(name, env);
                let result_ty = self.infer_type(expr, env)?;
                if self.record_declared_scalar_step(name, expr.span, env) {
                    return Ok(result_ty);
                }
                // Same retype as the pre-form: only the RESULT differs, and it was already
                // computed above against the type the local held before the update.
                if let Some(updated) = incremented_local_type(self, old_ty.as_ref(), fixed_tagged_reference) {
                    self.record_local_storage_effect(name, &updated);
                    env.insert(name.clone(), updated);
                }
                Ok(result_ty)
            }
            ExprKind::BinaryOp { op: BinOp::And | BinOp::Or, .. } => {
                self.infer_short_circuit_type(expr, env, true)
            }
            ExprKind::BinaryOp { left, right, .. } => {
                self.infer_type_with_assignment_effects(left, env)?;
                self.infer_type_with_assignment_effects(right, env)?;
                self.infer_type(expr, env)
            }
            ExprKind::NullCoalesce { value, default } => {
                // `$neverDefined ?? $d` is a null probe: PHP answers `$d` without an
                // undefined-variable warning, so the left chain root reads as `null`.
                let probe = null_probe::begin_null_probe_root(self, value, env);
                let value_ty = self.infer_null_probe_operand_with_effects(value, env);
                null_probe::end_null_probe_root(probe, env);
                let value_ty = value_ty?;
                let value_is_never_null = operand_is_never_null(self, value, &value_ty, env);
                let default_ty = if value_ty == PhpType::Void {
                    self.infer_type_with_assignment_effects(default, env)?
                } else {
                    let mut flow = self.snapshot_conditional_flow(env);
                    let mut default_env = env.clone();
                    let default_ty = self.with_conditional_flow_arm(&mut flow,
                        &mut default_env, |checker, env| checker.infer_type_with_assignment_effects(default, env))?;
                    merge_array_storage_effects(env, &default_env);
                    self.finish_conditional_flow(flow, env);
                    default_ty
                };
                let default_ty = coalesce_default_type(default, default_ty);
                match null_coalesce_buffer_merge_type(
                    self,
                    value,
                    &value_ty,
                    value_is_never_null,
                    default,
                    &default_ty,
                    expr.span,
                )? {
                    Some(buffer) => Ok(buffer),
                    None => Ok(null_coalesce_result_type(
                        self,
                        value_is_never_null,
                        value_ty,
                        default_ty,
                    )),
                }
            }
            ExprKind::ShortTernary { value, default } => {
                let value_ty = self.infer_type_with_assignment_effects(value, env)?;
                let (default_ty, flow) = if matches!(value_ty, PhpType::Void | PhpType::False) {
                    (self.infer_type_with_assignment_effects(default, env)?, None)
                } else {
                    let mut flow = self.snapshot_conditional_flow(env);
                    let mut default_env = env.clone();
                    let ty = self.with_conditional_flow_arm(&mut flow, &mut default_env,
                        |checker, env| checker.infer_type_with_assignment_effects(default, env))?;
                    merge_array_storage_effects(env, &default_env);
                    (ty, Some(flow))
                };
                let arms = [(&**value, value_ty.clone()), (&**default, default_ty.clone())];
                let result = buffer_merge_result_type("a `?:`", &arms, expr.span)?.unwrap_or_else(||
                    merge_match_arm_result_type(self, super::truthy_short_ternary_type(self, value_ty), default_ty));
                if let Some(flow) = flow { self.finish_conditional_flow(flow, env); }
                Ok(result)
            }
            ExprKind::Ternary {
                condition,
                then_expr,
                else_expr,
            } => {
                self.infer_type_with_assignment_effects(condition, env)?;
                // Flow-narrowing across the branches (see guard_narrowing): `$x instanceof X`
                // and simple `$x->prop instanceof X` guards narrow the branch envs. A ternary is a
                // single expression, so branch narrowing is write-invalidation-safe.
                let guards = self.guard_narrowings(condition, env)?;
                let mut flow = self.snapshot_conditional_flow(env);
                self.exclude_conditional_binding_entry(&mut flow);
                let mut then_env = env.clone();
                let mut else_env = env.clone();
                let then_ty = self.with_conditional_flow_arm(&mut flow, &mut then_env,
                    |checker, env| checker.with_flow_narrowings(&guards, true, env,
                        |checker, env| checker.infer_type_with_assignment_effects(then_expr, env)))?;
                merge_array_storage_effects(env, &then_env);
                merge_array_storage_effects(&mut else_env, &then_env);
                let else_ty = self.with_conditional_flow_arm(&mut flow, &mut else_env,
                    |checker, env| checker.with_flow_narrowings(&guards, false, env,
                        |checker, env| checker.infer_type_with_assignment_effects(else_expr, env)))?;
                merge_array_storage_effects(env, &else_env);
                self.finish_conditional_flow(flow, env);
                // A `throw` arm types as `null` here, so the buffer merge skips it by its shape,
                // as `infer_type` does through `match_arm_result_type`.
                let arms = [(&**then_expr, then_ty), (&**else_expr, else_ty)];
                match buffer_merge_result_type("a ternary", &arms, expr.span)? {
                    Some(buffer) => Ok(buffer),
                    None => {
                        let [(_, then_ty), (_, else_ty)] = arms;
                        Ok(merge_match_arm_result_type(self, then_ty, else_ty))
                    }
                }
            }
            ExprKind::ArrayLiteral(elems) => {
                for elem in elems {
                    self.infer_type_with_assignment_effects(elem, env)?;
                }
                self.infer_type(expr, env)
            }
            ExprKind::ArrayLiteralAssoc(pairs) => {
                for (key, value) in pairs {
                    self.infer_type_with_assignment_effects(key, env)?;
                    self.infer_type_with_assignment_effects(value, env)?;
                }
                self.infer_type(expr, env)
            }
            ExprKind::ArrayLiteralMixed(entries) => {
                for entry in entries {
                    for inner in entry.exprs() {
                        self.infer_type_with_assignment_effects(inner, env)?;
                    }
                }
                self.infer_type(expr, env)
            }
            ExprKind::Match { .. } => self.infer_match_effects(expr, env),
            ExprKind::ArrayAccess { array, index } => {
                self.infer_type_with_assignment_effects(array, env)?;
                self.infer_type_with_assignment_effects(index, env)?;
                self.infer_type(expr, env)
            }
            ExprKind::Negate(inner)
            | ExprKind::Not(inner)
            | ExprKind::BitNot(inner)
            | ExprKind::ErrorSuppress(inner)
            | ExprKind::Print(inner)
            | ExprKind::Spread(inner) => {
                self.infer_type_with_assignment_effects(inner, env)?;
                self.infer_type(expr, env)
            }
            ExprKind::Cast { expr: inner, .. } | ExprKind::PtrCast { expr: inner, .. } => {
                self.infer_type_with_assignment_effects(inner, env)?;
                self.infer_type(expr, env)
            }
            ExprKind::FunctionCall { name, args } => {
                let expanded_args = crate::types::call_args::expand_static_assoc_spread_args(args);
                let builtin_name = name.trim_start_matches('\\');
                // A write-only by-ref argument is a definition, not a use: PHP auto-vivifies it
                // to `null` before the call, so reading it below would reject the manual's own
                // `stream_socket_client($url, $errno, $errstr)` idiom. The same list is what
                // binds those variables once the call has been checked.
                let write_only = out_params::write_only_variable_args(builtin_name, &expanded_args);
                let preg_capture = crate::builtins::preg_capture_output_type(
                    &php_symbol_key(builtin_name), args);
                // `isset`/`unset` are lazy language constructs: an operand may be
                // an undeclared property routed to `__isset`/`__unset`, which must
                // not be inferred as a bare property access here. The call's own
                // inference handles the operands (with magic routing).
                if matches!(
                    php_symbol_key(builtin_name).as_str(),
                    "isset" | "unset"
                ) {
                    // `isset($never)` / `unset($never)` are exactly the constructs PHP provides
                    // for probing storage that may never have been declared, so a never-declared
                    // chain root reads as `null` for the operand.
                    for arg in &expanded_args {
                        let probe = null_probe::begin_null_probe_root(self, arg, env);
                        let effects = self.infer_non_reading_arg_assignment_effects(arg, env);
                        null_probe::end_null_probe_root(probe, env);
                        effects?;
                    }
                } else if !crate::types::checker::is_unset_call(builtin_name) {
                    // `empty()` shares that tolerance, but its operand is still read (PHP
                    // consults `__isset` then `__get`), so it stays on the eager path with only
                    // the probe binding added.
                    let is_empty = php_symbol_key(builtin_name) == "empty";
                    // An array-callback builtin types its callback's unannotated parameters
                    // from the array element/key inside `check_builtin`. Skip that argument
                    // here: the eager pass would otherwise check the closure body against the
                    // unhinted parameter fallback and reject valid PHP such as
                    // `array_filter($strings, fn($v) => strlen($v) > 5)`.
                    let contextual_callbacks =
                        crate::types::checker::builtins::contextual_callback_arg_positions(
                            builtin_name,
                        );
                    // The table is in parameter positions; a named argument fills the
                    // parameter it names, wherever it sits in the call, so
                    // `xml_set_character_data_handler(handler: fn(...) => ..., parser: $p)`
                    // skips the closure at source index 0 too.
                    let contextual_sig = if contextual_callbacks.is_empty() {
                        None
                    } else {
                        crate::types::signatures::builtin_call_sig(builtin_name)
                    };
                    let user_sig = self
                        .canonical_function_name_folded(builtin_name)
                        .and_then(|name| self.functions.get(&name).cloned());
                    for (idx, arg) in expanded_args.iter().enumerate() {
                        let param_idx = match &arg.kind {
                            ExprKind::NamedArg { name, .. } => contextual_sig
                                .as_ref()
                                .and_then(|sig| {
                                    sig.params.iter().position(|(param, _)| {
                                        param.trim_start_matches('$') == name.trim_start_matches('$')
                                    })
                                })
                                .or_else(|| {
                                    user_sig.as_ref().and_then(|sig| {
                                        sig.params.iter().position(|(param, _)| {
                                            param.trim_start_matches('$') == name.trim_start_matches('$')
                                        })
                                    })
                                })
                                .unwrap_or(idx),
                            _ => idx,
                        };
                        if contextual_callbacks.contains(&param_idx) {
                            self.infer_contextual_callback_effects(arg, env)?;
                            continue;
                        }
                        // A prelude-provided builtin may declare a `mixed &$out` parameter. Give
                        // an undeclared caller variable its canonical boxed cell before the call
                        // is lowered, so the callee writes through a live Mixed cell instead of
                        // an uninitialized slot. Regex capture outputs have a precise typed
                        // storage contract handled below, so they must not be pre-seeded as Mixed.
                        let regex_capture_output =
                            matches!(php_symbol_key(builtin_name).as_str(), "preg_match" | "preg_match_all")
                                && param_idx == 2;
                        if !regex_capture_output {
                        if let Some(sig) = crate::types::signatures::builtin_call_sig(builtin_name) {
                            if sig.ref_params.get(param_idx).copied().unwrap_or(false)
                                && sig.params.get(param_idx).is_some_and(|(_, ty)| {
                                    ty.codegen_repr() == PhpType::Mixed
                                })
                            {
                                if let Some(name) = output_variable(arg) {
                                    if !env.contains_key(name) {
                                        env.insert(name.clone(), PhpType::Mixed);
                                        self.boxed_reference_promotion_sites
                                            .entry((self.current_loop_storage_scope.clone(), arg.span))
                                            .or_default()
                                            .insert(name.clone());
                                    }
                                }
                            }
                        }
                        }
                        // A by-reference user parameter creates the variable it receives. The
                        // call checker records the fresh output; the eager effect pass must not
                        // report the argument as an undefined read first.
                        if user_sig
                            .as_ref()
                            .is_some_and(|sig| {
                                sig.ref_params.get(param_idx).copied().unwrap_or(false)
                            })
                        {
                            if let Some(name) = output_variable(arg) {
                                if env.get(name.as_str()).is_none() {
                                    continue;
                                }
                            }
                        }
                        if crate::builtins::mbstring::is_capture_output_argument(builtin_name, arg, idx) {
                            // Forming the output reference requires dynamic storage before later
                            // source arguments can pass that same variable to a mutating call.
                            if let Some(name) = output_variable(arg) {
                                self.record_local_storage_effect(name, &PhpType::Mixed);
                                env.insert(name.clone(), PhpType::Mixed);
                            }
                            continue;
                        }
                        if preg_output_type(preg_capture.as_ref(), arg, idx).is_some()
                            || pcntl_output_type(builtin_name, arg, idx).is_some()
                            || prelude_output_type(builtin_name, arg, idx).is_some()
                            || similar_text_output_type(builtin_name, arg, idx).is_some()
                            || (builtin_name.eq_ignore_ascii_case("openssl_encrypt")
                                && is_openssl_encrypt_tag_arg(arg, idx))
                        {
                            continue;
                        }
                        if write_only.iter().any(|out| out.index == idx) {
                            continue;
                        }
                        if is_empty {
                            let probe = null_probe::begin_null_probe_root(self, arg, env);
                            let effects = self.infer_null_probe_operand_with_effects(arg, env);
                            null_probe::end_null_probe_root(probe, env);
                            effects?;
                            continue;
                        }
                        let runtime_iterated_spread = idx > 0
                            && matches!(arg.kind, ExprKind::Spread(_))
                            && matches!(
                                php_symbol_key(builtin_name).as_str(),
                                "array_push" | "call_user_func"
                            );
                        if runtime_iterated_spread {
                            self.infer_spread_source_assignment_effects(arg, env)?;
                        } else if !Self::is_undefined_variable_argument(arg, env) {
                            self.infer_type_with_assignment_effects(arg, env)?;
                        }
                    }
                }
                let ty = self.infer_type(expr, env)?;
                self.widen_by_ref_array_arg_types(builtin_name, &expanded_args, env);
                // The callee may mutate any reachable object; drop property narrowings. (The
                // call's own argument checking above still saw them.) A `readonly` property's
                // narrowing survives: no call can reassign it.
                self.purge_property_narrowings_after_call(env);
                // A by-reference argument whose ARRAY the callee fills in place, rather than
                // replacing the caller's slot. The type is the shared answer the LOWERING binds
                // its own local to as well: the two keep separate maps, and when only this half
                // knew, `count($matches)` said 3 while every `$matches[$i]` read NULL. The preg
                // family's output depends on its flags, which `preg_output_type` reads, so it
                // answers first.
                let canonical = php_symbol_key(builtin_name);
                for (idx, arg) in expanded_args.iter().enumerate() {
                    if let Some(output_ty) = preg_output_type(preg_capture.as_ref(), arg, idx) {
                        if let Some(name) = output_variable(arg) {
                            self.record_local_storage_effect(name, &output_ty);
                            self.definitely_bound_locals.insert(name.clone());
                            self.regex_output_locals.insert(name.clone(), self.current_statement_block);
                            env.insert(name.clone(), output_ty);
                        }
                        continue;
                    }
                    let Some(filled) =
                        crate::builtins::by_ref_fill::filled_array_arg_type(&canonical, idx)
                    else {
                        continue;
                    };
                    if let Some(name) = output_variable(arg) {
                        env.insert(name.clone(), filled);
                    }
                }
                // Bind each write-only by-ref argument to the type the builtin writes. Going
                // through the ordinary assignment merge means a variable already holding an
                // incompatible type reports elephc's own reassignment error rather than having
                // the runtime write an int into, say, a string slot.
                for out in &write_only {
                    // `stmt_form: false` — this is a builtin binding its own out-parameter, not a
                    // statement-form assignment the program wrote, so it is not a site the
                    // permissive retype may re-bind.
                    let Err(mismatch) = crate::types::checker::stmt_check::assignments::locals::merge_local_assignment_type(
                        self, &out.variable, &out.written, &expanded_args[out.index], out.span, env, false,
                    ) else {
                        continue;
                    };
                    // php does not care what the variable held: `$wb = "s";
                    // flock($h, LOCK_EX, $wb);` leaves an int in `$wb` and says nothing. The
                    // merge cannot re-bind here — every by-reference argument is recorded as
                    // reference-aliased, and the builtin writes through the slot's ADDRESS —
                    // so the slot has to widen instead, which is the same answer a
                    // heterogeneous scalar reassignment gets.
                    //
                    // Only from a SCALAR, because that is the whole of what the widening can
                    // deliver: `LoweringContext::boxed_incdec_storage_type` boxes a slot whose
                    // representation is `Int|Float|Bool|False|Str` and leaves every other one
                    // alone. Widening an `array` local here bound the environment to `mixed`
                    // while the slot stayed an array — measured as `var_dump` printing NULL
                    // where php printed `int(0)`, with no diagnostic anywhere. The mismatch is
                    // reported instead, at the argument, which is a better answer than the
                    // backend's own `unsupported ... written into a array<int> slot`.
                    let widens = env
                        .get(&out.variable)
                        .map(|current| {
                            matches!(
                                current.codegen_repr(),
                                PhpType::Int
                                    | PhpType::Float
                                    | PhpType::Bool
                                    | PhpType::False
                                    | PhpType::Str
                            )
                        })
                        .unwrap_or(false);
                    if !widens {
                        return Err(mismatch);
                    }
                    // Recorded in `widened_scalar_locals` as well as the environment, because
                    // the slot type is a whole-frame property: lowering reads it when it
                    // DECLARES the local, long before this write happens. The environment
                    // alone would leave a raw slot to receive a boxed value.
                    let scope = self.current_loop_storage_scope.clone();
                    self.widened_scalar_locals
                        .insert((scope, out.variable.clone()));
                    env.insert(out.variable.clone(), PhpType::Mixed);
                }
                for (idx, arg) in expanded_args.iter().enumerate() {
                    if crate::builtins::mbstring::is_capture_output_argument(builtin_name, arg, idx) {
                        if let Some(name) = output_variable(arg) {
                            self.record_local_storage_effect(name, &PhpType::Mixed);
                            self.definitely_bound_locals.insert(name.clone());
                            env.insert(name.clone(), PhpType::Mixed);
                        }
                    }
                    if let Some(output_ty) = pcntl_output_type(builtin_name, arg, idx) {
                        if let Some(name) = output_variable(arg) {
                            self.record_local_storage_effect(name, &output_ty);
                            self.definitely_bound_locals.insert(name.clone());
                            env.insert(name.clone(), output_ty);
                        }
                    }
                    if let Some(output_ty) = prelude_output_type(builtin_name, arg, idx) {
                        if let Some(name) = output_variable(arg) {
                            self.record_local_storage_effect(name, &output_ty);
                            self.definitely_bound_locals.insert(name.clone());
                            env.insert(name.clone(), output_ty);
                        }
                    }
                    if let Some(output_ty) = similar_text_output_type(builtin_name, arg, idx) {
                        if let Some(name) = output_variable(arg) {
                            self.record_local_storage_effect(name, &output_ty);
                            self.definitely_bound_locals.insert(name.clone());
                            env.insert(name.clone(), output_ty);
                        }
                    }
                }
                // A key-preserving sort of a packed local leaves an int-keyed hash, and a
                // renumbering mutator turns an int-keyed hash back into a list.
                self.apply_array_layout_change(builtin_name, &expanded_args, expr, env);
                if builtin_name.eq_ignore_ascii_case("openssl_encrypt") {
                    if let Some(arg) = openssl_encrypt_tag_arg(&expanded_args) {
                        if let Some(name) = output_variable(arg) {
                            self.record_local_storage_effect(name, &PhpType::Str);
                            self.definitely_bound_locals.insert(name.clone());
                            env.insert(name.clone(), PhpType::Str);
                        }
                    }
                }
                if crate::types::checker::is_unset_call(builtin_name) {
                    for arg in &expanded_args {
                        promote_indexed_local_for_element_unset(arg, env);
                    }
                    // `unset($a)` on an eligible local KILLS the binding, which is what PHP
                    // does: a later read is "Undefined variable" and a later assignment binds
                    // fresh, at whatever type it likes. Ineligible names (conditional depth,
                    // reference-aliased, `global`, `static`, declared-typed) keep the binding
                    // but invalidate its temporary read facts. Iterating the SOURCE args keeps
                    // the recorded span on a node EIR lowering actually visits.
                    //
                    // ONLY from statement position. `unset` is a statement in PHP's grammar, but
                    // elephc's parser also accepts it as an expression, so this arm is reachable
                    // from a `?:`/`??`/`&&` operand — a position whose `TypeEnv` clone is
                    // DISCARDED when the branch loses. Everything the kill does below lives on
                    // the checker instead (the recorded kill site, the per-name metadata clear,
                    // the dropped binding depth), so it would escape that discard: measured as a
                    // kill recorded for a never-executed ternary arm (the program then printed
                    // nothing where the local was still live) and as a callable-argument
                    // diagnostic lost with the metadata. Outside statement position this whole
                    // block is a no-op — including the re-decision below, which must not disarm
                    // a kill a statement-position visit legitimately recorded.
                    if self.expr_is_in_statement_position(expr) {
                        for arg in args {
                            let ExprKind::Variable(var) = &arg.kind else {
                                continue;
                            };
                            // `unset($var)` ends this binding even when escaped-reference
                            // conservatism keeps the name in `ref_aliased_locals`. A later `=&`
                            // assignment must establish fresh cell provenance for the new binding.
                            self.definitely_bound_locals.remove(var);
                            self.invalidate_boxed_ref_alias_binding(var);
                            // Detaching a promoted reference is separate from killing its type
                            // binding: escaped aliases still prohibit incompatible reassignments.
                            if arg.span.identifies_a_node() {
                                if env.contains_key(var) && self.local_reference_is_detachable(var) {
                                    self.local_ref_detach_sites.entry(arg.span).or_default()
                                        .insert(var.clone());
                                    self.active_ref_params.remove(var);
                                    self.active_external_ref_bindings.remove(var);
                                    self.by_ref_captured_locals.remove(var);
                                    self.ref_aliased_locals.remove(var);
                                    self.property_ref_aliased_locals.remove(var);
                                    self.non_builtin_ref_aliased_locals.remove(var);
                                    self.ref_assign_aliased_locals.remove(var);
                                } else if let Some(names) = self.local_ref_detach_sites.get_mut(&arg.span) {
                                    if names.remove(var.as_str()) {
                                        self.retired_ref_detach_sites.insert((arg.span, var.clone()));
                                    }
                                    if names.is_empty() {
                                        self.local_ref_detach_sites.remove(&arg.span);
                                    }
                                }
                            }
                            // A top-level name some other body declares `global` is NOT killable
                            // however eligible it otherwise looks: `global $a;` in a function binds
                            // the very cell this slot holds, so dropping the name here leaves the
                            // rest of the program reaching storage the environment no longer knows.
                            // Lowering refuses to abandon the same slots, from the same collected
                            // set — see `Checker::top_level_binding_is_program_global`.
                            self.invalidate_local_flow_narrowing(var, env);
                            if env.contains_key(var)
                                && self.local_binding_is_killable(var)
                                && !self.top_level_binding_is_program_global(var)
                            {
                                env.remove(var);
                                self.local_binding_depth.remove(var);
                                self.clear_local_binding_metadata(var);
                                // A span that names no node must never enter a map lowering keys
                                // BY span. `Span::dummy()` is shared by every compiler-generated
                                // node (`Span::identifies_a_node`), so one prelude `unset` filed
                                // under it would make lowering abandon the binding at EVERY other
                                // dummy-span `unset` argument in the program. The env kill above
                                // still happens — only the lowering instruction is withheld, which
                                // leaves such a site on the plain null-store path it had before
                                // kills were lowered at all.
                                //
                                // Inserted into the span's SET of killed names rather than over
                                // it: two DIFFERENT locals killed at one (line, column) in two
                                // files are two decisions, and one used to evict the other.
                                if arg.span.identifies_a_node() {
                                    self.local_bind_kill_sites
                                        .entry(arg.span)
                                        .or_default()
                                        .insert(var.clone());
                                }
                            } else {
                                // The binding survives the `unset` in the ENVIRONMENT while the
                                // runtime slot is released and nulled, so a later assignment reads
                                // as a retype of a value that is no longer there. Recorded so the
                                // widening fallback declines: widening such a slot leaks one boxed
                                // cell, measured, where refusing merely rejects a program php runs.
                                self.unset_without_kill.insert(var.clone());
                                // This visit RE-DECIDES the site. The checker walks a body more
                                // than once (top level twice, method bodies to stability, a
                                // function body once per call-site re-specialization), and only
                                // the LAST walk's decisions may reach EIR lowering — the same
                                // rule `loop_storage_types` follows by clearing its scope before
                                // each re-walk. A kill recorded by a superseded walk whose
                                // successor refuses (a callee's by-reference parameter that only
                                // became visible later, say) would otherwise make lowering
                                // abandon a slot the final check kept alive.
                                //
                                // Qualified by NAME for the same reason the insert above is: a
                                // `Span` has no file identity, so an `unset($other)` at the same
                                // (line, column) of another file must not disarm this one. Exactly
                                // ONE name leaves the span's set, and the key itself goes only
                                // when the set is empty.
                                if let Some(killed) = self.local_bind_kill_sites.get_mut(&arg.span)
                                {
                                    killed.remove(var.as_str());
                                    if killed.is_empty() {
                                        self.local_bind_kill_sites.remove(&arg.span);
                                    }
                                }
                            }
                        }
                    }
                }
                promote_indexed_local_for_key_preserving_sort(
                    builtin_name,
                    &expanded_args,
                    &self.active_ref_params,
                    env,
                );
                if builtin_name.eq_ignore_ascii_case("eval") {
                    self.mark_eval_barrier(env);
                }
                Ok(ty)
            }
            ExprKind::NewObject { args, .. } | ExprKind::StaticMethodCall { args, .. } => {
                let expanded_args = crate::types::call_args::expand_static_assoc_spread_args(args);
                for arg in &expanded_args {
                    if Self::is_undefined_variable_argument(arg, env) {
                        continue;
                    }
                    self.infer_type_with_assignment_effects(arg, env)?;
                }
                let ty = self.infer_type(expr, env)?;
                if let ExprKind::StaticMethodCall { receiver, method, .. } = &expr.kind {
                    let owner = self.static_call_owner_class(receiver);
                    self.widen_by_ref_array_static_arg_types(
                        owner.as_deref(),
                        method,
                        &expanded_args,
                        env,
                    );
                }
                self.purge_property_narrowings_after_call(env);
                Ok(ty)
            }
            ExprKind::ClosureCall { var, args } => {
                let expanded_args = crate::types::call_args::expand_static_assoc_spread_args(args);
                let skip_contextual_callback =
                    self.variable_targets_preg_replace_callback(var.as_str());
                let descriptor_args = self.callable_param_names.contains(var)
                    || self.callable_array_targets.contains_key(var);
                for (idx, arg) in expanded_args.iter().enumerate() {
                    if skip_contextual_callback && idx == 1 {
                        self.infer_contextual_callback_effects(arg, env)?;
                        continue;
                    }
                    if descriptor_args && matches!(arg.kind, ExprKind::Spread(_)) {
                        self.infer_spread_source_assignment_effects(arg, env)?;
                    } else {
                        self.infer_type_with_assignment_effects(arg, env)?;
                    }
                }
                let ty = self.infer_type(expr, env)?;
                self.purge_property_narrowings_after_call(env);
                Ok(ty)
            }
            ExprKind::Pipe { value, callable } => {
                self.infer_type_with_assignment_effects(value, env)?;
                self.infer_type_with_assignment_effects(callable, env)?;
                let ty = self.infer_type(expr, env)?;
                Self::purge_property_narrowings(env);
                Ok(ty)
            }
            ExprKind::ExprCall { callee, args } => {
                self.infer_type_with_assignment_effects(callee, env)?;
                let expanded_args = crate::types::call_args::expand_static_assoc_spread_args(args);
                let skip_contextual_callback = self
                    .expr_targets_preg_replace_callback(callee);
                for (idx, arg) in expanded_args.iter().enumerate() {
                    if skip_contextual_callback && idx == 1 {
                        self.infer_contextual_callback_effects(arg, env)?;
                        continue;
                    }
                    if matches!(arg.kind, ExprKind::Spread(_)) {
                        self.infer_spread_source_assignment_effects(arg, env)?;
                    } else {
                        self.infer_type_with_assignment_effects(arg, env)?;
                    }
                }
                let ty = self.infer_type(expr, env)?;
                self.purge_property_narrowings_after_call(env);
                Ok(ty)
            }
            ExprKind::NamedArg { value, .. } => {
                self.infer_type_with_assignment_effects(value, env)?;
                self.infer_type(expr, env)
            }
            ExprKind::NullsafePropertyAccess { .. } | ExprKind::NullsafeDynamicPropertyAccess { .. }
            | ExprKind::NullsafeMethodCall { .. } | ExprKind::NullsafeDynamicMethodCall { .. } =>
                self.infer_nullsafe_effects(expr, env),
            ExprKind::PropertyAccess { object, .. } => {
                self.infer_type_with_assignment_effects(object, env)?;
                self.infer_type(expr, env)
            }
            ExprKind::DynamicPropertyAccess { object, property } => {
                self.infer_type_with_assignment_effects(object, env)?;
                self.infer_type_with_assignment_effects(property, env)?;
                self.infer_type(expr, env)
            }
            ExprKind::MethodCall {
                object,
                method,
                args,
            } => {
                let receiver_ty = self.infer_type_with_assignment_effects(object, env)?;
                let expanded_args = crate::types::call_args::expand_static_assoc_spread_args(args);
                self.promote_pdo_binding_ref_storage(object, method, &expanded_args, env)?;
                for arg in &expanded_args {
                    if Self::is_undefined_variable_argument(arg, env) {
                        continue;
                    }
                    self.infer_type_with_assignment_effects(arg, env)?;
                }
                let ty = self.infer_type(expr, env)?;
                self.widen_by_ref_array_method_arg_types(&receiver_ty, method, &expanded_args, env);
                self.purge_property_narrowings_after_call(env);
                Ok(ty)
            }
            ExprKind::BufferNew { len, .. } => {
                self.infer_type_with_assignment_effects(len, env)?;
                self.infer_type(expr, env)
            }
            ExprKind::NewScopedObject { args, .. } => {
                let expanded_args = crate::types::call_args::expand_static_assoc_spread_args(args);
                for arg in &expanded_args {
                    self.infer_type_with_assignment_effects(arg, env)?;
                }
                let ty = self.infer_type(expr, env)?;
                self.purge_property_narrowings_after_call(env);
                Ok(ty)
            }
            _ => {
                self.infer_fallback_operand_effects(expr, env)?;
                self.infer_type(expr, env)
            },
        };
        if result.is_ok() {
            let captures = std::mem::take(&mut self.pending_ref_capture_invalidations);
            for name in captures {
                self.invalidate_local_flow_narrowing(&name, env);
            }
            self.apply_boxed_reference_outputs(expr.span, env);
            self.record_operation_exception_flow(expr, env);
        }
        result
    }

    /// Returns true for a never-declared bare variable argument.
    ///
    /// Call argument pre-walks record assignment effects, but an undefined variable has none.
    /// Deferring the read to the callee's own validation lets a by-reference parameter create
    /// the variable (PHP's `$obj->getOffset($ts, true, $raw, $dst)` idiom) without masking the
    /// ordinary by-value `Undefined variable` diagnostic.
    fn is_undefined_variable_argument(arg: &Expr, env: &TypeEnv) -> bool {
        let arg = match &arg.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => arg,
        };
        matches!(&arg.kind, ExprKind::Variable(name) if !env.contains_key(name))
    }

    /// Visits a call-unpack source for assignment effects without choosing its container policy.
    ///
    /// The enclosing call checker decides whether this spread is an array-only direct call or a
    /// descriptor invocation that may walk Traversable. This preliminary effects walk must still
    /// observe assignments inside the source, but must not reject a source before that decision.
    fn infer_spread_source_assignment_effects(
        &mut self,
        arg: &Expr,
        env: &mut TypeEnv,
    ) -> Result<(), CompileError> {
        let ExprKind::Spread(source) = &arg.kind else {
            self.infer_type_with_assignment_effects(arg, env)?;
            return Ok(());
        };
        self.infer_type_with_assignment_effects(source, env)?;
        Ok(())
    }

    /// Infers effects for a language-construct operand without treating properties as reads.
    fn infer_non_reading_arg_assignment_effects(
        &mut self,
        arg: &Expr,
        env: &mut TypeEnv,
    ) -> Result<(), CompileError> {
        match &arg.kind {
            ExprKind::PropertyAccess { object, .. } => {
                self.infer_type_with_assignment_effects(object, env)?;
                Ok(())
            }
            ExprKind::DynamicPropertyAccess { object, property } => {
                self.infer_type_with_assignment_effects(object, env)?;
                self.infer_type_with_assignment_effects(property, env)?;
                Ok(())
            }
            ExprKind::ArrayAccess { array, index } => {
                self.infer_type_with_assignment_effects(array, env)?;
                self.infer_type_with_assignment_effects(index, env)?;
                Ok(())
            }
            ExprKind::NamedArg { value, .. } => {
                self.infer_non_reading_arg_assignment_effects(value, env)
            }
            _ => {
                self.infer_type_with_assignment_effects(arg, env)?;
                Ok(())
            }
        }
    }

    /// Returns true when an expression call target is first-class `preg_replace_callback`.
    fn expr_targets_preg_replace_callback(&self, callee: &Expr) -> bool {
        match &callee.kind {
            ExprKind::FirstClassCallable(target) => callable_target_is_preg_replace_callback(target),
            ExprKind::Variable(var_name) => {
                self.variable_targets_preg_replace_callback(var_name.as_str())
            }
            _ => false,
        }
    }

    /// Returns true when a variable stores first-class `preg_replace_callback`.
    fn variable_targets_preg_replace_callback(&self, var_name: &str) -> bool {
        self.first_class_callable_targets
            .get(var_name)
            .is_some_and(callable_target_is_preg_replace_callback)
    }

    /// Widens PDO binding destinations before by-reference signature validation.
    pub(super) fn promote_pdo_binding_ref_storage(
        &mut self,
        object: &Expr,
        method: &str,
        args: &[Expr],
        env: &mut TypeEnv,
    ) -> Result<(), CompileError> {
        let object_ty = self.infer_type(object, env)?;
        if !type_may_be_pdo_statement(&object_ty) {
            return Ok(());
        }
        let parameter_name = match crate::names::php_symbol_key(method).as_str() {
            "bindparam" => "variable",
            "bindcolumn" => "var",
            _ => return Ok(()),
        };
        let argument = args.iter().enumerate().find_map(|(index, arg)| match &arg.kind {
            ExprKind::NamedArg { name, value } if name == parameter_name => Some(value.as_ref()),
            ExprKind::NamedArg { .. } => None,
            _ if index == 1 => Some(arg),
            _ => None,
        });
        let Some(Expr {
            kind: ExprKind::Variable(name),
            ..
        }) = argument
        else {
            return Ok(());
        };
        self.record_local_storage_effect(name, &PhpType::Mixed);
        env.insert(name.clone(), PhpType::Mixed);
        Ok(())
    }

    /// Marks the active statement stream as having crossed eval and widens local facts.
    fn mark_eval_barrier(&mut self, env: &mut TypeEnv) {
        self.definitely_bound_locals.clear();
        self.eval_barrier_active = true;
        let local_names = env.keys().cloned().collect::<Vec<_>>();
        for ty in env.values_mut() {
            *ty = PhpType::Mixed;
        }
        for name in local_names {
            self.record_local_storage_effect(&name, &PhpType::Mixed);
            self.closure_return_types.remove(&name);
            self.callable_sigs.remove(&name);
            self.callable_captures.remove(&name);
            self.callable_array_targets.remove(&name);
            self.first_class_callable_targets.remove(&name);
        }
    }

    /// Returns the class a static call dispatches to, resolving `self`/`static`/`parent`.
    fn static_call_owner_class(&self, receiver: &StaticReceiver) -> Option<String> {
        match receiver.written_class_receiver() {
            StaticReceiver::Named(name) => Some(name.to_string()),
            StaticReceiver::Self_ | StaticReceiver::Static => self.current_class.clone(),
            StaticReceiver::Parent => {
                let current = self.current_class.as_ref()?;
                self.classes.get(current).and_then(|info| info.parent.clone())
            }
            StaticReceiver::Generic(_) | StaticReceiver::Dynamic(_) => None,
        }
    }

    /// Re-types a by-reference ARRAY argument of a STATIC method call.
    ///
    /// Same rule as the free-function case: a callee that widened the element representation
    /// wrote boxed slots into the caller's storage, and the caller's own type has to follow.
    fn widen_by_ref_array_static_arg_types(
        &mut self,
        owner: Option<&str>,
        method: &str,
        args: &[Expr],
        env: &mut TypeEnv,
    ) {
        let Some(owner) = owner else {
            return;
        };
        let key = php_symbol_key(method);
        let Some(sig) = self
            .classes
            .get(owner)
            .and_then(|info| info.static_methods.get(&key))
            .cloned()
        else {
            return;
        };
        Self::apply_by_ref_array_arg_types(&sig, args, env);
    }

    /// Re-types a by-reference ARRAY argument of an INSTANCE method call.
    fn widen_by_ref_array_method_arg_types(
        &mut self,
        receiver_ty: &PhpType,
        method: &str,
        args: &[Expr],
        env: &mut TypeEnv,
    ) {
        let PhpType::Object(class_name) = receiver_ty else {
            return;
        };
        let key = php_symbol_key(method);
        let Some(sig) = self
            .classes
            .get(class_name)
            .and_then(|info| info.methods.get(&key))
            .cloned()
        else {
            return;
        };
        Self::apply_by_ref_array_arg_types(&sig, args, env);
    }

    /// Writes each by-reference array parameter's type back onto the argument variable.
    ///
    /// Only a WIDENING is written. Assigning the parameter type unconditionally would let a
    /// callee compiled for `array<int>` NARROW a caller that holds `array<mixed>` — the same
    /// defect in reverse, and one no call site can justify: a callee cannot unbox storage it
    /// does not own.
    fn apply_by_ref_array_arg_types(sig: &FunctionSig, args: &[Expr], env: &mut TypeEnv) {
        for (index, arg) in args.iter().enumerate() {
            if !sig.ref_params.get(index).copied().unwrap_or(false) {
                continue;
            }
            let ExprKind::Variable(variable) = &arg.kind else {
                continue;
            };
            let Some((_, param_ty)) = sig.params.get(index) else {
                continue;
            };
            let Some(current) = env.get(variable).cloned() else {
                continue;
            };
            // A variable that held NULL and reached a by-reference parameter the callee WRITES
            // comes back holding whatever was written. The signature already says so — the
            // parameter was widened to `mixed` when the body was checked — so adopting it here
            // is what finally makes the write visible: leaving the caller typed `null`
            // constant-folded every later read to NULL, so `var_dump($x)` printed NULL after
            // `f($x)` had put an int there and `if ($x === null)` took the wrong branch.
            if matches!(current, PhpType::Void) && matches!(param_ty, PhpType::Mixed) {
                env.insert(variable.clone(), param_ty.clone());
                continue;
            }
            if !matches!(param_ty, PhpType::Array(_) | PhpType::AssocArray { .. }) {
                continue;
            }
            if crate::types::checker::array_element_representation_widens(&current, param_ty) {
                env.insert(variable.clone(), param_ty.clone());
            }
        }
    }

    /// Re-types a by-reference ARRAY argument to the parameter type the callee was compiled for.
    ///
    /// A by-reference parameter keeps its declared `array` — that is, `array<mixed>` — instead of
    /// adopting the call site's element type, because the callee writes into the CALLER's storage
    /// (see `functions::resolution::specialization`). The caller therefore holds boxed slots once
    /// the call returns, and its own type has to say so: leaving it `array<int>` made a LATER
    /// by-value call specialize its callee for raw slots and read the boxes back as ADDRESSES —
    /// `bump($t); total($t);` printed one.
    ///
    /// Only a plain variable is re-typed. Any other argument shape is not a by-reference target
    /// this backend resolves to a slot, and the checker rejects those separately.
    fn widen_by_ref_array_arg_types(
        &mut self,
        name: &str,
        args: &[Expr],
        env: &mut TypeEnv,
    ) {
        let canonical = self
            .canonical_function_name_folded(name)
            .unwrap_or_else(|| name.to_string());
        let Some(sig) = self.functions.get(&canonical).cloned() else {
            return;
        };
        Self::apply_by_ref_array_arg_types(&sig, args, env);
    }
}

/// Returns whether a receiver type may contain a PDOStatement instance.
fn type_may_be_pdo_statement(ty: &PhpType) -> bool {
    match ty {
        PhpType::Object(class) => class.trim_start_matches('\\') == "PDOStatement",
        PhpType::Union(members) => members.iter().any(type_may_be_pdo_statement),
        _ => false,
    }
}

/// Merges array layout conversions from a conditional expression arm into its outer environment.
fn merge_array_storage_effects(env: &mut TypeEnv, branch_env: &TypeEnv) {
    let converted = branch_env
        .iter()
        .filter_map(|(name, branch_ty)| {
            let converted = crate::types::array_storage_conversion(env.get(name), branch_ty)?;
            Some((name.clone(), converted))
        })
        .collect::<Vec<_>>();
    for (name, converted) in converted {
        env.insert(name, converted);
    }
}

/// Returns true when a first-class callable target is PHP `preg_replace_callback`.
fn callable_target_is_preg_replace_callback(target: &CallableTarget) -> bool {
    matches!(
        target,
        CallableTarget::Function(name) if php_symbol_key(name.as_str()) == "preg_replace_callback"
    )
}

/// Returns true when an assignment target can write through to an object property — directly
/// (`$obj->p = …`) or via an element of one (`$obj->p[0] = …`) — invalidating property
/// narrowings. Plain variables (and elements of plain variables) cannot.
fn assignment_may_write_property(target: &Expr) -> bool {
    match &target.kind {
        ExprKind::Variable(_) => false,
        ExprKind::ArrayAccess { array, .. } => assignment_may_write_property(array),
        _ => true,
    }
}

/// Returns the variable name used by a builtin output argument.
fn output_variable(arg: &Expr) -> Option<&String> {
    match &arg.kind {
        ExprKind::Variable(name) => Some(name),
        ExprKind::NamedArg { value, .. } => output_variable(value),
        _ => None,
    }
}

/// Identifies regex output parameters independently of named-argument source order.
///
/// `capture` is `preg_capture_output_type()` for the whole call: the type `$matches` holds
/// afterwards, or `None` when the callee is not a capturing regex builtin.
fn preg_output_type(capture: Option<&PhpType>, arg: &Expr, index: usize) -> Option<PhpType> {
    let matches = match &arg.kind {
        ExprKind::NamedArg { name, .. } => name == "matches",
        _ => index == 2,
    };
    capture.filter(|_| matches).cloned()
}

/// Returns the post-call type of a write-only PCNTL output argument, when applicable.
fn pcntl_output_type(builtin: &str, arg: &Expr, index: usize) -> Option<PhpType> {
    let builtin = php_symbol_key(builtin);
    let positional_parameter = match builtin.as_str() {
        "pcntl_wait" => ["status", "flags", "resource_usage"].get(index).copied(),
        "pcntl_waitpid" => ["process_id", "status", "flags", "resource_usage"]
            .get(index)
            .copied(),
        "pcntl_waitid" => ["idtype", "id", "info", "flags", "resource_usage"]
            .get(index)
            .copied(),
        "pcntl_sigprocmask" => ["mode", "signals", "old_signals"].get(index).copied(),
        "pcntl_sigwaitinfo" => ["signals", "info"].get(index).copied(),
        "pcntl_sigtimedwait" => ["signals", "info", "seconds", "nanoseconds"]
            .get(index)
            .copied(),
        _ => return None,
    };
    let parameter = match &arg.kind {
        ExprKind::NamedArg { name, .. } => php_symbol_key(name),
        _ => positional_parameter?.to_string(),
    };
    match parameter.as_str() {
        "status" => Some(PhpType::Int),
        "resource_usage" => Some(PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Int),
        }),
        "info" => Some(PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Mixed),
        }),
        "old_signals" => Some(PhpType::Array(Box::new(PhpType::Int))),
        _ => None,
    }
}

/// Returns the post-call type of a prelude-backed write-only output argument:
/// `xml_parse_into_struct()`'s `$values` (the tag structures) and `$index` (positions by
/// tag name), and `proc_open()`'s `$pipes`, are boxed values handed over by their
/// prelude helpers, so each is `mixed` after the call.
fn prelude_output_type(builtin: &str, arg: &Expr, index: usize) -> Option<PhpType> {
    let (parameters, outputs): (&[&str], &[&str]) = match php_symbol_key(builtin).as_str() {
        "xml_parse_into_struct" => (&["parser", "data", "values", "index"], &["values", "index"]),
        "proc_open" => (&["command", "descriptor_spec", "pipes"], &["pipes"]),
        _ => return None,
    };
    let parameter = match &arg.kind {
        ExprKind::NamedArg { name, .. } => php_symbol_key(name),
        _ => parameters.get(index).copied()?.to_string(),
    };
    outputs.contains(&parameter.as_str()).then_some(PhpType::Mixed)
}

/// Returns the post-call type of `similar_text()`'s write-only `$percent` output: the
/// percentage the builtin's lowering assigns, so the variable is a `float` after the call.
fn similar_text_output_type(builtin: &str, arg: &Expr, index: usize) -> Option<PhpType> {
    if php_symbol_key(builtin) != "similar_text" {
        return None;
    }
    let is_percent = match &arg.kind {
        ExprKind::NamedArg { name, .. } => php_symbol_key(name) == "percent",
        _ => index == 2,
    };
    is_percent.then_some(PhpType::Float)
}

/// Returns true when one source-order argument is OpenSSL encrypt's by-reference tag.
fn is_openssl_encrypt_tag_arg(arg: &Expr, index: usize) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { name, .. } => php_symbol_key(name) == "tag",
        _ => index == 5,
    }
}

/// Finds OpenSSL encrypt's tag argument across positional and reordered named calls.
fn openssl_encrypt_tag_arg(args: &[Expr]) -> Option<&Expr> {
    args.iter()
        .find(|arg| {
            matches!(
                &arg.kind,
                ExprKind::NamedArg { name, .. } if php_symbol_key(name) == "tag"
            )
        })
        .or_else(|| {
            args.get(5)
                .filter(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. }))
        })
}

/// Promotes a packed indexed-array local to an int-keyed hash when a KEY-PRESERVING sort mutates
/// it through its by-reference receiver.
///
/// php sorts with `zend_array_sort(Z_ARRVAL_P(array), <comparator>, renumber)`
/// (ext/standard/array.c). `sort()` and `usort()` pass `renumber = 1`; `natsort()` and
/// `natcasesort()` pass `0`, so only the iteration order moves and every key stays attached to its
/// own value — measured, `php -n -r '$n=["img12","img2"]; natsort($n); echo json_encode($n);'`
/// prints `{"1":"img2","0":"img12"}`. A packed array stores its keys implicitly as slot positions
/// `0..n-1` and has nowhere to put that permutation, so the receiver's STORAGE has to become a
/// hash; re-typing the local as `AssocArray<Int, T>` is what makes the lowering emit
/// `Op::ArrayToHash` for it and what makes every later read of the local — `foreach`,
/// `json_encode`, `$n[0]`, `count` — go through the hash view the runtime now holds. Which
/// receivers move is `crate::types::key_preserving_sort_promotes`, the SAME predicate the lowering
/// applies; splitting that decision in two is how a local ends up with the checker and the backend
/// compiling its reads against different storage.
///
/// This is the ARGUMENT-DEPENDENT counterpart of `ParamSpec::writes`: the written type is not a
/// fixed `TypeSpec` but a function of the argument's own type (the element type carries over), and
/// the parameter is in-out rather than write-only. `promote_indexed_local_for_element_unset` is the
/// same shape one construct over — `unset($a[$k])` also re-types a local from `Array(T)` to
/// `AssocArray` because php's own semantics leave the array unable to stay packed — and this
/// re-uses that shape rather than adding a second retyping mechanism to the registry.
///
/// A local that ALIASES someone else's storage — `$s = &$r`, a `&$a` parameter — is left alone.
/// Converting one rewrites the storage the alias points at while every OTHER name for it stays
/// compiled against the packed layout, which reads the hash header as elements: measured,
/// `$r = ["img12","img2"]; $s = &$r; natsort($s); json_encode($r)` printed `[5,0]`. The lowering
/// skips the same locals through `is_ref_bound_local`, so neither side promotes storage the other
/// would not.
fn promote_indexed_local_for_key_preserving_sort(
    builtin_name: &str,
    args: &[Expr],
    ref_bound: &std::collections::HashSet<String>,
    env: &mut TypeEnv,
) {
    let [arg] = args else {
        return;
    };
    let Some(name) = output_variable(arg) else {
        return;
    };
    if ref_bound.contains(name) {
        return;
    }
    let Some(PhpType::Array(elem_ty)) = env.get(name).cloned() else {
        return;
    };
    if !crate::types::key_preserving_sort_promotes(builtin_name, &elem_ty) {
        return;
    }
    env.insert(
        name.clone(),
        PhpType::AssocArray {
            key: Box::new(PhpType::Int),
            value: elem_ty,
        },
    );
}

/// Promotes a packed indexed-array local to an associative array when one of its elements is
/// removed via `unset($arr[$key])`.
///
/// PHP's `unset()` removes a key without renumbering the remaining elements, so the array can no
/// longer be a contiguous packed list (e.g. `unset([1,2,3][1])` leaves keys `0` and `2`). Re-typing
/// the local as `AssocArray<Int, T>` makes its literal build as a hash, so the element removal
/// lowers through `HashUnset`. Only plain `$var[$key]` targets on a currently-packed array are
/// affected; associative arrays, objects, and non-variable receivers are left unchanged.
fn promote_indexed_local_for_element_unset(arg: &Expr, env: &mut TypeEnv) {
    let ExprKind::ArrayAccess { array, index, .. } = &arg.kind else {
        return;
    };
    let ExprKind::Variable(name) = &array.kind else {
        return;
    };
    let Some(PhpType::Array(elem_ty)) = env.get(name).cloned() else {
        return;
    };
    let idx_ty = crate::types::array_keys::normalized_array_key_type(
        index,
        super::super::syntactic::infer_expr_type_syntactic(index),
    );
    let key_ty = if idx_ty == PhpType::Int {
        PhpType::Int
    } else {
        PhpType::Mixed
    };
    let value_ty = if *elem_ty == PhpType::Never {
        PhpType::Mixed
    } else {
        *elem_ty
    };
    env.insert(
        name.clone(),
        PhpType::AssocArray {
            key: Box::new(key_ty),
            value: Box::new(value_ty),
        },
    );
}
