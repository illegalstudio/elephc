//! Purpose:
//! Dispatches type checking for supported PHP builtin function families.
//! Centralizes builtin return inference, arity diagnostics, and target library requirements.
//!
//! Called from:
//! - `crate::types::checker::Checker::infer_type()` for function-call expressions.
//!
//! Key details:
//! - Builtin names must flow through the catalog so case-insensitive lookup and namespace fallback stay coherent.

pub(crate) mod arg_type_checks;
pub(crate) mod arrays;
mod callables;
pub(crate) use callables::callback_dummy_arg_for_type;
pub(super) use callables::is_callback_argument_placeholder;
pub(super) use callables::callback_args_have_opaque_placeholder;
pub(crate) mod catalog;
pub(crate) mod io;
mod language_constructs;
pub(crate) mod spl;

pub(crate) use arg_type_checks::{
    is_non_numeric_string_literal, reject_hooked_arg_type, reject_hooked_array_args_at_string_params,
};

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{PhpType, TypeEnv};

use super::Checker;

pub(crate) use catalog::{
    all_supported_builtin_function_names, canonical_builtin_function_name,
    is_php_visible_builtin_function_for_profile, is_php_visible_builtin_function_for_target,
    is_supported_builtin_function, php_only_hidden_builtin,
    supported_builtin_function_names_for_profile, supported_builtin_function_names_for_target,
};
#[cfg(test)]
pub(crate) use catalog::is_php_visible_builtin_function;
pub(crate) use callables::{
    array_element_type, array_filter_callback_arg_types, array_key_type, hash_view_of_exact_array,
    callback_supports_complex_descriptor_env, check_array_callback_builtin_call,
    check_array_walk_callback_builtin_call,
    check_call_user_func, check_call_user_func_array, check_forward_static_call,
    check_forward_static_call_array, check_function_exists,
    check_preg_replace_callback_first_class_call,
    contextual_callback_arg_positions,
    runtime_callable_array_type,
};

impl Checker {
    /// Records an external link library required on every target.
    pub(crate) fn require_builtin_library(&mut self, library: &str) {
        self.require_builtin_library_identity(library);
        if !self.runtime_bridge_libraries.iter().any(|lib| lib == library) {
            self.runtime_bridge_libraries.push(library.to_string());
        }
    }

    /// Records a link library whose call site may lower natively without its runtime.
    ///
    /// The library still joins the link plan, so `extension_loaded()` reports its PHP
    /// extension, but it is not listed as a bridge whose runtime this call reaches.
    pub(crate) fn require_builtin_library_identity(&mut self, library: &str) {
        if !self.required_libraries.iter().any(|lib| lib == library) {
            self.required_libraries.push(library.to_string());
        }
    }

    /// Records that a macOS target requires the given shared library.
    ///
    /// No-op on non-macOS targets. Used for libraries that live in libc on
    /// Linux (glibc/musl) but need explicit linkage on macOS — e.g. `iconv`.
    pub(crate) fn require_macos_builtin_library(&mut self, library: &str) {
        if self.target.platform == crate::codegen::platform::Platform::MacOS
            && !self.required_libraries.iter().any(|lib| lib == library)
        {
            self.required_libraries.push(library.to_string());
        }
    }

    /// Records the link requirements of a builtin reached through first-class callable syntax.
    ///
    /// A direct call records them while checking its arguments, but `iconv_strlen(...)`
    /// never takes that path even though the emitted callable wrapper references the same
    /// bridge entry points. A first-class callable has no arguments to inspect, so a
    /// source-dependent resolver is asked with an empty argument list, which is exactly
    /// the conservative branch every resolver already answers for a non-literal argument.
    pub(crate) fn require_first_class_callable_builtin_libraries(&mut self, name: &str) {
        let Some(def) = crate::builtins::registry::lookup(name) else {
            return;
        };
        let requirements = match def.spec.semantics.requirements {
            crate::builtins::semantics::BuiltinRequirements::Static(requirements) => {
                requirements.to_vec()
            }
            crate::builtins::semantics::BuiltinRequirements::Shared(resolve) => {
                resolve(&crate::builtins::semantics::BuiltinRequirementInput { args: &[] })
            }
        };
        for requirement in requirements {
            match requirement {
                crate::builtins::semantics::BuiltinRequirement::Bridge(library)
                | crate::builtins::semantics::BuiltinRequirement::SystemLibrary(library) => {
                    self.require_builtin_library(library);
                    self.record_callable_builtin_library(library);
                }
                crate::builtins::semantics::BuiltinRequirement::BridgeIdentity(library) => {
                    self.require_builtin_library_identity(library);
                    self.record_callable_builtin_library(library);
                }
                crate::builtins::semantics::BuiltinRequirement::MacOsLibrary(library) => {
                    self.require_macos_builtin_library(library);
                    self.record_callable_builtin_library(library);
                }
                crate::builtins::semantics::BuiltinRequirement::RuntimeFeature(_)
                | crate::builtins::semantics::BuiltinRequirement::PreludeHelper(_) => {}
            }
        }
    }

    /// Records a library a callable builtin reference requires, so dead-code pruning, whose
    /// usage scan sees only direct calls, never unlinks it.
    fn record_callable_builtin_library(&mut self, library: &str) {
        if !self.callable_builtin_libraries.iter().any(|lib| lib == library) {
            self.callable_builtin_libraries.push(library.to_string());
        }
    }

    /// Type-checks a PHP builtin function call, returning the inferred return type or `None` if unhandled.
    pub fn check_builtin(
        &mut self,
        name: &str,
        args: &[Expr],
        span: crate::span::Span,
        env: &TypeEnv,
    ) -> Result<Option<PhpType>, CompileError> {
        self.check_builtin_with_source_mode(name, args, span, env, self.semantic_source_mode, false)
    }

    /// Applies the public callable contract while evaluating arguments in their physical source mode.
    pub(crate) fn check_builtin_callable(
        &mut self, name: &str, args: &[Expr], span: crate::span::Span, env: &TypeEnv,
    ) -> Result<Option<PhpType>, CompileError> {
        self.check_builtin_with_source_mode(name, args, span, env, crate::source::SourceMode::Php, true)
    }

    /// Checks one builtin invocation without changing the source policy of argument expressions.
    fn check_builtin_with_source_mode(
        &mut self, name: &str, args: &[Expr], span: crate::span::Span, env: &TypeEnv,
        source_mode: crate::source::SourceMode, callable_boundary: bool,
    ) -> Result<Option<PhpType>, CompileError> {
        // `isset`/`unset` are lazy language constructs: their operands may be an
        // undeclared property routed to `__isset`/`__unset`, which must not be
        // eagerly inferred by argument normalization. Their handlers inspect the
        // raw operands directly.
        let builtin_key = crate::names::php_symbol_key(name.trim_start_matches('\\'));
        if self.target.is_ios() && crate::sysv_prelude::is_host_function(&builtin_key)
            && !self.has_function_decl_folded(name)
        {
            return Err(CompileError::new(span, &format!(
                "{name}() is host-only and unavailable on {}", self.target
            )));
        }
        // The declaration lookup scans every declared function, so it runs last: almost every
        // builtin is available on the target, which settles the condition without it.
        if crate::builtins::registry::lookup(name).is_some()
            && !catalog::builtin_is_available_for_target(name, self.target)
            && self.has_function_decl_folded(name)
        {
            return Ok(None);
        }
        // `--php-only` hides extension builtins entirely: the call must fall
        // through to user-function resolution and the standard undefined-function
        // diagnostics, mirroring PHP where these names do not exist. This must
        // run before argument normalization so the hidden builtin's signature is
        // never applied to the call.
        if catalog::php_only_hidden_builtin(&builtin_key) {
            return Ok(None);
        }
        // A compiler-only builtin named in PHP source is no builtin at all: fall through to
        // the undefined-function diagnostic (`Checker::can_name_function_at`).
        if span.is_from_source() && catalog::compiler_only_builtin(&builtin_key) {
            return Ok(None);
        }
        let is_lazy_construct = matches!(builtin_key.as_str(), "isset" | "unset");
        // CUF accepts named variadic entries, then checks them against the callback.
        // Its own callback parameter must still obey duplicate and ordering rules.
        // `forward_static_call()` shares its callback handling but not this: php-src refuses
        // its unknown named parameters, which the builtin planner reports.
        let forwards_callback_names = builtin_key == "call_user_func";
        let normalized_args;
        let mut builtin_arg_plan = None;
        let args = if let Some(sig) =
            (!is_lazy_construct).then(|| crate::types::builtin_call_sig_with_semantics(name, self.semantic_profile, source_mode)).flatten()
        {
            normalized_args = if forwards_callback_names {
                self.normalize_named_call_args(&sig, args, span, &format!("Builtin '{}'", name), env)?
            } else {
                let plan = self.plan_builtin_call_args(
                    &sig,
                    args,
                    span,
                    &format!("Builtin '{}'", name),
                    env,
                )?;
                let normalized = plan.normalized_args();
                builtin_arg_plan = Some(plan);
                normalized
            };
            normalized_args.as_slice()
        } else {
            args
        };
        // The source planner keeps indexed unpacks visible for runtime checks.
        // Builtin signatures count literal unpacked values instead of containers,
        // but only after the planner has validated ordering and named arguments.
        let static_positional_args = (!is_lazy_construct)
            .then(|| crate::types::call_args::expand_planned_positional_spreads(args, self.semantic_profile))
            .flatten();
        let args = static_positional_args.as_deref().unwrap_or(args);
        let mut spread_type_error = None;
        let profile = self.semantic_profile;
        let indexed_spread_args = (!is_lazy_construct && !forwards_callback_names
            && crate::types::builtin_call_sig_with_semantics(name, self.semantic_profile, source_mode)
                .is_some_and(|sig| !sig.ref_params.iter().any(|by_ref| *by_ref)))
            .then(|| crate::types::call_args::coalesce_planned_indexed_spreads(args, |source| {
                match self.infer_type(source, env) {
                    Ok(ty) => matches!(ty.codegen_repr(), PhpType::Array(_)),
                    Err(error) => { spread_type_error = Some(error); false }
                }
            }, profile))
            .flatten();
        if let Some(error) = spread_type_error {
            return Err(error);
        }
        let args = indexed_spread_args.as_deref().unwrap_or(args);

        if name == "eval" {
            // eval is not registry-backed, and argument normalization tolerates
            // zero-arg calls (trailing defaults are trimmed), so arity must be
            // enforced here before the fast-path return.
            if args.len() != 1 {
                return Err(CompileError::new(span, "eval() takes exactly 1 argument"));
            }
            // The magician archive contains the encoding-aware `mb_strlen()` implementation;
            // macOS exposes iconv through a separate system library while Linux keeps it in libc.
            self.require_macos_builtin_library("iconv");
            // Eval can select any generated method or constructor by a runtime string. Magician
            // collects every source variadic in a boxed-Mixed array, so the native frame must use
            // that same storage even when PHP declared a narrower element type. The declaration's
            // type expression remains authoritative for per-element coercion and Reflection.
            self.promote_eval_native_variadic_containers()?;
            self.infer_type(&args[0], env)?;
            self.record_eval_binding_contracts(env, span);
            return Ok(Some(PhpType::Mixed));
        }

        // Registry-backed builtins use their spec for arity, requirements,
        // validation, and result typing. Only compiler-resident language
        // constructs continue below this branch.
        if let Some(def) = crate::builtins::registry::lookup(name) {
            // An unpack contributes its runtime entries, not one argument. Shared
            // validators accept unknown argument types and leave dynamic bounds to
            // EIR binding. Mbstring checker hooks also accept dynamic spreads;
            // other legacy hooks still require their fixed AST shape.
            let runtime_arity = builtin_arg_plan.as_ref().is_some_and(|plan| plan.has_spread_args())
                || args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_)));
            let runtime_arity = runtime_arity
                && (builtin_key.starts_with("mb_")
                    || !matches!(
                        def.spec.semantics.validation,
                        crate::builtins::semantics::BuiltinValidation::CheckerHook { .. }
                    ));
            if !runtime_arity {
                crate::builtins::registry::check_arity(name, args.len(), span)?;
            }
            if !catalog::builtin_is_available_for_target(name, self.target) {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "{}() is not available for the {} target",
                        def.name, self.target
                    ),
                ));
            }
            // A later flow join can require descriptor dispatch even for a known builtin.
            // Prepare that wrapper's reference ABI before contextual specialization returns.
            let callable_ref_sig = callable_boundary.then(||
                crate::types::first_class_callable_builtin_sig_with_semantics(name, self.semantic_profile))
                .flatten();
            // One authority for every builtin that declares a by-reference parameter. Several
            // builtins used to hand-roll this check, which is a catalogue: the ones nobody
            // wrote it for silently accepted a literal and ran, where PHP raises an Error.
            for (index, arg) in args.iter().enumerate() {
                if !def.ref_params.get(index).copied().unwrap_or(false) {
                    continue;
                }
                if matches!(
                    builtin_arg_plan
                        .as_ref()
                        .and_then(|plan| plan.regular_args.get(index)),
                    Some(crate::types::call_args::PlannedRegularArg::Default(_))
                ) {
                    continue;
                }
                // `sort($a)`, `preg_match(..., $m)` and friends reach this local through its
                // storage, so the local is never kill/retype eligible in this body. Registry
                // builtins do not retain the cell, so this deliberately leaves the narrower
                // non-builtin alias set unchanged.
                //
                // Recorded BEFORE the spread bail-out below, not after it. `sort(...$args)` hands
                // the callee the very same by-reference parameter, so `$args` is aliased just as
                // surely; only the LVALUE-SHAPE diagnostic underneath has nothing to say about a
                // spread, which is what that bail-out is for.
                let can_widen_local = self.by_ref_argument_can_widen_local_to_mixed(arg)
                    || self.boxed_reference_promotion_pending(arg, span);
                self.record_builtin_reference_alias_root(arg);
                if matches!(arg.kind, ExprKind::Spread(_)) {
                    continue;
                }
                if self.is_builtin_by_ref_argument_lvalue(arg) {
                    let boxed_callable_expected = callable_ref_sig.as_ref()
                        .and_then(|sig| sig.params.get(index)).map(|(_, ty)| ty)
                        .filter(|ty| crate::types::uses_boxed_reference_payload(ty));
                    if crate::semantics::conversions::checked_casts(self.semantic_profile, source_mode)
                        && matches!(def.spec.semantics.callable,
                            crate::builtins::semantics::BuiltinCallablePolicy::Prepared(_))
                        && def.params.get(index).is_some_and(|(_, ty)| *ty == PhpType::Mixed)
                    {
                        self.promote_live_property_reference_argument(arg, env)?;
                    }
                    if matches!(
                        def.spec.semantics.lowering,
                        crate::builtins::semantics::BuiltinLowering::Runtime(
                            crate::ir::RuntimeCallTarget::Function(crate::ir::RuntimeFnId::ArrayUnshift)
                        )
                    ) {
                        self.promote_array_property_reference_slot(arg, env, true)?;
                    }
                    // A mixed reference can replace a guarded value and require a wider cell.
                    // Publish the same storage transition as an ordinary mixed-reference call.
                    if boxed_callable_expected.is_some() || (def.params.get(index).is_some_and(|(_, ty)| *ty == PhpType::Mixed)
                        && self.guarded_local_storage_type(arg, env)
                            .is_some_and(|storage| !Self::is_raw_non_null_contract(storage)))
                    {
                        let actual = self.infer_type(arg, env)?;
                        let output = if def.spec.semantics.preserves_array_reference(index)
                            && (actual.is_php_array()
                                || matches!(actual, PhpType::Array(_) | PhpType::AssocArray { .. }))
                        {
                            PhpType::php_array()
                        } else if let Some(expected) = boxed_callable_expected {
                            expected.clone()
                        } else {
                            PhpType::Mixed
                        };
                        self.require_boxed_by_ref_storage(
                            &output, &actual, arg, env, can_widen_local, false,
                            &format!("Builtin '{}'", name),
                            false,
                        )?;
                        self.record_boxed_reference_output(arg, &output, &actual, span, env, false)?;
                    }
                    if let Some((_, param_ty)) = def.params.get(index) {
                        self.widen_untyped_builtin_ref_property(arg, param_ty, env)?;
                    }
                    continue;
                }
                let param_name = def
                    .params
                    .get(index)
                    .map(|(param_name, _)| param_name.as_str())
                    .unwrap_or("arg");
                return Err(CompileError::new(
                    arg.span,
                    &format!(
                        "{}(): Argument #{} (${}) could not be passed by reference",
                        name,
                        index + 1,
                        param_name
                    ),
                ));
            }
            let requirement_input = crate::builtins::semantics::BuiltinRequirementInput {
                args,
            };
            let requirements = match def.spec.semantics.requirements {
                crate::builtins::semantics::BuiltinRequirements::Static(requirements) => {
                    requirements.to_vec()
                }
                crate::builtins::semantics::BuiltinRequirements::Shared(resolve) => {
                    resolve(&requirement_input)
                }
            };
            for requirement in requirements {
                match requirement {
                    crate::builtins::semantics::BuiltinRequirement::Bridge(library)
                    | crate::builtins::semantics::BuiltinRequirement::SystemLibrary(library) => {
                        self.require_builtin_library(library);
                    }
                    crate::builtins::semantics::BuiltinRequirement::BridgeIdentity(library) => {
                        self.require_builtin_library_identity(library);
                    }
                    crate::builtins::semantics::BuiltinRequirement::MacOsLibrary(library) => {
                        self.require_macos_builtin_library(library);
                    }
                    crate::builtins::semantics::BuiltinRequirement::RuntimeFeature(_)
                    | crate::builtins::semantics::BuiltinRequirement::PreludeHelper(_) => {}
                }
            }
            if !matches!(
                def.spec.semantics.validation,
                crate::builtins::semantics::BuiltinValidation::CheckerHook { .. }
            ) {
                let mut arg_types = Vec::with_capacity(args.len());
                for (index, arg) in args.iter().enumerate() {
                    // A never-declared variable at a by-reference parameter is created by the
                    // binding; reading it here would report `Undefined variable` before the
                    // callee can write it. Registry builtins whose pass-by-reference surface is
                    // provided by a synthetic prelude declaration (the Intl object entry points)
                    // hit this path instead of the shared user-call validator.
                    let undefined_by_ref = def.ref_params.get(index).copied().unwrap_or(false)
                        && !matches!(
                            builtin_arg_plan
                                .as_ref()
                                .and_then(|plan| plan.regular_args.get(index)),
                            Some(crate::types::call_args::PlannedRegularArg::Default(_))
                        )
                        && matches!(&arg.kind, ExprKind::Variable(name) if !env.contains_key(name));
                    if undefined_by_ref {
                        let expected = def
                            .params
                            .get(index)
                            .map(|(_, ty)| ty.clone())
                            .unwrap_or(PhpType::Mixed);
                        self.record_undefined_by_ref_argument(arg, &expected, span);
                        arg_types.push(expected);
                        continue;
                    }
                    let ty = self.infer_type(arg, env)?;
                    if let Some(expected) = crate::builtins::input_contracts::parameter_type(def, index) {
                        self.require_noncoercive_value_type(&expected, &ty, source_mode, arg.span, name)?;
                    }
                    arg_types.push(ty);
                }
                reject_array_at_string_param(name, &def.params, def.variadic.is_some(), args, &arg_types)?;
                let semantic_input = crate::builtins::semantics::BuiltinSemanticInput {
                    semantic_profile: self.semantic_profile,
                    source_mode,
                    name: &builtin_key,
                    args,
                    arg_types: &arg_types,
                    span,
                };
                if let crate::builtins::semantics::BuiltinValidation::Shared(validate) =
                    def.spec.semantics.validation
                {
                    validate(&semantic_input)?;
                }
                if let crate::builtins::semantics::BuiltinValidation::MixedInputs(resolve) =
                    def.spec.semantics.validation
                {
                    for (index, expected) in resolve(&semantic_input) {
                        let (Some(actual), Some(argument)) = (arg_types.get(index), args.get(index)) else { continue; };
                        let actual = if matches!(argument.kind, ExprKind::Spread(_)) { &PhpType::Mixed } else { actual };
                        self.require_mixed_value_type(&expected, actual, source_mode, argument.span, name)?;
                    }
                }
                if let crate::builtins::semantics::BuiltinValidation::ExplicitNumericCast(target) = def.spec.semantics.validation {
                    let cast = match target {
                        elephc_semantics::numeric_cast::NumericCastTarget::Int => crate::parser::ast::CastType::Int,
                        elephc_semantics::numeric_cast::NumericCastTarget::Float => crate::parser::ast::CastType::Float,
                    };
                    if let Some(ty) = arg_types.first() { self.validate_explicit_numeric_cast(source_mode, &cast, ty, span)?; }
                    if crate::semantics::conversions::checked_casts(self.semantic_profile, source_mode)
                        && target == elephc_semantics::numeric_cast::NumericCastTarget::Int
                        && arg_types.first() == Some(&PhpType::Str) {
                        if let Some(Expr { kind: ExprKind::IntLiteral(base), .. }) = args.get(1) {
                            elephc_semantics::integer_cast_base::validate_integer_cast_base(*base)
                                .map_err(|failure| CompileError::new(span, failure.message()))?;
                        }
                    }
                }
                let ret = match def.spec.semantics.result_type {
                    crate::builtins::semantics::BuiltinResultType::Declared => {
                        def.return_type.clone()
                    }
                    crate::builtins::semantics::BuiltinResultType::Shared(resolve) => {
                        resolve(&semantic_input)
                    }
                    crate::builtins::semantics::BuiltinResultType::Checked => {
                        return Err(CompileError::new(
                            span,
                            "shared builtin validation must define a shared or declared result type",
                        ));
                    }
                };
                return Ok(Some(ret));
            }
            // Infer argument types unconditionally so that type-environment side effects
            // (variable narrowing, undefined-variable diagnostics, etc.) fire for every
            // registry builtin — including pure-data builtins that have no check hook.
            // Check hooks may still inspect inferred types; they should not call
            // infer_type again on the same args to avoid redundant inference.
            //
            // Exception: lazy checker hooks skip pre-inference so the hook can
            // control argument inference order (e.g., to supply object-element type hints
            // to an unannotated closure before `infer_type` is called on it). These hooks
            // are responsible for calling `infer_type` on each argument themselves.
            let crate::builtins::semantics::BuiltinValidation::CheckerHook {
                check,
                lazy,
            } = def.spec.semantics.validation
            else {
                unreachable!("non-checker builtin returned from semantic validation branch");
            };
            if !lazy {
                // A contextual callback position is deliberately left to the hook, which
                // types the closure's unannotated parameters from the array element/key
                // before checking its body. Pre-inferring it here would check that body
                // once against the unhinted parameter fallback and reject valid PHP.
                let contextual = contextual_callback_arg_positions(name);
                for (idx, arg) in args.iter().enumerate() {
                    if contextual.contains(&idx) {
                        continue;
                    }
                    let ty = self.infer_type(arg, env)?;
                    if let Some(input) = def.spec.semantics.array_key_input.filter(|input| input.argument() == idx) {
                        input.validate_type(self.semantic_profile, &ty, arg.span)?;
                    }
                    if let Some(expected) = crate::builtins::input_contracts::parameter_type(def, idx) {
                        self.require_noncoercive_value_type(&expected, &ty, source_mode, arg.span, name)?;
                    }
                }
            }
            let mut cx = crate::builtins::spec::BuiltinCheckCtx {
                checker: self,
                source_mode,
                name,
                args,
                argument_plan: builtin_arg_plan.as_ref(),
                span,
                env,
            };
            let ret = check(&mut cx)?;
            return Ok(Some(ret));
        }

        if matches!(builtin_key.as_str(), "exit" | "die" | "empty" | "unset" | "isset") {
            return language_constructs::check(self, &builtin_key, args, span, env).map(Some);
        }
        Ok(None)
    }
}

/// Refuses a statically-known ARRAY at a builtin parameter declared `string`.
///
/// A builtin with no checker hook is validated for arity only, and its arguments then meet their
/// parameters in the IR, where `string <- mixed` is a runtime cast. A bare `array` declaration is
/// `array<mixed>|array<mixed, mixed>`, whose codegen form is `mixed`, so it took that cast and
/// became the string "Array": `str_replace($a, "z", "xyx")` returned `xyx`, searching for "Array",
/// silently. php throws `TypeError` for an array at a string parameter, and a typed `array<int>` was
/// already refused further down; this gives the bare declaration the same answer, at compile time,
/// in php's own words.
///
/// Some of these builtins accept `array|string` in php-src (`str_replace`, `substr_replace`,
/// `preg_replace`) where elephc's contract narrows the parameter to `string`. For those this is the
/// honest refusal of a form elephc does not implement, instead of a wrong answer.
pub(super) fn reject_array_at_string_param(
    name: &str,
    params: &[(String, PhpType)],
    variadic: bool,
    args: &[Expr],
    arg_types: &[PhpType],
) -> Result<(), CompileError> {
    let fixed = if variadic { params.len().saturating_sub(1) } else { params.len() };
    for (index, (arg, ty)) in args.iter().zip(arg_types).enumerate() {
        // A named argument reaches the same parameter by name, and php numbers it by that
        // parameter's position; a spread's targets are unknown until it is unpacked.
        let index = match &arg.kind {
            ExprKind::Spread(_) => return Ok(()),
            ExprKind::NamedArg { name: written, .. } => {
                match params[..fixed].iter().position(|(param, _)| param == written) {
                    Some(position) => position,
                    None => continue,
                }
            }
            _ if index >= fixed => break,
            _ => index,
        };
        let (param, param_ty) = &params[index];
        let is_array = ty.is_php_array()
            || matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. });
        if *param_ty == PhpType::Str && is_array {
            return Err(CompileError::new(
                arg.span,
                &format!(
                    "{}(): Argument #{} (${}) must be of type string, array given",
                    name,
                    index + 1,
                    param
                ),
            ));
        }
    }
    Ok(())
}
