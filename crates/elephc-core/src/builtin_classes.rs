//! Purpose:
//! The compiler's single view over the shared builtin class-like catalog
//! (`elephc_builtin_contract::classes()`): every class, interface, and enum elephc provides,
//! grouped by the PHP module that owns it.
//!
//! Called from:
//! - `crate::autoload` and `crate::name_resolver::symbols`, which must never treat a builtin
//!   class-like as an autoload demand or an undeclared user symbol.
//! - Prelude demand detectors (`curl_prelude`, `image_prelude`) and checker gates
//!   (`builtin_types::datetime::gate`), which look for a module's class names in the program.
//! - `spl_classes()`, which lists the `ext/spl` module.
//! - EIR eval probes and codegen existence queries, which also expose intrinsic classes
//!   without an injected object layout.
//!
//! Key details:
//! - There is no compiler-side class-name list any more: adding a builtin class means adding
//!   its contract (name, kind, module, route) to the shared catalog. The checker-side join test
//!   in this module proves the catalog and the checker's injections agree in both directions.

use std::collections::HashMap;
use std::sync::OnceLock;

use elephc_builtin_contract::{classes, lookup_class, ClassKind, ClassRoute, PhpModule};
pub use elephc_core::class_schema::{has_native_dimensions, native_dimension_method, spl_storage_write_fetch_owner};


/// Returns the PHP spellings of every builtin class-like name, internal helpers included.
#[cfg(test)]
pub fn builtin_class_like_names() -> impl Iterator<Item = &'static str> {
    classes().iter().map(|class| class.name)
}

/// Returns public, target-independent intrinsic classes, including callable-backed classes.
/// Target-specific classes remain subject to the checker's target-filtered metadata.
pub fn intrinsic_class_names() -> impl Iterator<Item = &'static str> {
    classes()
        .iter()
        .filter(|class| {
            !class.internal
                && class.kind == ClassKind::Class
                && class.aot == ClassRoute::LanguageIntrinsic
                && class.target_support.is_none()
        })
        .map(|class| class.name)
}

/// Returns the PHP-visible class-like names one PHP module owns, in canonical order.
pub fn class_names_in_module(module: PhpModule) -> &'static [&'static str] {
    static BY_MODULE: OnceLock<HashMap<PhpModule, Vec<&'static str>>> = OnceLock::new();
    BY_MODULE
        .get_or_init(|| {
            let mut by_module: HashMap<PhpModule, Vec<&'static str>> = HashMap::new();
            for class in classes().iter().filter(|class| !class.internal) {
                by_module.entry(class.module).or_default().push(class.name);
            }
            by_module
        })
        .get(&module)
        .map_or(&[], Vec::as_slice)
}

/// Returns whether `name` (case-insensitive, optional leading `\`) is a catalogued
/// PHP-visible class-like owned by one of `modules`.
pub fn is_class_like_in_modules(name: &str, modules: &[PhpModule]) -> bool {
    lookup_class(name).is_some_and(|class| !class.internal && modules.contains(&class.module))
}

/// Recognizes internal dimension handlers without declaring the PHP ArrayAccess interface.

/// Recognizes non-null object sinks which can receive a nullable native XML property read.
pub fn native_object_sink_needs_null_guard(
    ty: &crate::value_model::PhpType, classes: &HashMap<String, crate::class_schema::ClassInfo>,
    interfaces: &HashMap<String, crate::class_schema::InterfaceInfo>,
) -> bool {
    if let crate::value_model::PhpType::Union(members) = ty {
        return !members.iter().any(native_boundary_accepts_null)
            && members.iter().any(|member| native_object_sink_needs_null_guard(member, classes, interfaces));
    }
    if *ty == crate::value_model::PhpType::Iterable {
        return classes.keys().any(|candidate| has_native_dimensions(candidate, classes));
    }
    let crate::value_model::PhpType::Object(name) = ty.codegen_repr() else { return false; };
    if has_native_dimensions(&name, classes) { return true; }
    (name.is_empty() || name.eq_ignore_ascii_case("object") || interfaces.contains_key(&name))
        && classes.keys().any(|candidate| has_native_dimensions(candidate, classes))
}

/// Nullable and mixed union arms accept PHP null without narrowing it to an object.
fn native_boundary_accepts_null(ty: &crate::value_model::PhpType) -> bool {
    match ty {
        crate::value_model::PhpType::Void | crate::value_model::PhpType::Mixed | crate::value_model::PhpType::TaggedScalar => true,
        crate::value_model::PhpType::Union(members) => members.iter().any(native_boundary_accepts_null),
        _ => false,
    }
}


/// Resolves a native property adapter while reserving the prelude's own storage names.
pub fn native_property_method(
    name: &str, property: &str, operation: elephc_builtin_contract::ObjectProperty,
    classes: &HashMap<String, crate::class_schema::ClassInfo>,
) -> Option<&'static str> {
    if property.starts_with("__elephc_") { return None; }
    let mut current = Some(name.trim_start_matches('\\'));
    for _ in 0..=classes.len() {
        let info = classes.get(current?)?;
        if info.is_internal {
            if let Some(method) = lookup_class(current?).and_then(|class| class.operators)
                .and_then(|operators| operators.property_method(operation))
            { return Some(method); }
        }
        current = info.parent.as_deref();
    }
    None
}

/// Checks inherited PHP internal clone restrictions without rejecting user declarations.
pub fn class_allows_clone(name: &str, classes: &HashMap<String, crate::class_schema::ClassInfo>) -> bool {
    let mut current = name.trim_start_matches('\\');
    for _ in 0..=classes.len() {
        let Some(info) = classes.get(current) else { return true; };
        if info.is_internal && lookup_class(current).is_some_and(|contract| !contract.cloneable) {
            return false;
        }
        let Some(parent) = info.parent.as_deref() else { return true; };
        current = parent.trim_start_matches('\\');
    }
    true
}

