//! Purpose:
//! Shared helper functions for the class-attribute reflection builtins
//! (`class_attribute_names`, `class_attribute_args`, `class_get_attributes`).
//! Relocated from `src/types/checker/builtins/system.rs` into the builtin
//! registry home area so all three attribute homes can import them from one place.
//!
//! Called from:
//! - `crate::system::class_attribute_names` (check hook)
//! - `crate::system::class_attribute_args` (check hook)
//! - `crate::system::class_get_attributes` (check hook)
//!
//! Key details:
//! - `resolve_class_name` performs a case-insensitive PHP-symbol-key lookup.
//! - The two `*_unsupported` helpers inspect class attribute metadata to detect
//!   features that the flat helper builtins cannot faithfully represent.

use elephc_chopper::syntax::names::php_symbol_key;

/// Resolves a class name to its canonical key in the checker's class table.
///
/// Returns `Some(canonical_name)` if the class exists, `None` otherwise.
/// The lookup is case-insensitive per PHP rules.
pub fn resolve_class_name<'a>(checker: &'a dyn elephc_resolver::checker_access::CheckerAccess, class_name: &str) -> Option<&'a str> {
    let class_key = php_symbol_key(class_name.trim_start_matches('\\'));
    checker.classes()
        .keys()
        .find(|existing| php_symbol_key(existing) == class_key)
        .map(String::as_str)
}

/// Returns `true` if the named attribute on the class uses argument metadata
/// that the compiler does not yet support (i.e., `attribute_args` slot is `None`).
pub fn class_attribute_args_unsupported(
    checker: &dyn elephc_resolver::checker_access::CheckerAccess,
    class_name: &str,
    attr_name: &str,
) -> bool {
    let Some(resolved_class) = resolve_class_name(checker, class_name) else {
        return false;
    };
    let Some(class_info) = checker.classes().get(resolved_class) else {
        return false;
    };
    let attr_key = php_symbol_key(attr_name.trim_start_matches('\\'));
    class_info
        .attribute_names
        .iter()
        .enumerate()
        .find(|(_, name)| php_symbol_key(name.trim_start_matches('\\')) == attr_key)
        .is_some_and(|(idx, _)| match class_info.attribute_args.get(idx) {
            // The flat `class_attribute_args()` helper can materialize literal
            // positional, named, and array-keyed arguments. It cannot resolve
            // deferred symbolic references (global/class constants, enum cases)
            // on this echo path, so those stay rejected.
            Some(Some(entries)) => attr_entries_unsupported_by_flat_helper(entries),
            _ => true,
        })
}

/// Returns true when the flat `class_attribute_args()` helper cannot faithfully
/// echo the captured entries: deferred symbolic references (global/class
/// constants, enum cases) are not materialized on this echo path. Literal keyed
/// arguments are supported and retain their keys.
pub fn attr_entries_unsupported_by_flat_helper(
    entries: &[elephc_core::class_schema::AttrArgEntry],
) -> bool {
    entries.iter().any(|entry| {
        matches!(
            &entry.value,
            elephc_core::class_schema::AttrArgValue::ConstRef(..)
                | elephc_core::class_schema::AttrArgValue::ScopedConst(..)
        )
            || matches!(
                &entry.value,
                elephc_core::class_schema::AttrArgValue::Array(inner)
                    if attr_entries_unsupported_by_flat_helper(inner)
            )
    })
}

/// Returns `true` if the class has any attribute whose argument metadata is not
/// fully supported (slot count mismatch or any `None` slot in `attribute_args`).
pub fn class_get_attributes_unsupported(checker: &dyn elephc_resolver::checker_access::CheckerAccess, class_name: &str) -> bool {
    let Some(resolved_class) = resolve_class_name(checker, class_name) else {
        return false;
    };
    checker.classes().get(resolved_class).is_some_and(|class_info| {
        class_info.attribute_names.len() != class_info.attribute_args.len()
            || class_info.attribute_args.iter().any(Option::is_none)
    })
}
