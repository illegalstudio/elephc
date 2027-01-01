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

/// Selects internal SPL storage only when the actual offset getter is inherited unchanged.
pub(crate) fn spl_storage_write_fetch_owner<'a>(
    name: &str, classes: &'a HashMap<String, super::ClassInfo>,
) -> Option<&'a super::ClassInfo> {
    let info = classes.get(name.trim_start_matches('\\'))?;
    let owner = info.method_declaring_classes.get("offsetget").map_or(name.trim_start_matches('\\'), String::as_str);
    if !["ArrayObject", "ArrayIterator"].iter().any(|candidate| owner.eq_ignore_ascii_case(candidate)) {
        return None;
    }
    classes.get(owner).filter(|info| info.is_internal
        && info.methods.contains_key("__elephc_fetch_for_write"))
}

/// Returns the PHP spellings of every builtin class-like name, internal helpers included.
pub(crate) fn builtin_class_like_names() -> impl Iterator<Item = &'static str> {
    classes().iter().map(|class| class.name)
}

/// Returns public, target-independent intrinsic classes, including callable-backed classes.
/// Target-specific classes remain subject to the checker's target-filtered metadata.
pub(crate) fn intrinsic_class_names() -> impl Iterator<Item = &'static str> {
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
pub(crate) fn class_names_in_module(module: PhpModule) -> &'static [&'static str] {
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
pub(crate) fn is_class_like_in_modules(name: &str, modules: &[PhpModule]) -> bool {
    lookup_class(name).is_some_and(|class| !class.internal && modules.contains(&class.module))
}

/// Recognizes internal dimension handlers without declaring the PHP ArrayAccess interface.
/// Subclasses inherit the native handler, while unrelated same-named user classes do not.
pub(crate) fn has_native_dimensions(name: &str, classes: &HashMap<String, super::ClassInfo>) -> bool {
    let mut current = Some(name.trim_start_matches('\\'));
    for _ in 0..=classes.len() {
        let Some(name) = current else { return false; };
        let Some(info) = classes.get(name) else { return false; };
        if info.is_internal && lookup_class(name).is_some_and(|class| class.module == PhpModule::Simplexml) {
            return true;
        }
        current = info.parent.as_deref();
    }
    false
}

/// Builtin containers whose elements live in runtime-managed storage behind hidden properties.
const SPL_NATIVE_STORAGE_CLASSES: [&str; 4] =
    ["SplDoublyLinkedList", "SplQueue", "SplStack", "SplFixedArray"];

/// Returns whether `name` is itself a builtin container with runtime-managed storage.
pub(crate) fn is_spl_native_storage_class(name: &str) -> bool {
    SPL_NATIVE_STORAGE_CLASSES.contains(&name)
}

/// Returns the nearest builtin container whose native storage `name` carries.
///
/// The answer is one of `SplDoublyLinkedList`, `SplQueue`, `SplStack` and `SplFixedArray`: the
/// class itself, or the ancestor a user class extends. Such objects need
/// `__rt_spl_storage_init` at allocation and `__rt_spl_storage_separate` after a clone.
pub(crate) fn spl_native_storage_ancestor(
    name: &str,
    classes: &HashMap<String, super::ClassInfo>,
) -> Option<&'static str> {
    let mut current = Some(name.trim_start_matches('\\'));
    for _ in 0..=classes.len() {
        let name = current?;
        let info = classes.get(name)?;
        if info.is_internal {
            let container = SPL_NATIVE_STORAGE_CLASSES
                .into_iter()
                .find(|container| *container == name);
            if container.is_some() {
                return container;
            }
        }
        current = info.parent.as_deref();
    }
    None
}

/// Returns whether a descendant of `name` runs another body than `name` does for `method_key`.
pub(crate) fn descendant_overrides_method(
    name: &str,
    method_key: &str,
    classes: &HashMap<String, super::ClassInfo>,
) -> bool {
    let name = name.trim_start_matches('\\');
    let implementation = |class: &str| {
        classes.get(class).and_then(|info| info.method_impl_classes.get(method_key))
    };
    let inherited = implementation(name);
    classes.keys().any(|candidate| {
        if implementation(candidate) == inherited {
            return false;
        }
        let mut current = classes.get(candidate).and_then(|info| info.parent.as_deref());
        for _ in 0..=classes.len() {
            match current.map(|parent| parent.trim_start_matches('\\')) {
                Some(parent) if parent == name => return true,
                Some(parent) => current = classes.get(parent).and_then(|info| info.parent.as_deref()),
                None => return false,
            }
        }
        false
    })
}

/// Returns whether `$object[] = $value` always reaches `SplFixedArray`'s own write handler.
///
/// PHP then raises "[] operator not supported" instead of calling `offsetSet(null, $value)`,
/// which it only does for a subclass that overrides `offsetSet()`.
pub(crate) fn appends_to_native_fixed_array(
    name: &str,
    classes: &HashMap<String, super::ClassInfo>,
) -> bool {
    spl_native_storage_ancestor(name, classes) == Some("SplFixedArray")
        && classes
            .get(name.trim_start_matches('\\'))
            .and_then(|info| info.method_impl_classes.get("offsetset"))
            .is_some_and(|class| class == "SplFixedArray")
        && !descendant_overrides_method(name, "offsetset", classes)
}

/// Lists, in id order, the classes whose `$object[] = $value` reaches the native fixed-array handler.
///
/// `static_class` keeps only that class and its descendants; `None` keeps every such class.
pub(crate) fn native_fixed_array_append_class_ids(
    static_class: Option<&str>,
    classes: &HashMap<String, super::ClassInfo>,
) -> Vec<u64> {
    let within = |name: &str| {
        let Some(root) = static_class else { return true };
        let mut current = Some(name);
        for _ in 0..=classes.len() {
            match current.map(|class| class.trim_start_matches('\\')) {
                Some(class) if class == root => return true,
                Some(class) => current = classes.get(class).and_then(|info| info.parent.as_deref()),
                None => return false,
            }
        }
        false
    };
    let mut ids: Vec<u64> = classes
        .iter()
        .filter(|(name, info)| {
            info.method_impl_classes.get("offsetset").is_some_and(|class| class == "SplFixedArray")
                && within(name)
        })
        .map(|(_, info)| info.class_id)
        .collect();
    ids.sort_unstable();
    ids
}

/// Recognizes non-null object sinks which can receive a nullable native XML property read.
pub(crate) fn native_object_sink_needs_null_guard(
    ty: &super::PhpType, classes: &HashMap<String, super::ClassInfo>,
    interfaces: &HashMap<String, super::InterfaceInfo>,
) -> bool {
    if let super::PhpType::Union(members) = ty {
        return !members.iter().any(native_boundary_accepts_null)
            && members.iter().any(|member| native_object_sink_needs_null_guard(member, classes, interfaces));
    }
    if *ty == super::PhpType::Iterable {
        return classes.keys().any(|candidate| has_native_dimensions(candidate, classes));
    }
    let super::PhpType::Object(name) = ty.codegen_repr() else { return false; };
    if has_native_dimensions(&name, classes) { return true; }
    (name.is_empty() || name.eq_ignore_ascii_case("object") || interfaces.contains_key(&name))
        && classes.keys().any(|candidate| has_native_dimensions(candidate, classes))
}

/// Nullable and mixed union arms accept PHP null without narrowing it to an object.
fn native_boundary_accepts_null(ty: &super::PhpType) -> bool {
    match ty {
        super::PhpType::Void | super::PhpType::Mixed | super::PhpType::TaggedScalar => true,
        super::PhpType::Union(members) => members.iter().any(native_boundary_accepts_null),
        _ => false,
    }
}

/// Resolves a native dimension adapter through the declaring internal ancestor.
pub(crate) fn native_dimension_method(
    name: &str, operation: elephc_builtin_contract::ObjectDimension,
    classes: &HashMap<String, super::ClassInfo>,
) -> Option<&'static str> {
    let mut current = Some(name.trim_start_matches('\\'));
    for _ in 0..=classes.len() {
        let info = classes.get(current?)?;
        if info.is_internal {
            if let Some(method) = lookup_class(current?).and_then(|class| class.operators)
                .and_then(|operators| operators.dimension_method(operation)) { return Some(method); }
        }
        current = info.parent.as_deref();
    }
    None
}

/// Resolves a native property adapter while reserving the prelude's own storage names.
pub(crate) fn native_property_method(
    name: &str, property: &str, operation: elephc_builtin_contract::ObjectProperty,
    classes: &HashMap<String, super::ClassInfo>,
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
pub(crate) fn class_allows_clone(name: &str, classes: &HashMap<String, crate::types::ClassInfo>) -> bool {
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use elephc_builtin_contract::{classes, ClassRoute, PhpModule};

    use crate::names::php_symbol_key;

    /// Checks catalog/checker parity on every target, excluding intrinsic callable storage.
    /// Prelude declarations are audited separately against their source declarations.
    #[test]
    fn checker_injects_exactly_the_catalogued_checker_classes() {
        for target in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            assert_checker_class_catalog_for_target(target);
        }
    }

    /// Compares injected object metadata with the catalog filtered to one target.
    fn assert_checker_class_catalog_for_target(target: &str) {
        let source = "<?php get_declared_classes();";
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        let program = crate::parser::parse(&tokens).expect("parse");
        let checked = crate::types::checker::check_types(
            &program,
            crate::codegen_support::platform::Target::parse(target).expect("target"),
        )
        .expect("check");

        let injected: BTreeSet<String> = checked
            .classes
            .keys()
            .chain(checked.interfaces.keys())
            .chain(checked.enums.keys())
            .map(|name| php_symbol_key(name))
            .filter(|key| !key.starts_with("__elephc"))
            .collect();
        let catalogued: BTreeSet<String> = classes()
            .iter()
            .filter(|class| {
                !class.internal
                    // Closures use callable storage, not a checker-injected object class.
                    && class.name != "Closure"
                    && class.target_support.is_none_or(|targets| targets.contains(&target))
                    && matches!(
                        class.aot,
                        ClassRoute::CheckerInjected | ClassRoute::LanguageIntrinsic
                    )
            })
            .map(|class| php_symbol_key(class.name))
            .collect();

        let uncatalogued: Vec<&String> = injected.difference(&catalogued).collect();
        let uninjected: Vec<&String> = catalogued.difference(&injected).collect();
        assert!(
            uncatalogued.is_empty() && uninjected.is_empty(),
            "builtin class catalog and checker injections disagree on {target}.\n\
             injected by the checker but missing from the catalog: {uncatalogued:?}\n\
             catalogued as checker-provided but never injected: {uninjected:?}"
        );
    }

    /// Retains the Closure symbol used by callable lowering without an object-class injection.
    #[test]
    fn callable_intrinsic_is_in_the_shared_class_catalog() {
        let closure = elephc_builtin_contract::lookup_class("\\cLoSuRe").expect("Closure");
        assert_eq!(closure.aot, ClassRoute::LanguageIntrinsic);
        assert!(super::builtin_class_like_names().any(|name| name == "Closure"));
    }

    /// Every module view is non-empty for the modules the compiler detects by class name.
    #[test]
    fn module_views_cover_the_detected_modules() {
        for module in [PhpModule::Spl, PhpModule::Curl, PhpModule::Date, PhpModule::Gd] {
            assert!(!super::class_names_in_module(module).is_empty(), "{module:?}");
        }
        assert!(super::is_class_like_in_modules("\\imagick", &[PhpModule::Imagick]));
        assert!(!super::is_class_like_in_modules("ArrayIterator", &[PhpModule::Gd]));
    }
}
