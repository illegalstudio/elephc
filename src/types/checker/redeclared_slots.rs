//! Purpose:
//! Gives every redeclaration of one untyped property one storage type.
//! A child that redeclares an inherited property reuses the ancestor's physical slot, and code
//! compiled for the ancestor reads that slot as the ancestor's type whichever class the object
//! is, so the declarations of one slot must agree on how a value is stored.
//!
//! Called from:
//! - `crate::types::checker::driver` once every class is registered.
//! - `crate::types::checker::method_pass` after each method pass, because writes refine slots.
//!
//! Key details:
//! - A slot group is the classes that share one instance slot (same index and name under one
//!   topmost declaring ancestor), or one static property name under one topmost ancestor.
//! - Declarations that already agree keep their type, and a property typed by a PHP
//!   declaration is left alone: PHP itself requires redeclarations of a typed property to match.
//! - A disagreement joins the types: arrays of one shape join element-wise, anything else is
//!   `mixed`, the representation every declaration can store and every reader can load.

use std::collections::HashMap;

use crate::types::{merge_array_key_types, ClassInfo, PhpType};

use super::dispatch_returns::join_dispatch_return_types;
use super::Checker;

/// Joins the storage types of the redeclarations of one untyped property.
///
/// A list and a hash join into the hash that holds both, as the write-refinement of an
/// inherited slot already does (an empty list literal defers to the populated one); every other
/// case is the shared join of `dispatch_returns`.
fn join_slot_types(types: &[PhpType]) -> PhpType {
    let all_arrays = types
        .iter()
        .all(|ty| matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. }));
    let any_hash = types.iter().any(|ty| matches!(ty, PhpType::AssocArray { .. }));
    if !(all_arrays && any_hash) {
        return join_dispatch_return_types(types);
    }
    let mut key: Option<PhpType> = None;
    let mut value = PhpType::Never;
    for ty in types {
        let (next_key, next_value) = match ty {
            PhpType::Array(element) => (PhpType::Int, (**element).clone()),
            PhpType::AssocArray { key, value } => ((**key).clone(), (**value).clone()),
            _ => continue,
        };
        // An empty list literal holds no key either, so it must not widen the key type.
        let placeholder = matches!(ty, PhpType::Array(element) if **element == PhpType::Never);
        if !placeholder {
            key = Some(match key {
                Some(joined) => merge_array_key_types(joined, next_key),
                None => next_key,
            });
        }
        value = PhpType::widen_array_branch_element(value, next_value);
    }
    PhpType::AssocArray {
        key: Box::new(key.unwrap_or(PhpType::Int)),
        value: Box::new(value),
    }
}

/// Finds the topmost ancestor of `name` whose instance slot `slot` still holds `property`.
fn instance_slot_root(
    classes: &HashMap<String, ClassInfo>,
    name: &str,
    slot: usize,
    property: &str,
) -> String {
    let mut current = name;
    for _ in 0..256 {
        let Some(parent) = classes.get(current).and_then(|info| info.parent.as_deref()) else {
            break;
        };
        let holds_slot = classes
            .get(parent)
            .and_then(|info| info.properties.get(slot))
            .is_some_and(|(parent_property, _)| parent_property == property);
        if !holds_slot {
            break;
        }
        current = parent;
    }
    current.to_string()
}

/// Finds the topmost ancestor of `name` that still carries the static property `property`.
fn static_slot_root(classes: &HashMap<String, ClassInfo>, name: &str, property: &str) -> String {
    let mut current = name;
    for _ in 0..256 {
        let Some(parent) = classes.get(current).and_then(|info| info.parent.as_deref()) else {
            break;
        };
        let holds_property = classes.get(parent).is_some_and(|info| {
            info.static_properties.iter().any(|(parent_property, _)| parent_property == property)
        });
        if !holds_property {
            break;
        }
        current = parent;
    }
    current.to_string()
}

impl Checker {
    /// Makes the redeclarations of every untyped instance and static property share one type.
    ///
    /// `PB { public $p = 1; function dump() { var_dump($this->p); } }` and
    /// `PC extends PB { public $p = "str"; }` share one slot, and `dump()` reads it as an
    /// integer whichever class the object is: a string pointer printed as an integer. The
    /// slot becomes `mixed` when the declarations disagree, and keeps its type when they agree
    /// or when a PHP declaration types the property. Returns whether any slot changed.
    pub(super) fn unify_redeclared_property_slots(&mut self) -> bool {
        let mut instance_groups: HashMap<(String, usize), Vec<String>> = HashMap::new();
        let mut static_groups: HashMap<(String, String), Vec<String>> = HashMap::new();
        for (name, info) in &self.classes {
            for (slot, (property, _)) in info.properties.iter().enumerate() {
                let root = instance_slot_root(&self.classes, name, slot, property);
                instance_groups.entry((root, slot)).or_default().push(name.clone());
            }
            for (property, _) in &info.static_properties {
                let root = static_slot_root(&self.classes, name, property);
                static_groups.entry((root, property.clone())).or_default().push(name.clone());
            }
        }
        let mut changed = false;
        for ((_, slot), members) in instance_groups {
            if members.len() < 2 {
                continue;
            }
            let typed = members.iter().any(|member| {
                self.classes.get(member).is_some_and(|info| {
                    info.property_declared_slots.get(slot).copied().unwrap_or(false)
                        || info.property_reference_slots.get(slot).copied().unwrap_or(false)
                })
            });
            if typed {
                continue;
            }
            let types: Vec<PhpType> = members
                .iter()
                .filter_map(|member| self.classes.get(member))
                .filter_map(|info| info.properties.get(slot).map(|(_, ty)| ty.clone()))
                .collect();
            if types.is_empty() {
                continue;
            }
            let joined = join_slot_types(&types);
            if types.iter().all(|ty| *ty == joined) {
                continue;
            }
            for member in &members {
                if let Some(entry) = self
                    .classes
                    .get_mut(member)
                    .and_then(|info| info.properties.get_mut(slot))
                {
                    entry.1 = joined.clone();
                    changed = true;
                }
            }
        }
        for ((_, property), members) in static_groups {
            if members.len() < 2 {
                continue;
            }
            let typed = members.iter().any(|member| {
                self.classes
                    .get(member)
                    .is_some_and(|info| info.declared_static_properties.contains(&property))
            });
            if typed {
                continue;
            }
            let types: Vec<PhpType> = members
                .iter()
                .filter_map(|member| self.classes.get(member))
                .filter_map(|info| {
                    info.static_properties
                        .iter()
                        .find(|(name, _)| *name == property)
                        .map(|(_, ty)| ty.clone())
                })
                .collect();
            if types.is_empty() {
                continue;
            }
            let joined = join_slot_types(&types);
            if types.iter().all(|ty| *ty == joined) {
                continue;
            }
            for member in &members {
                if let Some(entry) = self.classes.get_mut(member).and_then(|info| {
                    info.static_properties.iter_mut().find(|(name, _)| *name == property)
                }) {
                    entry.1 = joined.clone();
                    changed = true;
                }
            }
        }
        changed
    }
}
