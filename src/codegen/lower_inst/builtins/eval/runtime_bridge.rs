//! Purpose:
//! Registers compiled runtime builtins with eval through the native-function catalog.
//!
//! Called from:
//! - The eval catalog registration in `context_registration`.
//!
//! Key details:
//! - Magician has no implementation of its own for these builtins. The names come from
//!   `elephc_builtin_contract::eval_runtime_bridge_names()`, and each one is registered with
//!   the callable wrapper a compiled program uses when the builtin is called through a
//!   callable, so eval and compiled code run the same runtime routine.
//! - The wrapper signature is the first-class-callable one, so a builtin that narrows its
//!   callable form (see `RuntimeFnId::refine_runtime_callable_wrapper_sig`) exposes the same
//!   narrowed parameter list inside eval.
//! - Registrations are internal functions: eval reports them like PHP's own builtins.
//! - Nullable scalar parameters keep `null` in the bound signature; see
//!   `restore_contract_nullability`.

use super::*;
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;

/// Collects the runtime-bridge builtins this module can expose to eval.
///
/// A name is skipped only when the program declares a function with that name, which is
/// possible for a namespaced prelude helper but never for a PHP-visible global builtin.
pub(super) fn eval_runtime_bridge_registrations(
    ctx: &FunctionContext<'_>,
) -> Vec<EvalNativeFunctionRegistration> {
    elephc_builtin_contract::eval_runtime_bridge_names()
        .iter()
        .filter(|name| {
            !ctx.module
                .functions
                .iter()
                .any(|function| php_symbol_key(&function.name) == **name)
        })
        .filter_map(|name| {
            let signature = eval_runtime_bridge_signature(name)?;
            let bridge_supported = signature
                .params
                .iter()
                .zip(&signature.ref_params)
                .all(|((_, ty), by_ref)| !by_ref || eval_native_function_ref_param_supported(ty));
            Some(EvalNativeFunctionRegistration {
                name: (*name).to_string(),
                signature,
                bridge_supported,
                is_internal: true,
                runtime_builtin: true,
            })
        })
        .chain(eval_host_stream_registrations())
        .collect()
}

/// Collects the runtime routines eval calls for the program's directory and transformed
/// streams, under names PHP code cannot collide with.
fn eval_host_stream_registrations() -> impl Iterator<Item = EvalNativeFunctionRegistration> {
    elephc_builtin_contract::eval_host_stream_names()
        .iter()
        .filter_map(|name| {
            let mut signature = eval_runtime_bridge_signature(name)?;
            narrow_host_stream_signature(name, &mut signature);
            let bridge_supported = signature.ref_params.iter().all(|by_ref| !by_ref);
            Some(EvalNativeFunctionRegistration {
                name: elephc_builtin_contract::eval_host_stream_entry_name(name),
                signature,
                bridge_supported,
                is_internal: true,
                runtime_builtin: true,
            })
        })
}

/// Gives a routine that lowers from a single storage shape that shape.
fn narrow_host_stream_signature(name: &str, signature: &mut FunctionSig) {
    match name {
        // The metadata routine answers a hash, which the invoker has to box as an array.
        "stream_get_meta_data" => {
            signature.return_type = PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Mixed),
            };
        }
        // The reader takes an integer length, and PHP reads everything for -1 as for null.
        "stream_get_contents" => {
            if let Some((_, ty)) = signature.params.get_mut(1) {
                *ty = PhpType::Int;
            }
            if let Some(default) = signature.defaults.get_mut(1) {
                *default = Some(Expr::new(ExprKind::IntLiteral(-1), Span::dummy()));
            }
        }
        _ => {}
    }
}

/// Returns the callable wrapper signature eval binds for one runtime-bridge builtin.
pub(super) fn eval_runtime_bridge_signature(name: &str) -> Option<FunctionSig> {
    let sig = crate::types::first_class_callable_builtin_sig(name)?;
    let mut sig = crate::codegen::lower_inst::runtime_builtin_wrapper_sig(
        name,
        &crate::types::callable_wrapper_sig(&sig),
    );
    restore_contract_nullability(name, &mut sig);
    Some(sig)
}

/// Restores the `?T` nullability the registry signature drops from scalar parameters.
///
/// The registry converts a contract `?int` to `int`, because a compiled call site passes the
/// operand's own type to the lowering. Eval binds against this signature instead: with `int`
/// it would coerce an explicit or defaulted `null` to `0` before the wrapper ever saw it, so
/// `strspn($s, $mask)` would measure a zero-length segment. Keeping `null` in the type lets the
/// wrapper hand the lowering the same nullable operand a compiled `?int` variable is.
fn restore_contract_nullability(name: &str, sig: &mut FunctionSig) {
    let Some(contract) = elephc_builtin_contract::lookup(name) else {
        return;
    };
    for (param, (_, ty)) in contract.params.iter().zip(sig.params.iter_mut()) {
        if matches!(param.ty, elephc_builtin_contract::TypeSpec::Nullable(_))
            && matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
        {
            *ty = PhpType::Union(vec![ty.clone(), PhpType::Void]);
        }
    }
}

/// Emits the wrapper entry and the eval-safe descriptor invoker for one bridged builtin.
///
/// Returns `(entry_label, invoker_label)`. The entry is the shared callable wrapper, cached
/// per name and signature, so a program that also uses the builtin as a callable emits it once.
/// A builtin deprecated under the selected profile gets a wrapper that does not raise the
/// deprecation, which Magician reports itself before it binds the arguments.
pub(super) fn emit_eval_runtime_bridge_entry(
    ctx: &mut FunctionContext<'_>,
    registration: &EvalNativeFunctionRegistration,
) -> Result<(String, String)> {
    // A host-stream routine is registered under its reserved catalog name; the wrapper
    // itself is the builtin's.
    let builtin = elephc_builtin_contract::eval_host_stream_builtin_name(&registration.name)
        .unwrap_or(&registration.name);
    let entry_label = crate::codegen::lower_inst::emit_eval_bridge_builtin_wrapper_inline(
        ctx,
        builtin,
        &registration.signature,
        false,
    )?;
    let sig = &registration.signature;
    ctx.shared.callable_argument_normalizer |=
        crate::codegen::runtime_callable_invoker::needs_callable_argument_normalizer(sig);
    let label = ctx.next_global_label("eval_builtin_invoker");
    let captures: [(String, PhpType, bool); 0] = [];
    let defaults =
        crate::codegen::runtime_callable_invoker::resolve_invoker_defaults(ctx.module, None, sig);
    let invoker = RuntimeCallableInvoker {
        mbstring_operation: None,
        mbstring_variable_ref_warnings: false,
        label: &label,
        sig,
        captures: &captures,
        // A transform that persists its result must not be copied again by the invoker.
        owns_string_return: sig.return_type.codegen_repr() == PhpType::Str
            && crate::codegen::lower_inst::builtin_returns_owned_string(builtin),
        php_return_status: true,
        defaults: &defaults,
        scalar_guards: None,
    };
    // See `Emitter::begin_out_of_line` for the branch-range failure that splicing caused.
    let scope = ctx.emitter.begin_out_of_line();
    crate::codegen::runtime_callable_invoker::emit_runtime_callable_invoker_with_exception_boundary(
        ctx.emitter,
        ctx.data,
        &invoker,
    );
    ctx.emitter.end_out_of_line(scope);
    Ok((entry_label, label))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies every contract-listed bridge builtin has a wrapper signature eval can bind.
    ///
    /// A name without one would be dropped from the registration silently and reach eval
    /// as an undefined function.
    #[test]
    fn every_runtime_bridge_builtin_has_a_wrapper_signature() {
        for name in elephc_builtin_contract::eval_runtime_bridge_names() {
            let sig = eval_runtime_bridge_signature(name)
                .unwrap_or_else(|| panic!("{name} has no callable wrapper signature"));
            assert_eq!(sig.params.len(), sig.ref_params.len(), "{name}");
            assert!(sig.ref_params.iter().all(|by_ref| !by_ref), "{name} binds by reference");
        }
    }

    /// Verifies a contract `?int` parameter stays nullable in the signature eval binds, and
    /// that a non-nullable scalar is left alone.
    #[test]
    fn nullable_scalar_parameters_keep_null_in_the_bound_signature() {
        let sig = eval_runtime_bridge_signature("strspn").expect("strspn is bridged");
        let types: Vec<&PhpType> = sig.params.iter().map(|(_, ty)| ty).collect();
        assert_eq!(*types[0], PhpType::Str);
        assert_eq!(*types[2], PhpType::Int);
        assert_eq!(*types[3], PhpType::Union(vec![PhpType::Int, PhpType::Void]));
    }

    /// Verifies the libraries bridged wrappers call are known for eval hosts to link.
    #[test]
    fn runtime_bridge_libraries_cover_the_random_engine() {
        let libraries = crate::builtins::registry::eval_runtime_bridge_libraries();
        assert!(libraries.contains(&"elephc_random"), "{libraries:?}");
    }

    /// Verifies every program that links the interpreter also links the bridges its
    /// registered wrappers call, whichever host or fixture harness computes the link.
    #[test]
    fn eval_link_requirements_include_the_runtime_bridge_libraries() {
        let mut features = crate::codegen::RuntimeFeatures::none();
        features.eval_bridge = true;
        let requirements = crate::codegen::link_requirements_for_runtime_features(features);
        for library in crate::builtins::registry::eval_runtime_bridge_libraries() {
            assert!(
                requirements.contains(&crate::codegen::LinkRequirement::Bridge(library)),
                "{library}: {requirements:?}"
            );
        }
    }
}
