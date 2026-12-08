//! Purpose:
//! Program metadata population and method ABI normalization.
//!
//! Called from:
//! - `crate::ir_lower::program`.
//!
//! Key details:
//! - Keeps program metadata deterministic and object-reference ABI shapes consistent.

use super::*;

/// Reserves extra field storage without changing PHP attributes or checker visibility rules.
pub(super) fn reserve_eval_subclass_property_storage(module: &mut Module) {
    if !module.required_runtime_features.eval_bridge {
        return;
    }
    for (name, info) in &mut module.class_infos {
        // Builtin objects may have custom payloads; their layouts remain authoritative.
        if elephc_builtin_contract::lookup_class(name).is_none() && !info.is_final {
            info.eval_property_storage = true;
        }
    }
}

/// Copies declaration metadata into the EIR module placeholder tables.
pub(super) fn populate_metadata(module: &mut Module, program: &Program, check_result: &CheckResult) {
    module.class_table.names = sorted_keys(&check_result.classes);
    module.enum_table.names = sorted_keys(&check_result.enums);
    module.interface_table.names = sorted_keys(&check_result.interfaces);
    module.trait_table.names = collect_declared_trait_names(program);
    module.declared_class_names = collect_declared_class_names(program, &check_result.classes);
    module.declared_interface_names =
        collect_declared_interface_names(program, &check_result.interfaces);
    module.declared_trait_names = collect_declared_trait_names(program);
    module.declared_trait_source_lines = collect_declared_trait_source_lines(program);
    module.tentative_return_deprecations = check_result.tentative_return_deprecations.clone();
    module.link_time_fatal = check_result.link_time_fatal.clone();
    module.declared_trait_uses = collect_declared_trait_uses(program);
    module.declared_trait_method_names = collect_declared_trait_method_names(program);
    module.declared_trait_methods = collect_declared_trait_methods(program);
    module.declared_trait_properties = collect_declared_trait_properties(program);
    module.declared_trait_property_names = module.declared_trait_properties.iter()
        .map(|(name, properties)| {
            (name.clone(), properties.iter().map(|property| property.name.clone()).collect())
        })
        .collect();
    module.declared_trait_constant_names = collect_declared_trait_constant_names(program);
    module.declared_trait_constants = collect_declared_trait_constants(program);
    crate::ir_lower::initializer_reads::set_trait_constants(
        &module.declared_trait_constant_names,
        &module.declared_trait_constants,
    );
    module.declared_trait_constant_types = collect_declared_trait_constant_types(program);
    module.declared_trait_constant_visibilities =
        collect_declared_trait_constant_visibilities(program);
    module.declared_trait_final_constants = collect_declared_trait_final_constants(program);
    module.imported_trait_method_names = collect_imported_trait_method_names(program, &check_result.classes);
    module.class_infos = check_result.classes.clone();
    normalize_class_method_signatures_for_eir(module, &check_result.callable_param_sigs);
    module.interface_infos = check_result.interfaces.clone();
    for interface in module.interface_infos.values_mut() {
        for signature in interface.methods.values_mut()
            .chain(interface.static_methods.values_mut())
        {
            for (index, (_, ty)) in signature.params.iter_mut().enumerate() {
                if signature.ref_params.get(index).copied().unwrap_or(false)
                    && matches!(ty, PhpType::Object(_))
                {
                    *ty = PhpType::Mixed;
                }
            }
        }
    }
    module.enum_infos = check_result.enums.clone();
    module.extern_class_infos = check_result.extern_classes.clone();
    module.packed_class_infos = check_result.packed_classes.clone();
    module.packed_layouts.names = sorted_keys(&check_result.packed_classes);
    module.extern_globals = check_result.extern_globals.clone();
    module.callable_param_sigs = check_result.callable_param_sigs.clone();
    module.declared_callable_names = check_result.declared_callable_names.clone();
    module.extern_decls = check_result
        .extern_functions
        .values()
        .map(|sig| ExternDecl {
            name: sig.name.clone(),
            params: sig
                .params
                .iter()
                .zip(sig.abi_params.iter())
                .map(|((name, php_type), abi)| ExternParamDecl {
                    name: name.clone(),
                    ir_type: value_or_void_ir_type(php_type),
                    php_type: php_type.clone(),
                    abi: *abi,
                })
                .collect(),
            return_type: value_or_void_ir_type(&sig.return_type),
            return_php_type: sig.return_type.clone(),
            return_abi: sig.abi_return,
            link_libs: sig.library.iter().cloned().collect(),
        })
        .collect();
    module.required_runtime_features =
        crate::codegen::runtime_features_for_program_and_classes(program, &check_result.classes);
    // The injected filter prelude is the only producer of the `elephc_filter` bridge
    // requirement; its extern declarations are prescanned even when reachability later
    // prunes unused helpers.
    module.required_runtime_features.filter = check_result
        .required_libraries
        .iter()
        .any(|library| library == "elephc_filter");
    // Callable descriptors can introduce bridge calls only during assembly emission.
    // Retain their checker requirements alongside calls already present in EIR. Calls that
    // require the bridge only for extension identity are left to EIR discovery, which
    // enables the runtime exactly when such a call does not lower natively.
    module.required_runtime_features.mbstring = check_result.runtime_bridge_libraries
        .iter().any(|library| library == "elephc_mbstring");
    // Lowering may publish PHAR bridge function pointers only when the program links the
    // bridge. `phar_archive` stays reserved for the archive helper runtime: a dynamic
    // `unlink()`/`file_put_contents()` path can be a `phar://` URL, but it does not need the
    // archive helpers (or their libz/libbz2 dependencies).
    module.required_runtime_features.phar_bridge |= check_result.required_libraries
        .iter().any(|library| library == "elephc_phar");
    module.required_runtime_features.phar_bridge |= module.required_runtime_features.phar_archive;
    // The dynamic `compress.*://` read route takes the decompressor entry points, so it may
    // only be emitted when the program links zlib/bzip2. `file()` deliberately links neither
    // for a run-time local path, which is what keeps the testing runtime free of them.
    module.required_runtime_features.compress_wrappers |= check_result
        .required_libraries
        .iter()
        .any(|library| library == "z" || library == "bz2");
    module.required_runtime_features.compress_wrappers |=
        module.required_runtime_features.phar_archive;
    let features = module.required_runtime_features;
    if features.mbstring || features.mbregex || features.eval_bridge {
        // Library callers need the same default MIME provider and request initialization as CLI.
        // The CLI backend replaces these defaults when explicit startup overrides are supplied.
        module.mbstring_startup = Some(vec![b"UTF-8".to_vec(); 3]);
    }
}

/// Normalizes class method metadata to the ABI contracts emitted in EIR.
pub(super) fn normalize_class_method_signatures_for_eir(
    module: &mut Module,
    callable_param_sigs: &HashMap<(String, String), FunctionSig>,
) {
    for (class_name, class_info) in module.class_infos.iter_mut() {
        normalize_method_map_for_eir(
            class_name,
            &mut class_info.methods,
            &class_info.method_decls,
            false,
            callable_param_sigs,
        );
        normalize_method_map_for_eir(
            class_name,
            &mut class_info.static_methods,
            &class_info.method_decls,
            true,
            callable_param_sigs,
        );
    }
}

/// Normalizes one instance/static method table for EIR call and bridge metadata.
pub(super) fn normalize_method_map_for_eir(
    class_name: &str,
    methods: &mut HashMap<String, FunctionSig>,
    method_decls: &[ClassMethod],
    is_static: bool,
    callable_param_sigs: &HashMap<(String, String), FunctionSig>,
) {
    // Stream-wrapper and user-filter contract methods are invoked through
    // runtime vtables with raw fixed-ABI arguments; widening their untyped
    // params to boxed Mixed would desynchronize the dispatcher and the body.
    let is_wrapper_class = methods
        .keys()
        .any(|key| crate::codegen_support::runtime::is_user_wrapper_marker_method(key));
    let is_filter_class = methods.contains_key("filter");
    for (method_key, signature) in methods.iter_mut() {
        if (is_wrapper_class
            && crate::codegen_support::runtime::is_user_wrapper_contract_method(method_key))
            || (is_filter_class
                && crate::codegen_support::runtime::is_user_filter_contract_method(method_key))
        {
            continue;
        }
        let owner_name = format!("{}::{}", class_name, method_key);
        let mut normalized = function::eir_signature_with_php_param_contracts(
            &owner_name,
            signature,
            callable_param_sigs,
        );
        if method_decls
            .iter()
            .find(|method| {
                method.is_static == is_static && php_symbol_key(&method.name) == *method_key
            })
            .is_some_and(|method| {
                method_return_exposes_dynamic_param(
                    method,
                    signature,
                    &owner_name,
                    callable_param_sigs,
                )
            })
        {
            normalized.return_type = PhpType::Mixed;
        }
        *signature = normalized;
    }
}

/// Returns true when an untyped method return can expose a dynamic parameter directly.
///
/// The rule itself lives in `crate::types::dynamic_params`, because the checker has to reach the
/// same answer when it records a function's inferred return type: when the two disagreed, the
/// callee returned a boxed cell that the caller read as a raw integer (issue #576).
pub(super) fn method_return_exposes_dynamic_param(
    method: &ClassMethod,
    signature: &FunctionSig,
    owner_name: &str,
    callable_param_sigs: &HashMap<(String, String), FunctionSig>,
) -> bool {
    crate::types::dynamic_params::return_exposes_dynamic_param(
        &method.body,
        signature,
        owner_name,
        callable_param_sigs,
    )
}
