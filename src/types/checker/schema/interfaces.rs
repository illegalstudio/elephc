//! Purpose:
//! Validates schema interfaces declarations for the checker.
//! Turns parsed declarations into canonical metadata and rejects invalid contracts before code generation.
//!
//! Called from:
//! - `crate::types::checker::schema`
//!
//! Key details:
//! - Declaration metadata must align with name resolution, inheritance flattening, and runtime/codegen expectations.

use std::collections::{HashMap, HashSet};

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{ClassProperty, Visibility};
use crate::types::{InterfaceInfo, PhpType, PropertyHookContract};

use super::super::Checker;
use super::super::InterfaceDeclInfo;
use super::repeated_interfaces::reject_repeated_interface;
use super::validation::{
    appends_optional_parameters, build_method_sig, declaration_is_source,
    late_static_return_compatible, makes_inherited_parameters_optional, method_parameter_widening, validate_signature_compatibility, ParameterWidening,
};
use crate::types::traits::FlattenedClass;

/// Recursively builds interface metadata by flattening inheritance and collecting methods,
/// properties, and constants. Detects circular inheritance, validates signature compatibility
/// across parents, and stores the final `InterfaceInfo` in the checker's interface map.
///
/// - `interface_name`: Name of the interface to build.
/// - `interface_map`: Raw parsed interface declarations from the schema pass.
/// - `class_map`: Flattened class map for validating that interfaces do not extend classes.
/// - `checker`: Mutable checker state; result is written to `checker.interfaces`.
/// - `next_interface_id`: monotonically increasing ID assigned to each processed interface.
/// - `building`: Tracks interfaces currently being processed to detect cycles.
///
/// Returns `Ok(())` on success or a `CompileError` for circular inheritance, unknown parents,
/// duplicate declarations, or incompatible method signatures across parent interfaces.
pub(crate) fn build_interface_info_recursive(
    interface_name: &str,
    interface_map: &HashMap<String, InterfaceDeclInfo>,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &mut Checker,
    next_interface_id: &mut u64,
    building: &mut HashSet<String>,
) -> Result<(), CompileError> {
    if checker.interfaces.contains_key(interface_name) {
        return Ok(());
    }

    if !building.insert(interface_name.to_string()) {
        return Err(CompileError::new(
            crate::span::Span::dummy(),
            &format!(
                "Circular interface inheritance detected involving {}",
                interface_name
            ),
        ));
    }

    // A failed build leaves `building` as it found it, so a later walk that reaches the interface
    // reports its own error again rather than a false cycle.
    let result = build_listed_interface_info(
        interface_name,
        interface_map,
        class_map,
        checker,
        next_interface_id,
        building,
    );
    building.remove(interface_name);
    result
}

/// Builds `interface_name` once `build_interface_info_recursive` has listed it in `building`,
/// pulling its parents first.
fn build_listed_interface_info(
    interface_name: &str,
    interface_map: &HashMap<String, InterfaceDeclInfo>,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &mut Checker,
    next_interface_id: &mut u64,
    building: &mut HashSet<String>,
) -> Result<(), CompileError> {
    let interface = interface_map.get(interface_name).cloned().ok_or_else(|| {
        CompileError::new(
            crate::span::Span::dummy(),
            &format!(
                "Unknown interface referenced during interface flattening: {}",
                interface_name
            ),
        )
    })?;

    let mut methods = HashMap::new();
    let mut late_static_method_returns = HashMap::new();
    let mut method_declaring_interfaces: HashMap<String, String> = HashMap::new();
    let mut method_order = Vec::new();
    let mut method_slots = HashMap::new();
    let mut static_methods = HashMap::new();
    let mut late_static_static_method_returns = HashMap::new();
    let mut static_method_declaring_interfaces: HashMap<String, String> = HashMap::new();
    let mut static_method_order = Vec::new();
    let mut properties = HashMap::new();
    let mut property_order = Vec::new();

    reject_repeated_interface(
        "Interface",
        &interface.name,
        &interface.extends.iter().map(String::as_str).collect::<Vec<_>>(),
        &[],
        |name| interface_map.contains_key(name),
        interface.span,
    )?;
    for parent_name in &interface.extends {
        if class_map.contains_key(parent_name) {
            return Err(CompileError::new(
                interface.span,
                &format!(
                    "Interface {} cannot extend class {}; only interfaces are allowed",
                    interface.name, parent_name
                ),
            ));
        }
        build_interface_info_recursive(
            parent_name,
            interface_map,
            class_map,
            checker,
            next_interface_id,
            building,
        )?;
        let parent_info = checker
            .interfaces
            .get(parent_name)
            .cloned()
            .ok_or_else(|| {
                CompileError::new(
                    interface.span,
                    &format!("Unknown parent interface: {}", parent_name),
                )
            })?;
        for method_name in &parent_info.method_order {
            let parent_sig = parent_info
                .methods
                .get(method_name)
                .expect("type checker bug: missing interface parent method signature");
            if static_methods.contains_key(method_name) {
                return Err(interface_method_kind_conflict(
                    interface.span,
                    &interface.name,
                    method_name,
                ));
            }
            if let Some(existing_sig) = methods.get(method_name) {
                validate_signature_compatibility(
                    interface.span,
                    &interface.name,
                    method_name,
                    existing_sig,
                    parent_sig,
                    "method",
                    "combining interface parent",
                    method_declaring_interfaces
                        .get(method_name)
                        .is_none_or(|owner| declaration_is_source(checker, owner))
                        && parent_info
                            .method_declaring_interfaces
                            .get(method_name)
                            .map_or_else(
                                || declaration_is_source(checker, parent_name),
                                |owner| declaration_is_source(checker, owner),
                            ),
                    // Like PHP, an earlier parent's declaration may add optional parameters to
                    // a later parent's, or make its required ones optional (`K extends J, I`
                    // where `J` widens `I::f`); the wider
                    // declaration is kept below. The reverse order stays rejected, as in PHP.
                    method_parameter_widening(method_name, false),
                )?;
                if appends_optional_parameters(existing_sig, parent_sig)
                    || makes_inherited_parameters_optional(existing_sig, parent_sig)
                {
                    continue;
                }
                if let Some(return_type) = parent_info.late_static_method_returns.get(method_name) {
                    methods.insert(method_name.clone(), parent_sig.clone());
                    late_static_method_returns.insert(method_name.clone(), return_type.clone());
                    let declaring = parent_info
                        .method_declaring_interfaces
                        .get(method_name)
                        .cloned()
                        .unwrap_or_else(|| parent_name.clone());
                    method_declaring_interfaces.insert(method_name.clone(), declaring);
                }
                continue;
            }
            methods.insert(method_name.clone(), parent_sig.clone());
            if let Some(return_type) = parent_info.late_static_method_returns.get(method_name) {
                late_static_method_returns.insert(method_name.clone(), return_type.clone());
            }
            let declaring = parent_info
                .method_declaring_interfaces
                .get(method_name)
                .cloned()
                .unwrap_or_else(|| parent_name.clone());
            method_declaring_interfaces.insert(method_name.clone(), declaring);
            let slot = method_order.len();
            method_slots.insert(method_name.clone(), slot);
            method_order.push(method_name.clone());
        }
        for method_name in &parent_info.static_method_order {
            let parent_sig = parent_info
                .static_methods
                .get(method_name)
                .expect("type checker bug: missing parent static interface method signature");
            if methods.contains_key(method_name) {
                return Err(interface_method_kind_conflict(
                    interface.span,
                    &interface.name,
                    method_name,
                ));
            }
            if let Some(existing_sig) = static_methods.get(method_name) {
                validate_signature_compatibility(
                    interface.span,
                    &interface.name,
                    method_name,
                    existing_sig,
                    parent_sig,
                    "static method",
                    "combining interface parent",
                    static_method_declaring_interfaces
                        .get(method_name)
                        .is_none_or(|owner| declaration_is_source(checker, owner))
                        && parent_info
                            .static_method_declaring_interfaces
                            .get(method_name)
                            .map_or_else(
                                || declaration_is_source(checker, parent_name),
                                |owner| declaration_is_source(checker, owner),
                            ),
                    ParameterWidening::Exact,
                )?;
                if makes_inherited_parameters_optional(existing_sig, parent_sig) {
                    continue;
                }
                if let Some(return_type) = parent_info
                    .late_static_static_method_returns
                    .get(method_name)
                {
                    static_methods.insert(method_name.clone(), parent_sig.clone());
                    late_static_static_method_returns
                        .insert(method_name.clone(), return_type.clone());
                    let declaring = parent_info
                        .static_method_declaring_interfaces
                        .get(method_name)
                        .cloned()
                        .unwrap_or_else(|| parent_name.clone());
                    static_method_declaring_interfaces.insert(method_name.clone(), declaring);
                }
                continue;
            }
            static_methods.insert(method_name.clone(), parent_sig.clone());
            if let Some(return_type) = parent_info
                .late_static_static_method_returns
                .get(method_name)
            {
                late_static_static_method_returns
                    .insert(method_name.clone(), return_type.clone());
            }
            let declaring = parent_info
                .static_method_declaring_interfaces
                .get(method_name)
                .cloned()
                .unwrap_or_else(|| parent_name.clone());
            static_method_declaring_interfaces.insert(method_name.clone(), declaring);
            static_method_order.push(method_name.clone());
        }
        for property_name in &parent_info.property_order {
            let parent_contract = parent_info
                .properties
                .get(property_name)
                .expect("type checker bug: missing interface parent property contract");
            if let Some(existing_contract) = properties.get_mut(property_name) {
                merge_property_contract(
                    existing_contract,
                    parent_contract,
                    checker,
                    interface.span,
                    &interface.name,
                    property_name,
                    "combining interface parent",
                )?;
                continue;
            }
            properties.insert(property_name.clone(), parent_contract.clone());
            property_order.push(property_name.clone());
        }
    }

    let mut direct_property_names = HashSet::new();
    for property in &interface.properties {
        if !direct_property_names.insert(property.name.clone()) {
            return Err(CompileError::new(
                property.span,
                &format!(
                    "Duplicate interface property declaration: {}::${}",
                    interface.name, property.name
                ),
            ));
        }
        validate_interface_property_syntax(&interface.name, property)?;
        let contract = build_property_contract(checker, &interface.name, property)?;
        if let Some(existing_contract) = properties.get_mut(&property.name) {
            merge_property_contract(
                existing_contract,
                &contract,
                checker,
                property.span,
                &interface.name,
                &property.name,
                "redeclaring interface",
            )?;
        } else {
            properties.insert(property.name.clone(), contract);
            property_order.push(property.name.clone());
        }
    }

    let mut direct_method_keys = HashSet::new();
    for method in &interface.methods {
        let method_key = php_symbol_key(&method.name);
        if !direct_method_keys.insert(method_key.clone()) {
            return Err(CompileError::new(
                method.span,
                &format!(
                    "Duplicate interface method declaration: {}::{}",
                    interface.name, method.name
                ),
            ));
        }
        if method.visibility != Visibility::Public {
            return Err(CompileError::new(
                method.span,
                &format!(
                    "Interface methods must be public: {}::{}",
                    interface.name, method.name
                ),
            ));
        }
        if method.is_final {
            return Err(CompileError::new(
                method.span,
                &format!(
                    "Interface method {}::{} must not be final",
                    interface.name, method.name
                ),
            ));
        }
        if method.has_body {
            return Err(CompileError::new(
                method.span,
                &format!(
                    "Interface methods cannot have a body: {}::{}",
                    interface.name, method.name
                ),
            ));
        }

        let mut sig = build_method_sig(checker, method, &interface.name)?;
        if method.span.line != 0 && !method.is_static {
            let regular_params = sig.params.len() - usize::from(sig.variadic.is_some());
            for (index, (_, ty)) in sig.params.iter_mut().take(regular_params).enumerate() {
                if !sig.declared_params.get(index).copied().unwrap_or(false) {
                    *ty = PhpType::Mixed;
                }
            }
            if !sig.declared_return {
                sig.return_type = PhpType::Mixed;
            }
        }
        if method.is_static {
            if methods.contains_key(&method_key) {
                return Err(interface_method_kind_conflict(
                    method.span,
                    &interface.name,
                    &method.name,
                ));
            }
            if let Some(parent_sig) = static_methods.get(&method_key) {
                validate_signature_compatibility(
                    method.span,
                    &interface.name,
                    &method.name,
                    &sig,
                    parent_sig,
                    "static method",
                    "redeclaring interface",
                    static_method_declaring_interfaces
                        .get(&method_key)
                        .is_none_or(|owner| declaration_is_source(checker, owner)),
                    ParameterWidening::Exact,
                )?;
                if late_static_return_compatible(
                    checker,
                    late_static_static_method_returns.get(&method_key),
                    method.return_type.as_ref(),
                    &sig.return_type,
                    &interface.name,
                    method.span,
                )? == Some(false)
                {
                    return Err(CompileError::new(
                        method.span,
                        &format!(
                            "Cannot redeclare interface static method {}::{} without a compatible late-static return type",
                            interface.name, method.name
                        ),
                    ));
                }
            }
            static_methods.insert(method_key.clone(), sig);
            if let Some(return_type) = method
                .return_type
                .as_ref()
                .filter(|return_type| return_type.contains_late_static())
            {
                late_static_static_method_returns
                    .insert(method_key.clone(), return_type.clone());
            } else {
                late_static_static_method_returns.remove(&method_key);
            }
            static_method_declaring_interfaces
                .insert(method_key.clone(), interface.name.clone());
            if !static_method_order.contains(&method_key) {
                static_method_order.push(method_key);
            }
            continue;
        }
        if static_methods.contains_key(&method_key) {
            return Err(interface_method_kind_conflict(
                method.span,
                &interface.name,
                &method.name,
            ));
        }
        if let Some(parent_sig) = methods.get(&method_key) {
            validate_signature_compatibility(
                method.span,
                &interface.name,
                &method.name,
                &sig,
                parent_sig,
                "method",
                "redeclaring interface",
                method_declaring_interfaces
                    .get(&method_key)
                    .is_none_or(|owner| declaration_is_source(checker, owner)),
                method_parameter_widening(&method.name, false),
            )?;
            if late_static_return_compatible(
                checker,
                late_static_method_returns.get(&method_key),
                method.return_type.as_ref(),
                &sig.return_type,
                &interface.name,
                method.span,
            )? == Some(false)
            {
                return Err(CompileError::new(
                    method.span,
                    &format!(
                        "Cannot redeclare interface method {}::{} without a compatible late-static return type",
                        interface.name, method.name
                    ),
                ));
            }
        }
        methods.insert(method_key.clone(), sig);
        if let Some(return_type) = method
            .return_type
            .as_ref()
            .filter(|return_type| return_type.contains_late_static())
        {
            late_static_method_returns.insert(method_key.clone(), return_type.clone());
        } else {
            late_static_method_returns.remove(&method_key);
        }
        method_declaring_interfaces.insert(method_key.clone(), interface.name.clone());
        if !method_slots.contains_key(&method_key) {
            let slot = method_order.len();
            method_slots.insert(method_key.clone(), slot);
            method_order.push(method_key.clone());
        }
    }

    let mut iface_constants: HashMap<String, crate::parser::ast::Expr> = HashMap::new();
    let mut constant_types = HashMap::new();
    let mut constant_declaring_interfaces = HashMap::new();
    let mut final_constants = HashSet::new();
    for parent_name in &interface.extends {
        if let Some(parent_info) = checker.interfaces.get(parent_name) {
            for (k, v) in &parent_info.constants {
                if !iface_constants.contains_key(k) {
                    iface_constants.insert(k.clone(), v.clone());
                    if let Some(type_expr) = parent_info.constant_types.get(k) {
                        constant_types.insert(k.clone(), type_expr.clone());
                    }
                    constant_declaring_interfaces.insert(
                        k.clone(),
                        parent_info
                            .constant_declaring_interfaces
                            .get(k)
                            .cloned()
                            .unwrap_or_else(|| parent_name.clone()),
                    );
                }
            }
            final_constants.extend(parent_info.final_constants.iter().cloned());
        }
    }
    for c in &interface.constants {
        for parent_name in &interface.extends {
            let Some(parent_info) = checker.interfaces.get(parent_name) else {
                continue;
            };
            if parent_info.final_constants.contains(&c.name) {
                return Err(CompileError::new(
                    c.span,
                    &format!(
                        "{}::{} cannot override final interface constant",
                        interface.name, c.name
                    ),
                ));
            }
        }
        iface_constants.insert(c.name.clone(), c.value.clone());
        if let Some(type_expr) = &c.type_expr {
            constant_types.insert(c.name.clone(), type_expr.clone());
        } else {
            constant_types.remove(&c.name);
        }
        constant_declaring_interfaces.insert(c.name.clone(), interface.name.clone());
        if c.is_final {
            final_constants.insert(c.name.clone());
        } else {
            final_constants.remove(&c.name);
        }
    }
    let mut constant_order: Vec<String> =
        interface.constants.iter().map(|c| c.name.clone()).collect();
    for parent_name in &interface.extends {
        if let Some(parent_info) = checker.interfaces.get(parent_name) {
            for name in &parent_info.constant_order {
                if !constant_order.contains(name) {
                    constant_order.push(name.clone());
                }
            }
        }
    }
    checker.interfaces.insert(
        interface.name.clone(),
        InterfaceInfo {
            interface_id: *next_interface_id,
            declaration_span: interface.span,
            parents: interface.extends.clone(),
            properties,
            property_order,
            method_decls: interface.methods.clone(),
            methods,
            late_static_method_returns,
            method_declaring_interfaces,
            method_order,
            method_slots,
            static_methods,
            late_static_static_method_returns,
            static_method_declaring_interfaces,
            static_method_order,
            constants: iface_constants,
            constant_order,
            constant_types,
            constant_declaring_interfaces,
            final_constants,
            reflection_hidden: checker.names_generic_class_template(&interface.name),
        },
    );
    *next_interface_id += 1;
    Ok(())
}

/// Constructs a diagnostic for conflicting static/non-static interface methods.
fn interface_method_kind_conflict(
    span: crate::span::Span,
    interface_name: &str,
    method_name: &str,
) -> CompileError {
    CompileError::new(
        span,
        &format!(
            "Cannot combine static and non-static interface method: {}::{}",
            interface_name, method_name
        ),
    )
}

/// Validates a single interface property declaration for syntactic correctness.
/// Checks that the property is public, non-static, non-readonly, and has at least one hook.
///
/// Returns `Ok(())` if the property is valid, or a `CompileError` describing the violation.
fn validate_interface_property_syntax(
    interface_name: &str,
    property: &ClassProperty,
) -> Result<(), CompileError> {
    if property.visibility != Visibility::Public {
        return Err(CompileError::new(
            property.span,
            &format!(
                "Interface properties must be public: {}::${}",
                interface_name, property.name
            ),
        ));
    }
    if property.is_static {
        return Err(CompileError::new(
            property.span,
            &format!(
                "Interface property {}::${} cannot be static",
                interface_name, property.name
            ),
        ));
    }
    if property.readonly {
        return Err(CompileError::new(
            property.span,
            &format!(
                "Hooked properties cannot be readonly: {}::${}",
                interface_name, property.name
            ),
        ));
    }
    if !property.hooks.any() {
        return Err(CompileError::new(
            property.span,
            &format!(
                "Interfaces may only include hooked properties: {}::${}",
                interface_name, property.name
            ),
        ));
    }
    Ok(())
}

/// Builds a `PropertyHookContract` for a single interface property declaration.
/// Resolves the declared type hint (or `PhpType::Mixed` if none) and extracts get/set hook
/// requirements and by-ref semantics from the property's hook list.
///
/// Returns the contract or a `CompileError` if type resolution fails.
pub(crate) fn build_property_contract(
    checker: &Checker,
    declaring_type: &str,
    property: &ClassProperty,
) -> Result<PropertyHookContract, CompileError> {
    let property_ty = match property.type_expr.as_ref() {
        Some(type_expr) => checker.resolve_declared_property_type_hint(
            type_expr,
            property.span,
            &format!("Property {}::${}", declaring_type, property.name),
        )?,
        None => PhpType::Mixed,
    };
    Ok(PropertyHookContract {
        get_type: property
            .hooks
            .requires_get()
            .then(|| property_ty.clone()),
        set_type: property.hooks.set.then_some(property_ty),
        get_by_ref: property.hooks.get_by_ref,
        declaring_type: declaring_type.to_string(),
        span: property.span,
    })
}

/// Merges an incoming property contract into an existing one, checking type compatibility
/// for both get and set hooks. When types are mutually compatible, the incoming contract
/// widens the existing one. When they are incompatible, returns an error.
///
/// `context` is used in error messages to describe where the merge is happening (e.g.,
/// "combining interface parent" or "redeclaring interface").
pub(crate) fn merge_property_contract(
    existing: &mut PropertyHookContract,
    incoming: &PropertyHookContract,
    checker: &Checker,
    span: crate::span::Span,
    owner_name: &str,
    property_name: &str,
    context: &str,
) -> Result<(), CompileError> {
    if let Some(incoming_get) = incoming.get_type.as_ref() {
        match existing.get_type.as_ref() {
            Some(existing_get) if checker.type_accepts(existing_get, incoming_get) => {
                existing.get_type = Some(incoming_get.clone());
                existing.get_by_ref |= incoming.get_by_ref;
                existing.span = incoming.span;
            }
            Some(existing_get) if checker.type_accepts(incoming_get, existing_get) => {
                existing.get_by_ref |= incoming.get_by_ref;
            }
            Some(existing_get) => {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "Incompatible get property contract when {}: {}::${} requires {}, conflicting with {}",
                        context, owner_name, property_name, incoming_get, existing_get
                    ),
                ))
            }
            None => {
                existing.get_type = Some(incoming_get.clone());
                existing.get_by_ref = incoming.get_by_ref;
                existing.span = incoming.span;
            }
        }
    }
    if let Some(incoming_set) = incoming.set_type.as_ref() {
        match existing.set_type.as_ref() {
            Some(existing_set) if checker.type_accepts(existing_set, incoming_set) => {}
            Some(existing_set) if checker.type_accepts(incoming_set, existing_set) => {
                existing.set_type = Some(incoming_set.clone());
                existing.span = incoming.span;
            }
            Some(existing_set) => {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "Incompatible set property contract when {}: {}::${} requires {}, conflicting with {}",
                        context, owner_name, property_name, incoming_set, existing_set
                    ),
                ))
            }
            None => {
                existing.set_type = Some(incoming_set.clone());
                existing.span = incoming.span;
            }
        }
    }
    Ok(())
}
