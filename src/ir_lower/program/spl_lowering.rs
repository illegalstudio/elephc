//! Purpose:
//! Supported builtin SPL method body lowering and deduplication.
//!
//! Called from:
//! - `crate::ir_lower::program`.
//!
//! Key details:
//! - Keeps program metadata deterministic and EIR lowering behavior unchanged.

use super::*;

/// Lowers one supported builtin SPL method body if it has not already been emitted.
pub(super) fn lower_builtin_spl_method(
    class_name: &str,
    method_key: &str,
    module: &mut Module,
    check_result: &CheckResult,
    constants: &crate::fast_hash::FastMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &crate::fast_hash::FastMap<String, crate::types::FunctionSig>,
) {
    // PHAR-backed method bodies reference the optional phar bridge. Dynamic `instanceof`
    // metadata can request them even when the source never uses Phar; emitting them without
    // the bridge leaves an undefined `elephc_phar_*` symbol at link time.
    if !module.required_runtime_features.phar_archive
        && crate::codegen_support::is_phar_bridge_backed_class_name(class_name)
    {
        return;
    }
    // Likewise the regex iterators call the optional regex runtime: without it they stay unlowered.
    if !module.required_runtime_features.regex
        && crate::codegen_support::is_regex_iterator_name(class_name)
    {
        return;
    }
    if class_method_already_lowered(module, class_name, method_key, false)
        || !is_supported_builtin_spl_method(class_name, method_key)
        || runtime_intrinsic_method_has_wrapper(class_name, method_key, false)
    {
        return;
    }
    let Some(class_info) = check_result.classes.get(class_name) else {
        return;
    };
    let Some(method) = class_info
        .method_decls
        .iter()
        .find(|method| php_method_key(&method.name) == method_key && method.has_body)
    else {
        return;
    };
    function::lower_class_method(
        class_name,
        &method.name,
        method.is_static,
        &method.params,
        method.return_type.as_ref(),
        &method.body,
        module,
        check_result,
        constants,
        fiber_return_sigs,
    );
}

/// Returns true when `module.class_methods` already contains a class-method body.
pub(in crate::ir_lower) fn class_method_already_lowered(
    module: &Module,
    class_name: &str,
    method_key: &str,
    is_static: bool,
) -> bool {
    // The module's incremental index: a scan of every body lowered so far, per question, was
    // the SPL discovery fixpoint's inner loop.
    module.class_method(class_name, method_key, is_static).is_some()
}
