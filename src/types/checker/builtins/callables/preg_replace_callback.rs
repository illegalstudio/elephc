//! Purpose:
//! Type-checks the PHP `preg_replace_callback()` builtin.
//! Provides contextual typing for callback `$matches` arrays before closure body inference.
//!
//! Called from:
//! - `crate::builtins::callables::preg_replace_callback` (the builtin registry home) and
//!   `crate::types::checker::builtins::callables::check_preg_replace_callback_first_class_call`.
//!
//! Key details:
//! - Untyped callback parameters must infer as `array<string>` so `$matches[0]`
//!   and capture-group accesses are accepted before runtime callback emission.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::{check_callback_builtin_call, BuiltinResult};
use super::super::super::Checker;

/// Builds a synthetic `[""]` array literal expression representing the contextual
/// type hint for `$matches` in `preg_replace_callback` callbacks.
///
/// The empty-string element signals to the type checker that the closure's
/// first parameter should be typed as `array<string>`, enabling safe access
/// to `$matches[0]` and named capture groups before runtime.
fn matches_arg(span: crate::span::Span) -> Expr {
    Expr::new(
        ExprKind::ArrayLiteral(vec![Expr::new(ExprKind::StringLiteral(String::new()), span)]),
        span,
    )
}

/// Returns the PHP type `array<string>` representing the contextual type of the
/// `$matches` parameter in `preg_replace_callback` callbacks.
///
/// This is the type injected into the closure's first parameter when no explicit
/// type hint is given, enabling type-safe access to match groups at analysis time.
fn matches_type(flags: Option<&Expr>) -> PhpType {
    crate::types::preg_constants::replacement_callback_matches_type(flags)
}

/// Builds a `FunctionSig` for a closure with contextual argument type hints injected.
///
/// For each closure parameter:
/// - If a type annotation is present, validates compatibility with the contextual type
///   and specializes generic array hints accordingly.
/// - If no annotation is present, uses the contextual type when available, otherwise
///   falls back to `Int` for the environment and `Mixed` for the signature.
///
/// Also resolves the closure's return type against its body and validates any `use()`
/// variables. Returns `Ok(None)` if `callback` is not a `Closure` expression.
fn contextual_closure_sig(
    checker: &mut Checker,
    callback: &Expr,
    contextual_arg_types: &[PhpType],
    env: &TypeEnv,
) -> Result<Option<FunctionSig>, CompileError> {
    let ExprKind::Closure {
        params,
        variadic,
        variadic_by_ref,
        return_type,
        body,
        captures,
        ..
    } = &callback.kind
    else {
        return Ok(None);
    };

    for cap in captures {
        if !env.contains_key(cap) {
            return Err(CompileError::new(
                callback.span,
                &format!("Undefined variable in use(): ${}", cap),
            ));
        }
    }

    let mut closure_env = env.clone();
    let mut param_types = Vec::new();
    let mut param_type_exprs = Vec::new();
    let mut defaults = Vec::new();
    let mut ref_params = Vec::new();
    let mut declared_params = Vec::new();

    for (idx, (name, type_ann, default, is_ref)) in params.iter().enumerate() {
        let contextual_ty = contextual_arg_types.get(idx);
        let (env_ty, sig_ty, declared) = match type_ann {
            Some(type_ann) => {
                let declared_ty = checker.resolve_declared_param_type_hint(
                    type_ann,
                    callback.span,
                    &format!("Closure parameter ${}", name),
                )?;
                checker.validate_resolved_declared_default_type(
                    &declared_ty,
                    default.as_ref(),
                    callback.span,
                    &format!("Closure parameter ${}", name),
                )?;
                if let Some(actual_ty) = contextual_ty {
                    checker.require_compatible_arg_type(
                        &declared_ty,
                        actual_ty,
                        callback.span,
                        &format!("Closure parameter ${}", name),
                    )?;
                    let specialized_ty =
                        Checker::specialize_generic_array_param_hint(&declared_ty, actual_ty);
                    (specialized_ty.clone(), specialized_ty, true)
                } else {
                    (declared_ty.clone(), declared_ty, true)
                }
            }
            None => contextual_ty
                .cloned()
                .map(|ty| (ty.clone(), ty, false))
                .unwrap_or((PhpType::Int, PhpType::Mixed, false)),
        };

        closure_env.insert(name.clone(), env_ty);
        param_types.push((name.clone(), sig_ty));
        param_type_exprs.push(type_ann.clone());
        defaults.push(default.clone());
        ref_params.push(*is_ref);
        declared_params.push(declared);
    }

    if let Some(name) = variadic {
        closure_env.insert(name.clone(), PhpType::Array(Box::new(PhpType::Int)));
        param_types.push((name.clone(), PhpType::Array(Box::new(PhpType::Mixed))));
        param_type_exprs.push(None);
        defaults.push(None);
        ref_params.push(*variadic_by_ref);
        declared_params.push(false);
    }

    let (return_type, declared_return) =
        checker.resolve_closure_return_type(body, return_type, callback.span, &closure_env)?;
    Ok(Some(FunctionSig {
        params: param_types,
        param_type_exprs,
        param_attributes: Vec::new(),
        defaults,
        return_type,
        declared_return,
        by_ref_return: false,
        ref_params,
        declared_params,
        is_generator: false,
        variadic: variadic.clone(),
        deprecation: None,
    }))
}

/// Type-checks a call to PHP `preg_replace_callback(pattern, callback, subject)`.
///
/// Validates exactly 3 arguments, infers types for the pattern and subject
/// expressions, synthesizes an `array<string>` type for the `$matches` callback
/// parameter, and delegates to `check_known_callable_call` to verify the closure
/// signature. Returns `PhpType::Str` on success.
pub(crate) fn check(
    checker: &mut Checker,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> BuiltinResult {
    if args.len() < 3 || args.len() > 6 {
        return Err(CompileError::new(
            span,
            "preg_replace_callback() takes 3 to 6 arguments",
        ));
    }

    checker.infer_type(&args[0], env)?;
    checker.infer_type(&args[2], env)?;
    check_callback(checker, &args[1], span, env, args.get(5))?;
    Ok(Some(PhpType::Str))
}

fn check_callback(
    checker: &mut Checker,
    callback: &Expr,
    span: crate::span::Span,
    env: &TypeEnv,
    flags: Option<&Expr>,
) -> Result<(), CompileError> {
    let matches_ty = matches_type(flags);
    let specialize_named =
        crate::types::preg_constants::replacement_callback_flags_may_mix(flags);
    check_callback_with_matches_type(
        checker,
        callback,
        span,
        env,
        &matches_ty,
        specialize_named,
    )
}

/// Checks a callback-array callback with the Mixed layout used by the PHP prelude.
fn check_array_callback(
    checker: &mut Checker,
    callback: &Expr,
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<(), CompileError> {
    check_callback_with_matches_type(
        checker,
        callback,
        span,
        env,
        &PhpType::Array(Box::new(PhpType::Mixed)),
        true,
    )
}

/// Validates a callback after selecting its visible match-array representation.
fn check_callback_with_matches_type(
    checker: &mut Checker,
    callback: &Expr,
    span: crate::span::Span,
    env: &TypeEnv,
    matches_ty: &PhpType,
    specialize_named: bool,
) -> Result<(), CompileError> {
    let callback_args = vec![matches_arg(span)];
    if let Some(sig) = contextual_closure_sig(checker, callback, &[matches_ty.clone()], env)? {
        checker.check_known_callable_call(
            &sig,
            &callback_args,
            span,
            env,
            "preg_replace_callback() callback",
        )?;
        return Ok(());
    }

    if specialize_named {
        specialize_named_callback(checker, callback, span, matches_ty)?;
    }
    check_callback_builtin_call(
        checker,
        callback,
        &callback_args,
        span,
        env,
        "preg_replace_callback() callback",
    )?;
    Ok(())
}

/// Resolves a named callback body with the selected match-array layout.
fn specialize_named_callback(
    checker: &mut Checker,
    callback: &Expr,
    span: crate::span::Span,
    matches_ty: &PhpType,
) -> Result<(), CompileError> {
    let ExprKind::StringLiteral(callback_name) = &callback.kind else {
        return Ok(());
    };
    let Some(name) = checker.canonical_function_name_folded(callback_name) else {
        return Ok(());
    };
    let Some(decl) = checker.fn_decls.get(&name).cloned() else {
        return Ok(());
    };
    let Some(type_ann) = decl.param_types.first().and_then(|ty| ty.as_ref()) else {
        return Ok(());
    };
    let declared_ty = checker.resolve_declared_param_type_hint(
        type_ann,
        span,
        &format!("Function '{}' parameter", name),
    )?;
    if !Checker::is_generic_array_hint(&declared_ty) {
        return Ok(());
    }
    let mut param_types = match checker.functions.get(&name) {
        Some(sig) => sig.params.clone(),
        None => checker.initial_function_param_types(&name, &decl)?,
    };
    let Some((_, first_param_ty)) = param_types.first_mut() else {
        return Ok(());
    };
    *first_param_ty = matches_ty.clone();
    checker.resolve_function_signature(&name, &decl, param_types)?;
    Ok(())
}

/// Validates dynamic and literal callback-array calls and returns their boxed result type.
pub(crate) fn check_array(
    checker: &mut Checker,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> BuiltinResult {
    if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        for arg in args {
            checker.infer_type(arg, env)?;
        }
        return Ok(Some(PhpType::Mixed));
    }
    if !(2..=5).contains(&args.len()) {
        return Err(CompileError::new(
            span,
            "preg_replace_callback_array() takes 2 to 5 arguments",
        ));
    }
    let subject_ty = checker.infer_type(&args[1], env)?;
    if !matches!(
        subject_ty,
        PhpType::Str
            | PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Mixed
            | PhpType::Union(_)
    ) {
        return Err(CompileError::new(
            args[1].span,
            "preg_replace_callback_array() subject must be of type array|string",
        ));
    }
    match &args[0].kind {
        ExprKind::ArrayLiteral(items) => {
            for callback in items {
                checker.infer_type(callback, env)?;
            }
        }
        ExprKind::ArrayLiteralAssoc(pairs) => {
            for (pattern, callback) in pairs {
                if matches!(pattern.kind, ExprKind::StringLiteral(_))
                    && matches!(
                        callback.kind,
                        ExprKind::StringLiteral(_) | ExprKind::Closure { .. }
                    )
                {
                    check_array_callback(checker, callback, span, env)?;
                } else {
                    checker.infer_type(pattern, env)?;
                    checker.infer_type(callback, env)?;
                }
            }
        }
        _ => {
            let patterns_ty = checker.infer_type(&args[0], env)?;
            if !matches!(
                patterns_ty,
                PhpType::Array(_)
                    | PhpType::AssocArray { .. }
                    | PhpType::Mixed
                    | PhpType::Union(_)
            ) {
                return Err(CompileError::new(
                    args[0].span,
                    "preg_replace_callback_array() pattern map must be of type array",
                ));
            }
        }
    }
    for index in [3, 5] {
        if let Some(arg) = args.get(index) {
            checker.infer_type(arg, env)?;
        }
    }
    Ok(Some(PhpType::Mixed))
}
