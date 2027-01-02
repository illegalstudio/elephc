//! Purpose:
//! Gives every class sharing one untyped instance-property slot the same storage type when a
//! subclass redeclares that property with a default of another type.
//!
//! Called from:
//! - `super::defaults::validate_deferred_declaration_defaults()` after schemas are complete.
//!
//! Key details:
//! - A non-private redeclaration reuses the parent's physical slot, but each class types the
//!   slot from its own default. A read through the parent type (`$this->p` in a parent method,
//!   a `P $o` parameter) then decodes the subclass's value with the parent's slot type (#2882).
//! - Disagreeing slots become boxed `Mixed` on the whole family, the storage of `public mixed $p`.
//! - The `[]` placeholder (`array<never>`) next to an indexed array is left alone: the first
//!   concrete array already fixes that slot's element type and reads through either view agree.
//! - Declared and by-reference slots keep their types; PHP requires declared types to match.

use std::collections::BTreeMap;

use crate::types::PhpType;

use super::super::Checker;

/// Widens untyped instance-property slots whose redeclarations disagree on the storage type.
///
/// Types are compared across the whole family of a slot, not between a class and its parent: a
/// middle class with a `[]` default agrees with an `int` list above it and a `string` list below.
pub(super) fn unify_redeclared_untyped_property_slots(checker: &mut Checker) {
    let mut families: BTreeMap<(String, usize), Vec<(String, PhpType)>> = BTreeMap::new();
    for (name, class) in &checker.classes {
        for (index, (property, ty)) in class.properties.iter().enumerate() {
            if class.property_slot_is_declared(index, property)
                || class.property_slot_is_reference(index, property)
            {
                continue;
            }
            let root = slot_family_root(checker, Some(name), index, property);
            families.entry((root, index)).or_default().push((name.clone(), ty.clone()));
        }
    }
    for ((_, index), family) in families {
        if slot_types_agree(&family) {
            continue;
        }
        for (name, _) in family {
            if let Some(info) = checker.classes.get_mut(&name) {
                info.properties[index].1 = PhpType::Mixed;
            }
        }
    }
}

/// Returns whether every view of one slot decodes its value the same way.
fn slot_types_agree(family: &[(String, PhpType)]) -> bool {
    let is_placeholder =
        |ty: &PhpType| matches!(ty, PhpType::Array(inner) if matches!(inner.as_ref(), PhpType::Never));
    let mut concrete = family.iter().map(|(_, ty)| ty).filter(|ty| !is_placeholder(ty));
    let Some(first) = concrete.next() else {
        return true;
    };
    concrete.all(|ty| ty == first)
        && (matches!(first, PhpType::Array(_)) || !family.iter().any(|(_, ty)| is_placeholder(ty)))
}

/// Walks up from `class` to the topmost ancestor that still carries `property` at `index`.
fn slot_family_root(checker: &Checker, class: Option<&str>, index: usize, property: &str) -> String {
    let mut root = class.unwrap_or_default().to_string();
    let mut seen = std::collections::HashSet::new();
    while let Some(parent) = checker.classes.get(&root).and_then(|info| info.parent.clone()) {
        let shares_slot = checker
            .classes
            .get(&parent)
            .and_then(|info| info.properties.get(index))
            .is_some_and(|(name, _)| name == property);
        if !shares_slot || !seen.insert(parent.clone()) {
            break;
        }
        root = parent;
    }
    root
}
