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

use crate::types::PhpType;

use super::super::Checker;

/// Widens untyped instance-property slots whose redeclarations disagree on the storage type.
pub(super) fn unify_redeclared_untyped_property_slots(checker: &mut Checker) {
    let mut roots: Vec<(String, usize)> = Vec::new();
    for class in checker.classes.values() {
        let Some(parent) = class.parent.as_deref().and_then(|name| checker.classes.get(name)) else {
            continue;
        };
        for (index, (property, ty)) in class.properties.iter().enumerate() {
            let Some((parent_property, parent_ty)) = parent.properties.get(index) else {
                continue;
            };
            if parent_property != property
                || class.property_slot_is_declared(index, property)
                || parent.property_slot_is_declared(index, property)
                || class.property_slot_is_reference(index, property)
                || parent.property_slot_is_reference(index, property)
                || slot_types_agree(ty, parent_ty)
            {
                continue;
            }
            roots.push((slot_family_root(checker, class.parent.as_deref(), index, property), index));
        }
    }
    for (root, index) in roots {
        let Some(property) = checker
            .classes
            .get(&root)
            .and_then(|info| info.properties.get(index))
            .map(|(name, _)| name.clone())
        else {
            continue;
        };
        let family: Vec<String> = checker
            .classes
            .iter()
            .filter(|(name, info)| {
                (name.as_str() == root || checker.is_subclass_of(name, &root))
                    && info.properties.get(index).is_some_and(|(name, _)| *name == property)
                    && !info.property_slot_is_declared(index, &property)
                    && !info.property_slot_is_reference(index, &property)
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in family {
            if let Some(info) = checker.classes.get_mut(&name) {
                info.properties[index].1 = PhpType::Mixed;
            }
        }
    }
}

/// Returns whether two views of one slot decode its value the same way.
fn slot_types_agree(child: &PhpType, parent: &PhpType) -> bool {
    let is_placeholder =
        |ty: &PhpType| matches!(ty, PhpType::Array(inner) if matches!(inner.as_ref(), PhpType::Never));
    child == parent
        || (is_placeholder(child) && matches!(parent, PhpType::Array(_)))
        || (is_placeholder(parent) && matches!(child, PhpType::Array(_)))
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
