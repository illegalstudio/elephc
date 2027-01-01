//! Purpose:
//! Decides which typed properties are stored boxed so that every PHP reference to them
//! shares one cell, and which by-reference signatures must read that boxed shape.
//!
//! Called from:
//! - `apply_reference_property_promotions`, before the promoted slots are rewritten.
//! - `check`, once all signatures are final.
//!
//! Key details:
//! - A reference cell has a single physical shape. A property that an `R:` in `unserialize()`
//!   data or a `mixed` by-reference parameter can reach is boxed, so every other by-reference
//!   view of its declared type has to be boxed too.
//! - An array element holds a boxed cell, so a program that binds one by reference boxes every
//!   typed property it binds by reference.
//! - Object parameters already pass boxed, so objects are widened for by-reference returns only.

use std::collections::{HashMap, HashSet};

use super::Checker;
use crate::types::{ClassInfo, InterfaceInfo, FunctionSig, PhpType};

/// Adds the typed properties that must be boxed to the pending promotions and returns the
/// declared types whose by-reference parameters have to read the boxed shape.
pub(super) fn box_shared_typed_properties(checker: &mut Checker) -> Vec<PhpType> {
    // Typed properties the program itself passes by reference.
    let bound = checker.reference_property_promotions.iter()
        .filter_map(|key| {
            let (_, (_, ty)) = checker.classes.get(&key.0)?.visible_property(&key.1)?;
            (ty != &PhpType::Mixed).then(|| (key.clone(), ty.clone()))
        })
        .collect::<Vec<_>>();
    // Evaluated code can bind any property by reference too, so it shares the same cell shape.
    if checker.program_names_unserialize || checker.program_contains_eval {
        let typed = typed_unserialize_reference_properties(&checker.classes, checker.program_contains_eval);
        checker.boxed_object_property_promotions.extend(typed.iter().cloned());
        checker.reference_property_promotions.extend(typed);
    }
    if checker.binds_element_references {
        let shared = bound.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>();
        checker.boxed_object_property_promotions.extend(shared);
    }
    // It can likewise bind any typed static, which `box_static_properties` then boxes.
    if checker.program_contains_eval {
        let typed = typed_static_properties(&checker.classes);
        checker.boxed_static_properties.extend(typed);
    }
    let boxed_names = checker.boxed_object_property_promotions.iter()
        .map(|(_, property)| property.as_str())
        .collect::<HashSet<_>>();
    let static_type = |checker: &Checker, key: &(String, String)| {
        checker.classes.get(&key.0)?.static_properties.iter()
            .find(|(name, _)| name == &key.1)
            .map(|(_, ty)| ty.clone())
    };
    let bound_statics = checker.raw_bound_static_properties.iter()
        .filter_map(|key| Some((key.clone(), static_type(checker, key)?)))
        .filter(|(_, ty)| ty != &PhpType::Mixed)
        .collect::<Vec<_>>();
    let mut widened = Vec::new();
    let boxed_instance_types = bound.iter()
        .filter(|((_, property), _)| boxed_names.contains(property.as_str()))
        .map(|(_, ty)| ty);
    let boxed_static_types = bound_statics.iter()
        .filter(|(key, _)| checker.boxed_static_properties.contains(key))
        .map(|(_, ty)| ty);
    for ty in boxed_instance_types.chain(boxed_static_types) {
        if !matches!(ty, PhpType::Object(_)) && !widened.contains(ty) {
            widened.push(ty.clone());
        }
    }
    // An object parameter already passes boxed, but a by-reference return of an object hands
    // out the property's own cell, so it has to read the boxed shape as well.
    for key in &checker.boxed_object_property_promotions {
        let property_type = checker.classes.get(&key.0)
            .and_then(|class| class.visible_property(&key.1))
            .map(|(_, (_, ty))| ty.clone());
        if let Some(ty @ PhpType::Object(_)) = property_type {
            if !widened.contains(&ty) {
                widened.push(ty);
            }
        }
    }
    let same_shape_statics = bound_statics.into_iter()
        .filter(|(_, ty)| !matches!(ty, PhpType::Object(_)) && widened.contains(ty))
        .map(|(key, _)| key);
    checker.boxed_static_properties.extend(same_shape_statics);
    let same_shape = bound.into_iter()
        .filter(|(_, ty)| !matches!(ty, PhpType::Object(_)) && widened.contains(ty))
        .map(|(key, _)| key);
    checker.boxed_object_property_promotions.extend(same_shape);
    widened
}

/// Gives every by-reference parameter, and by-reference return, of a widened declared type
/// the boxed property shape.
pub(crate) fn widen_by_ref_params(signature: &mut FunctionSig, widened: &[PhpType]) {
    if signature.by_ref_return && widened.contains(&signature.return_type) {
        signature.return_type = signature.return_type.boxed_property_type();
    }
    for ((_, ty), by_ref) in signature.params.iter_mut().zip(&signature.ref_params) {
        if *by_ref && !matches!(ty, PhpType::Object(_)) && widened.contains(ty) {
            *ty = ty.boxed_property_type();
        }
    }
}

/// Widens the signatures of every user function, method and interface contract the checker
/// recorded, so an implementation keeps the storage its interface declares.
pub(super) fn widen_declared_signatures(
    functions: &mut HashMap<String, FunctionSig>,
    classes: &mut HashMap<String, ClassInfo>,
    interfaces: &mut HashMap<String, InterfaceInfo>,
    widened: &[PhpType],
) {
    if widened.is_empty() {
        return;
    }
    let methods = classes.values_mut()
        .filter(|class| !class.is_internal)
        .flat_map(|class| class.methods.values_mut().chain(class.static_methods.values_mut()));
    let contracts = interfaces.values_mut()
        .flat_map(|interface| interface.methods.values_mut().chain(interface.static_methods.values_mut()));
    for signature in functions.values_mut().chain(methods).chain(contracts) {
        widen_by_ref_params(signature, widened);
    }
}

/// Lists the typed instance properties an `R:` in `unserialize()` data can bind by reference.
/// `write_restricted` adds `private(set)` and `protected(set)` ones, which evaluated code binds
/// from the scope that may write them.
fn typed_unserialize_reference_properties(
    classes: &HashMap<String, ClassInfo>,
    write_restricted: bool,
) -> Vec<(String, String)> {
    classes
        .iter()
        .flat_map(|(name, info)| {
            info.properties.iter().enumerate().filter_map(move |(index, (property, ty))| {
                let declaring = info.property_declaring_classes.get(property).unwrap_or(name);
                (ty != &PhpType::Mixed
                    && info.visible_property_index(property) == Some(index)
                    && info.property_slot_is_declared(index, property)
                    && !info.reference_properties.contains(property)
                    && !info.readonly_properties.contains(property)
                    && (write_restricted || !info.property_set_visibilities.contains_key(property))
                    && info.property_hooks.get(property).is_none_or(|hooks| !hooks.any())
                    && classes.get(declaring).is_some_and(|owner| !owner.is_internal))
                .then(|| (name.clone(), property.clone()))
            })
        })
        .collect()
}

/// Returns whether a type holds an elephc `array<T>` with an element type of its own. Such a
/// static stays raw, so eval keeps refusing to normalize elements native code reads unboxed.
fn has_typed_elements(ty: &PhpType) -> bool {
    match ty {
        PhpType::Array(element) => **element != PhpType::Mixed,
        PhpType::AssocArray { value, .. } => **value != PhpType::Mixed,
        PhpType::Union(members) => members.iter().any(has_typed_elements),
        _ => false,
    }
}

/// Lists the typed static properties of user classes, which evaluated code can bind by
/// reference and therefore have to be stored boxed like `mixed` ones.
pub(super) fn typed_static_properties(
    classes: &HashMap<String, ClassInfo>,
) -> Vec<(String, String)> {
    classes
        .iter()
        .filter(|(_, info)| !info.is_internal)
        .flat_map(|(name, info)| {
            info.static_properties.iter().filter_map(move |(property, ty)| {
                let declaring = info.static_property_declaring_classes.get(property).unwrap_or(name);
                (declaring == name
                    && ty != &PhpType::Mixed
                    && !has_typed_elements(ty)
                    && info.declared_static_properties.contains(property))
                .then(|| (name.clone(), property.clone()))
            })
        })
        .collect()
}
