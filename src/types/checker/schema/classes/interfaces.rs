//! Purpose:
//! Validates class schema interfaces rules.
//! Owns one slice of class metadata construction used by object inference and method checking.
//!
//! Called from:
//! - `crate::types::checker::schema::classes`
//!
//! Key details:
//! - Class metadata is shared globally after construction, so validation must reject inconsistent inheritance early.

use std::collections::{HashMap, HashSet};

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::Visibility;
use crate::span::Span;
use crate::types::traits::FlattenedClass;
use crate::types::{PhpType, PropertyHookContract};

use super::super::super::Checker;
use super::super::repeated_interfaces::reject_repeated_interface;
use super::super::validation::{
    declaration_is_source, declared_return_type_compatible,
    is_pdo_exception_get_code_contract, late_static_return_compatible,
    method_parameter_widening, validate_signature_compatibility, ParameterWidening,
};
use super::state::ClassBuildState;

/// Collects all interfaces (including transitive parents) that `class` implements.
///
/// Validates that each interface exists and is listed once, that `Throwable` is only implementable by
/// `Error`/`Exception`, that non-interfaces are not being implemented as interfaces, and
/// that only enums implement `UnitEnum`/`BackedEnum`. Pushes collected interface names
/// onto `state.interfaces` in breadth-first order.
pub(super) fn collect_interfaces(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &Checker,
) -> Result<(), CompileError> {
    let mut seen_interfaces: HashSet<String> = state.interfaces.iter().cloned().collect();
    let mut queue = Vec::new();
    // PHP rejects a repeated name before any interface handler (`Throwable`, `UnitEnum`) runs.
    reject_repeated_interface(
        "Class",
        &class.name,
        &class.implements.iter().map(String::as_str).collect::<Vec<_>>(),
        &state.interfaces,
        |name| checker.interfaces.contains_key(name),
        class.span,
    )?;
    for interface_name in class.implements.iter().rev() {
        if interface_is_throwable_contract(checker, interface_name)
            && !class_can_implement_throwable_contract(state, class)
        {
            return Err(CompileError::new(
                crate::span::Span::dummy(),
                &format!(
                    "Class {} cannot implement interface Throwable, extend Exception or Error instead",
                    class.name
                ),
            ));
        }
        if class_map.contains_key(interface_name) {
            return Err(CompileError::new(
                crate::span::Span::dummy(),
                &format!(
                    "Class {} cannot implement non-interface {}",
                    class.name, interface_name
                ),
            ));
        }
        if !checker.interfaces.contains_key(interface_name) {
            return Err(CompileError::new(
                crate::span::Span::dummy(),
                &format!("Unknown interface: {}", interface_name),
            ));
        }
        queue.push(interface_name.clone());
    }
    if !checker.enums.contains_key(&class.name) {
        if let Some(interface) = first_rejected_enum_interface(checker, &class.implements) {
            return Err(CompileError::new(
                class.span,
                &format!("Non-enum class {} cannot implement interface {}", class.name, interface),
            ));
        }
    }
    while let Some(interface_name) = queue.pop() {
        if !seen_interfaces.insert(interface_name.clone()) {
            continue;
        }
        let interface_info = checker.interfaces.get(&interface_name).ok_or_else(|| {
            CompileError::new(
                crate::span::Span::dummy(),
                &format!("Unknown interface: {}", interface_name),
            )
        })?;
        for parent_name in interface_info.parents.iter().rev() {
            queue.push(parent_name.clone());
        }
        state.interfaces.push(interface_name);
    }
    Ok(())
}

/// Returns the enum interface PHP rejects first on a non-enum class, if any.
///
/// PHP links a class's `implements` list in source order. Each named interface runs its
/// handler, then links its inherited table in reverse and runs those handlers, so the
/// interface a diagnostic names depends on that walk rather than on the first match.
fn first_rejected_enum_interface(
    checker: &Checker,
    implements: &[String],
) -> Option<&'static str> {
    let implements_enum_contract = implements.iter().any(|interface_name| {
        php_symbol_key(interface_name) == "unitenum"
            || checker.interface_extends_interface(interface_name, "UnitEnum")
    });
    if !implements_enum_contract {
        return None;
    }
    let mut linked = implements.to_vec();
    for interface_name in implements {
        let inherited_start = linked.len();
        link_inherited_interfaces(&mut linked, &php_interface_table(checker, interface_name));
        let rejected = std::iter::once(interface_name)
            .chain(&linked[inherited_start..])
            .find_map(|name| enum_interface_name(name));
        if rejected.is_some() {
            return rejected;
        }
    }
    None
}

/// Returns the canonical spelling when `interface_name` is `UnitEnum` or `BackedEnum`.
fn enum_interface_name(interface_name: &str) -> Option<&'static str> {
    match php_symbol_key(interface_name).as_str() {
        "unitenum" => Some("UnitEnum"),
        "backedenum" => Some("BackedEnum"),
        _ => None,
    }
}

/// Builds PHP's interface table: declared parents, then each parent's table as inherited.
fn php_interface_table(checker: &Checker, interface_name: &str) -> Vec<String> {
    let Some(interface_info) = checker.interfaces.get(interface_name) else {
        return Vec::new();
    };
    let mut table = interface_info.parents.clone();
    for parent_name in &interface_info.parents {
        link_inherited_interfaces(&mut table, &php_interface_table(checker, parent_name));
    }
    table
}

/// Appends `inherited` in reverse, skipping names linked before this call.
fn link_inherited_interfaces(linked: &mut Vec<String>, inherited: &[String]) {
    let linked_before = linked.len();
    for interface_name in inherited.iter().rev() {
        if !linked[..linked_before].contains(interface_name) {
            linked.push(interface_name.clone());
        }
    }
}

/// Returns `true` if `interface_name` is or extends `Throwable` (case-insensitive).
fn interface_is_throwable_contract(checker: &Checker, interface_name: &str) -> bool {
    php_symbol_key(interface_name) == php_symbol_key("Throwable")
        || checker.interface_extends_interface(interface_name, "Throwable")
}

/// Returns `true` if `class` is allowed to implement `Throwable` (must be `Error`, `Exception`,
/// or already implement `Throwable`).
fn class_can_implement_throwable_contract(
    state: &ClassBuildState,
    class: &FlattenedClass,
) -> bool {
    class.name == "Error"
        || class.name == "Exception"
        || state
            .interfaces
            .iter()
            .any(|interface_name| php_symbol_key(interface_name) == php_symbol_key("Throwable"))
}

/// Returns whether the class's own type is a valid covariant implementation return.
///
/// Class metadata is not registered yet while interface contracts are validated, so
/// this derives the subtype relationship from the interface currently being checked
/// and the interfaces declared directly on the class.
fn interface_self_return_conforms(
    checker: &Checker,
    class: &FlattenedClass,
    interface_name: &str,
    required_return: &PhpType,
    actual_return: &PhpType,
) -> bool {
    match (required_return, actual_return) {
        (PhpType::Union(expected), PhpType::Union(actual)) => actual.iter().all(|actual| {
            expected.iter().any(|expected| interface_self_return_conforms(checker, class, interface_name, expected, actual)
                || declared_return_type_compatible(checker, expected, actual))
        }),
        (PhpType::Union(expected), actual) => expected.iter().any(|expected| {
            interface_self_return_conforms(checker, class, interface_name, expected, actual)
                || declared_return_type_compatible(checker, expected, actual)
        }),
        (expected, PhpType::Union(actual)) => actual.iter().all(|actual| {
            interface_self_return_conforms(checker, class, interface_name, expected, actual)
                || declared_return_type_compatible(checker, expected, actual)
        }),
        (PhpType::Object(expected_name), PhpType::Object(actual_name)) => {
            actual_name == &class.name
                && (expected_name == interface_name
                    || checker.interface_extends_interface(interface_name, expected_name)
                    || class.implements.iter().any(|declared| {
                        declared == expected_name
                            || checker.interface_extends_interface(declared, expected_name)
                    }))
        }
        _ => false,
    }
}

/// Validates that `class` satisfies all method and property contracts for each interface it
/// implements (including transitive parents).
///
/// For each interface method, calls `validate_interface_method`. For each interface property,
/// calls `validate_interface_property`. Abstract classes are permitted to defer contracts.
pub(super) fn validate_interface_contracts(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &mut Checker,
    next_class_id: &mut u64,
    building: &mut HashSet<String>,
) -> Result<(), CompileError> {
    for interface_name in state.interfaces.clone() {
        let interface_info = checker.interfaces.get(&interface_name).cloned().ok_or_else(|| {
            CompileError::new(
                crate::span::Span::dummy(),
                &format!("Unknown interface: {}", interface_name),
            )
        })?;
        for method_name in &interface_info.method_order {
            validate_interface_method(
                state,
                class,
                &interface_name,
                method_name,
                class_map,
                checker,
                next_class_id,
                building,
            )?;
        }
        for method_name in &interface_info.static_method_order {
            validate_static_interface_method(
                state,
                class,
                &interface_name,
                method_name,
                class_map,
                checker,
                next_class_id,
                building,
            )?;
        }
        for property_name in &interface_info.property_order {
            let contract = interface_info
                .properties
                .get(property_name)
                .expect("type checker bug: missing interface property contract");
            validate_interface_property(
                state,
                class,
                &interface_name,
                property_name,
                contract,
                class_map,
                checker,
                next_class_id,
                building,
            )?;
        }
    }
    Ok(())
}

/// Validates that `class` implements the static interface method `method_name`.
///
/// Checks static/instance kind, signature compatibility, return type declarations,
/// public visibility, and object return metadata. Abstract classes may defer the
/// required static method into their own abstract method set.
#[allow(clippy::too_many_arguments)]
fn validate_static_interface_method(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    interface_name: &str,
    method_name: &str,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &mut Checker,
    next_class_id: &mut u64,
    building: &mut HashSet<String>,
) -> Result<(), CompileError> {
    if state.method_sigs.contains_key(method_name) {
        return Err(CompileError::new(
            crate::span::Span::dummy(),
            &format!(
                "Cannot use instance method to satisfy static interface contract: {}::{}",
                class.name, method_name
            ),
        ));
    }
    let interface_info = checker
        .interfaces
        .get(interface_name)
        .expect("type checker bug: interface exists")
        .clone();
    let required_sig = interface_info
        .static_methods
        .get(method_name)
        .expect("type checker bug: missing static interface method signature");
    let actual_sig = match state.static_sigs.get(method_name) {
        Some(sig) => sig,
        None if class.is_abstract => {
            state
                .static_sigs
                .insert(method_name.to_string(), required_sig.clone());
            if let Some(return_type) = interface_info
                .late_static_static_method_returns
                .get(method_name)
            {
                state
                    .late_static_static_method_returns
                    .insert(method_name.to_string(), return_type.clone());
            }
            state
                .static_method_visibilities
                .insert(method_name.to_string(), Visibility::Public);
            state
                .static_method_declaring_classes
                .insert(method_name.to_string(), class.name.clone());
            state.static_method_impl_classes.remove(method_name);
            state
                .abstract_static_methods
                .insert(method_name.to_string());
            if !state.static_vtable_slots.contains_key(method_name) {
                let slot = state.static_vtable_methods.len();
                state
                    .static_vtable_slots
                    .insert(method_name.to_string(), slot);
                state.static_vtable_methods.push(method_name.to_string());
            }
            return Ok(());
        }
        None => {
            return Err(CompileError::new(
                crate::span::Span::dummy(),
                &format!(
                    "Class {} must implement interface static method {}::{}",
                    class.name, interface_name, method_name
                ),
            ))
        }
    };
    let actual_method = class
        .methods
        .iter()
        .find(|m| m.is_static && php_symbol_key(&m.name) == method_name);
    validate_signature_compatibility(
        actual_method.map(|m| m.span).unwrap_or(class.span),
        &class.name,
        method_name,
        actual_sig,
        required_sig,
        "static method",
        "implementing interface",
        state
            .static_method_declaring_classes
            .get(method_name)
            .is_none_or(|owner| declaration_is_source(checker, owner))
            && interface_info
                .static_method_declaring_interfaces
                .get(method_name)
                .map_or_else(
                    || declaration_is_source(checker, interface_name),
                    |owner| declaration_is_source(checker, owner),
                ),
        if checker.enums.contains_key(&class.name) {
            ParameterWidening::CallShape
        } else {
            ParameterWidening::Exact
        },
    )?;
    if required_sig.declared_return && !actual_sig.declared_return {
        return Err(CompileError::new(
            actual_method
                .map(|m| m.span)
                .unwrap_or_else(crate::span::Span::dummy),
            &format!(
                "Cannot implement interface static method {}::{} without declaring a compatible return type (interface returns {})",
                class.name, method_name, required_sig.return_type
            ),
        ));
    }
    if let PhpType::Object(actual_name) = &actual_sig.return_type {
        if actual_name != &class.name
            && class_map.contains_key(actual_name)
            && !checker.classes.contains_key(actual_name)
        {
            super::build_class_info_recursive(
                actual_name,
                class_map,
                checker,
                next_class_id,
                building,
            )?;
        }
    }
    let late_static_compatible = late_static_return_compatible(
        checker,
        interface_info
            .late_static_static_method_returns
            .get(method_name),
        state
            .late_static_static_method_returns
            .get(method_name),
        &actual_sig.return_type,
        &class.name,
        actual_method
            .map(|method| method.span)
            .unwrap_or_else(crate::span::Span::dummy),
    )?;
    let contract_owner = state
        .method_declaring_classes
        .get(method_name)
        .map(String::as_str)
        .unwrap_or(&class.name);
    let return_compatible = is_pdo_exception_get_code_contract(
        contract_owner,
        method_name,
        &actual_sig.return_type,
    ) || late_static_compatible.unwrap_or_else(|| {
        interface_self_return_conforms(
            checker,
            class,
            interface_name,
            &required_sig.return_type,
            &actual_sig.return_type,
        ) || declared_return_type_compatible(
            checker,
            &required_sig.return_type,
            &actual_sig.return_type,
        )
    });
    if required_sig.declared_return && !return_compatible {
        return Err(CompileError::new(
            actual_method
                .map(|m| m.span)
                .unwrap_or_else(crate::span::Span::dummy),
            &format!(
                "Cannot implement interface static method {}::{} with incompatible return type {} (interface returns {})",
                class.name, method_name, actual_sig.return_type, required_sig.return_type
            ),
        ));
    }
    if state.static_method_visibilities.get(method_name) != Some(&Visibility::Public) {
        return Err(CompileError::new(
            crate::span::Span::dummy(),
            &format!(
                "Interface static method implementation must be public: {}::{}",
                class.name, method_name
            ),
        ));
    }
    Ok(())
}

/// Validates that a concrete (non-abstract) `class` has implementations for all deferred abstract
/// methods and properties accumulated in `state`.
///
/// Returns an error if any instance method sig lacks an implementation class, any static method sig
/// lacks an implementation class, or any abstract property remains undeclared.
pub(super) fn ensure_concrete_class_implements_abstracts(
    state: &ClassBuildState,
    class: &FlattenedClass,
) -> Result<(), CompileError> {
    if class.is_abstract {
        return Ok(());
    }
    if let Some(method_name) = state
        .method_sigs
        .keys()
        .find(|name| !state.method_impl_classes.contains_key(*name))
    {
        return Err(CompileError::new(
            crate::span::Span::dummy(),
            &format!(
                "Concrete class {} must implement abstract method {}::{}",
                class.name, class.name, method_name
            ),
        ));
    }
    if let Some(method_name) = state
        .static_sigs
        .keys()
        .find(|name| !state.static_method_impl_classes.contains_key(*name))
    {
        return Err(CompileError::new(
            crate::span::Span::dummy(),
            &format!(
                "Concrete class {} must implement abstract static method {}::{}",
                class.name, class.name, method_name
            ),
        ));
    }
    if let Some(prop_name) = state.abstract_properties.iter().next() {
        let declaring_class = state
            .property_declaring_classes
            .get(prop_name)
            .cloned()
            .unwrap_or_else(|| class.name.clone());
        let span = state
            .abstract_property_hooks
            .get(prop_name)
            .map(|contract| contract.span)
            .unwrap_or_else(Span::dummy);
        return Err(CompileError::new(
            span,
            &format!(
                "Concrete class {} must declare abstract property {}::${}",
                class.name, declaring_class, prop_name
            ),
        ));
    }
    Ok(())
}

/// Validates that `class` implements the interface method `method_name` from `interface_name`.
///
/// Checks signature compatibility, return type declarations, visibility (must be public), and
/// that non-public static methods cannot satisfy interface contracts. For abstract classes,
/// missing methods are inserted into the class state as deferred contracts.
#[allow(clippy::too_many_arguments)]
fn validate_interface_method(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    interface_name: &str,
    method_name: &str,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &mut Checker,
    next_class_id: &mut u64,
    building: &mut HashSet<String>,
) -> Result<(), CompileError> {
    if state.static_sigs.contains_key(method_name) {
        return Err(CompileError::new(
            crate::span::Span::dummy(),
            &format!(
                "Cannot use static method to satisfy interface contract: {}::{}",
                class.name, method_name
            ),
        ));
    }
    let interface_info = checker
        .interfaces
        .get(interface_name)
        .expect("type checker bug: interface exists")
        .clone();
    let required_sig = interface_info
        .methods
        .get(method_name)
        .expect("type checker bug: missing interface method signature");
    let actual_sig = match state.method_sigs.get(method_name) {
        Some(sig) => sig,
        None if class.is_abstract => {
            state
                .method_sigs
                .insert(method_name.to_string(), required_sig.clone());
            if let Some(return_type) = interface_info.late_static_method_returns.get(method_name) {
                state
                    .late_static_method_returns
                    .insert(method_name.to_string(), return_type.clone());
            }
            state
                .method_visibilities
                .insert(method_name.to_string(), Visibility::Public);
            state
                .method_declaring_classes
                .insert(method_name.to_string(), interface_name.to_string());
            state.method_impl_classes.remove(method_name);
            state.abstract_methods.insert(method_name.to_string());
            if !state.vtable_slots.contains_key(method_name) {
                let slot = state.vtable_methods.len();
                state.vtable_slots.insert(method_name.to_string(), slot);
                state.vtable_methods.push(method_name.to_string());
            }
            return Ok(());
        }
        None => {
            return Err(CompileError::new(
                crate::span::Span::dummy(),
                &format!(
                    "Class {} must implement interface method {}::{}",
                    class.name, interface_name, method_name
                ),
            ))
        }
    };
    let actual_method = class
        .methods
        .iter()
        .find(|m| php_symbol_key(&m.name) == method_name);
    let required_owner = interface_info.method_declaring_interfaces
        .get(method_name).map(String::as_str).unwrap_or(interface_name);
    let has_return_type_will_change = actual_method.is_some_and(|method| {
        method.attributes.iter().any(|group| {
            group.attributes.iter().any(|attribute| {
                attribute.name.as_str().trim_start_matches('\\')
                    .eq_ignore_ascii_case("ReturnTypeWillChange")
            })
        })
    });
    // PHP allows `__toString` to omit its declared return, and `Countable::count()` carries a
    // tentative `int` return: any implementor may replace it under
    // `#[ReturnTypeWillChange]`, not only a SimpleXMLElement subclass. Limit the relaxation to
    // the representations count() can coerce without an object conversion warning.
    let count_scalar_return = matches!(
        actual_sig.return_type.codegen_repr(),
        PhpType::Int | PhpType::Bool | PhpType::Float | PhpType::Str | PhpType::Mixed
    );
    // Legacy SPL implementations keep their tentative returns under the PHP compatibility attribute.
    let tentative_iterator_return = matches!(
        php_symbol_key(required_owner).as_str(), "iterator" | "arrayaccess"
    ) && !declaration_is_source(checker, required_owner) && has_return_type_will_change;
    let tentative_return = tentative_iterator_return || php_symbol_key(required_owner) == "serializable"
        || (method_name == "__tostring" && !actual_sig.declared_return)
        || (php_symbol_key(required_owner) == "countable"
            && !declaration_is_source(checker, required_owner)
            && method_name == "count"
            && has_return_type_will_change
            && count_scalar_return);
    validate_signature_compatibility(
        actual_method.map(|m| m.span).unwrap_or(class.span),
        &class.name,
        method_name,
        actual_sig,
        required_sig,
        "method",
        "implementing interface",
        state
            .method_declaring_classes
            .get(method_name)
            .is_none_or(|owner| declaration_is_source(checker, owner))
            && interface_info
                .method_declaring_interfaces
                .get(method_name)
                .map_or_else(
                    || declaration_is_source(checker, interface_name),
                    |owner| declaration_is_source(checker, owner),
                ),
        if checker.enums.contains_key(&class.name) {
            ParameterWidening::CallShape
        } else {
            method_parameter_widening(method_name, false)
        },
    )?;
    // PHP 8.1+ types every internal interface method's return only tentatively, so omitting it is
    // a runtime deprecation, not a compile error, when the owning interface is compiler-built.
    // A user-declared interface keeps the strict refusal: PHP fatals there.
    let owner_is_internal = !declaration_is_source(checker, required_owner);
    if required_sig.declared_return && !actual_sig.declared_return && !tentative_return && !owner_is_internal {
        return Err(CompileError::new(
            actual_method
                .map(|m| m.span)
                .unwrap_or_else(crate::span::Span::dummy),
            &format!(
                "Cannot implement interface method {}::{} without declaring a compatible return type (interface returns {})",
                class.name, method_name, required_sig.return_type
            ),
        ));
    }
    if let PhpType::Object(actual_name) = &actual_sig.return_type {
        if actual_name != &class.name
            && class_map.contains_key(actual_name)
            && !checker.classes.contains_key(actual_name)
        {
            super::build_class_info_recursive(
                actual_name,
                class_map,
                checker,
                next_class_id,
                building,
            )?;
        }
    }
    let late_static_compatible = late_static_return_compatible(
        checker,
        interface_info.late_static_method_returns.get(method_name),
        state.late_static_method_returns.get(method_name),
        &actual_sig.return_type,
        &class.name,
        actual_method
            .map(|method| method.span)
            .unwrap_or_else(crate::span::Span::dummy),
    )?;
    let contract_owner = state
        .method_declaring_classes
        .get(method_name)
        .map(String::as_str)
        .unwrap_or(&class.name);
    // The prelude's SQLSTATE `getCode()` keeps `Exception` as its declaring class, so a
    // subclass that inherits the body is recognized through the class implementing it.
    let implementing_class = state
        .method_impl_classes
        .get(method_name)
        .map(String::as_str)
        .unwrap_or(&class.name);
    // Only Throwable's original contract has PDO's internal SQLSTATE exception.
    // A user interface can inherit that contract, but its own getCode declaration cannot.
    let pdo_throwable_exemption = php_symbol_key(required_owner) == "throwable"
        && [contract_owner, implementing_class, class.name.as_str()]
        .into_iter()
        .any(|owner| is_pdo_exception_get_code_contract(owner, method_name, &actual_sig.return_type));
    let return_compatible = pdo_throwable_exemption
        || late_static_compatible.unwrap_or_else(|| {
            interface_self_return_conforms(
                checker,
                class,
                interface_name,
                &required_sig.return_type,
                &actual_sig.return_type,
            ) || declared_return_type_compatible(
                checker,
                &required_sig.return_type,
                &actual_sig.return_type,
            )
        });
    // An omitted return type on an internal interface method is a tentative-return deprecation,
    // so there is no declared child return to judge incompatible (issue #3362).
    if required_sig.declared_return
        && !return_compatible
        && !tentative_return
        && (actual_sig.declared_return || !owner_is_internal)
    {
        return Err(CompileError::new(
            actual_method
                .map(|m| m.span)
                .unwrap_or_else(crate::span::Span::dummy),
            &format!(
                "Cannot implement interface method {}::{} with incompatible return type {} (interface returns {})",
                class.name, method_name, actual_sig.return_type, required_sig.return_type
            ),
        ));
    }
    if state.method_visibilities.get(method_name) != Some(&Visibility::Public) {
        return Err(CompileError::new(
            crate::span::Span::dummy(),
            &format!(
                "Interface method implementation must be public: {}::{}",
                class.name, method_name
            ),
        ));
    }
    Ok(())
}

/// Validates that `class` implements the interface property `property_name` from `interface_name`
/// per the `PropertyHookContract`.
///
/// Checks that the property is not static, is publicly visible, and that its type is compatible
/// with the get/set hook contracts. For abstract classes, defers the contract to the class state.
fn validate_interface_property(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    interface_name: &str,
    property_name: &str,
    contract: &PropertyHookContract,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &mut Checker,
    next_class_id: &mut u64,
    building: &mut HashSet<String>,
) -> Result<(), CompileError> {
    if state
        .static_property_declaring_classes
        .contains_key(property_name)
    {
        return Err(CompileError::new(
            class_property_span(class, property_name, contract.span),
            &format!(
                "Cannot use static property to satisfy interface contract: {}::${}",
                class.name, property_name
            ),
        ));
    }
    if !state.property_declaring_classes.contains_key(property_name) {
        if class.is_abstract {
            defer_interface_property_contract(state, class, interface_name, property_name, contract);
            return Ok(());
        }
        return Err(CompileError::new(
            contract.span,
            &format!(
                "Class {} must implement interface property {}::${}",
                class.name, interface_name, property_name
            ),
        ));
    }

    if state.abstract_properties.contains(property_name) {
        if class.is_abstract {
            state
                .abstract_property_hooks
                .entry(property_name.to_string())
                .or_insert_with(|| contract.clone());
            return Ok(());
        }
        return Ok(());
    }

    if state.property_visibilities.get(property_name) != Some(&Visibility::Public) {
        return Err(CompileError::new(
            class_property_span(class, property_name, contract.span),
            &format!(
                "Interface property implementation must be public: {}::${}",
                class.name, property_name
            ),
        ));
    }

    let actual_ty = instance_property_type_for_contract(state, property_name);
    ensure_object_type_known(&actual_ty, &class.name, class_map, checker, next_class_id, building)?;
    if let Some(required_get) = contract.get_type.as_ref() {
        ensure_object_type_known(
            required_get,
            &class.name,
            class_map,
            checker,
            next_class_id,
            building,
        )?;
        if !checker.type_accepts(required_get, &actual_ty) {
            return Err(CompileError::new(
                class_property_span(class, property_name, contract.span),
                &format!(
                    "Type of {}::${} must be compatible with get property contract {} from interface {}",
                    class.name, property_name, required_get, interface_name
                ),
            ));
        }
    }
    if let Some(required_set) = contract.set_type.as_ref() {
        ensure_object_type_known(
            required_set,
            &class.name,
            class_map,
            checker,
            next_class_id,
            building,
        )?;
        if state.readonly_properties.contains(property_name) {
            return Err(CompileError::new(
                class_property_span(class, property_name, contract.span),
                &format!(
                    "Readonly property {}::${} cannot satisfy set property contract from interface {}",
                    class.name, property_name, interface_name
                ),
            ));
        }
        if !checker.type_accepts(&actual_ty, required_set) {
            return Err(CompileError::new(
                class_property_span(class, property_name, contract.span),
                &format!(
                    "Type of {}::${} must accept set property contract {} from interface {}",
                    class.name, property_name, required_set, interface_name
                ),
            ));
        }
    }
    Ok(())
}

/// Returns the source span of `property_name` in `class`, or `fallback` if not found.
fn class_property_span(
    class: &FlattenedClass,
    property_name: &str,
    fallback: Span,
) -> Span {
    class
        .properties
        .iter()
        .find(|property| property.name == property_name)
        .map(|property| property.span)
        .unwrap_or(fallback)
}

/// Recursively ensures all `PhpType::Object` types referenced in `ty` have been built in `checker`.
///
/// Handles `Object`, `Union`, `Array`, and `AssocArray` recursively; stops for other types.
fn ensure_object_type_known(
    ty: &PhpType,
    current_class: &str,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &mut Checker,
    next_class_id: &mut u64,
    building: &mut HashSet<String>,
) -> Result<(), CompileError> {
    match ty {
        PhpType::Object(name) if name != current_class
            && class_map.contains_key(name)
            && !checker.classes.contains_key(name) =>
        {
            super::build_class_info_recursive(name, class_map, checker, next_class_id, building)?;
        }
        PhpType::Union(members) => {
            for member in members {
                ensure_object_type_known(
                    member,
                    current_class,
                    class_map,
                    checker,
                    next_class_id,
                    building,
                )?;
            }
        }
        PhpType::Array(inner) => {
            ensure_object_type_known(
                inner,
                current_class,
                class_map,
                checker,
                next_class_id,
                building,
            )?;
        }
        PhpType::AssocArray { key, value } => {
            ensure_object_type_known(
                key,
                current_class,
                class_map,
                checker,
                next_class_id,
                building,
            )?;
            ensure_object_type_known(
                value,
                current_class,
                class_map,
                checker,
                next_class_id,
                building,
            )?;
        }
        _ => {}
    }
    Ok(())
}

/// Defers an interface property contract to an abstract class by populating `state` with the
/// property name, type from the contract (or `Mixed`), visibility (public), and abstract marker.
///
/// This allows abstract classes to satisfy interface property requirements without providing an
/// implementation.
fn defer_interface_property_contract(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    interface_name: &str,
    property_name: &str,
    contract: &PropertyHookContract,
) {
    if !state.property_declaring_classes.contains_key(property_name) {
        let slot_index = state.prop_types.len();
        let ty = contract
            .get_type
            .as_ref()
            .or(contract.set_type.as_ref())
            .cloned()
            .unwrap_or(PhpType::Mixed);
        state.prop_types.push((property_name.to_string(), ty));
        state
            .property_offsets
            .insert(property_name.to_string(), 8 + slot_index * 16);
        state.defaults.push(None);
    }
    state
        .property_declaring_classes
        .insert(property_name.to_string(), interface_name.to_string());
    state
        .property_visibilities
        .insert(property_name.to_string(), Visibility::Public);
    state.abstract_properties.insert(property_name.to_string());
    state
        .abstract_property_hooks
        .insert(property_name.to_string(), contract.clone());
    state
        .property_attribute_names
        .entry(property_name.to_string())
        .or_default();
    state
        .property_attribute_args
        .entry(property_name.to_string())
        .or_default();
    state
        .property_declaring_classes
        .entry(property_name.to_string())
        .or_insert_with(|| class.name.clone());
}

/// Returns the runtime `PhpType` for `property_name` from `state`, or `PhpType::Mixed` if the
/// property is not declared.
fn instance_property_type_for_contract(
    state: &ClassBuildState,
    property_name: &str,
) -> PhpType {
    if !state.declared_properties.contains(property_name) {
        return PhpType::Mixed;
    }
    state
        .prop_types
        .iter()
        .find(|(name, _)| name == property_name)
        .map(|(_, ty)| ty.clone())
        .unwrap_or(PhpType::Mixed)
}
