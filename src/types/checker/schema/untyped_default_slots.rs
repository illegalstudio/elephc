//! Purpose:
//! Types untyped property slots whose defaults read class-like constants or enum cases.
//!
//! Called from:
//! - `super::defaults::validate_deferred_declaration_defaults()` once class-like schemas exist.
//!
//! Key details:
//! - Class schemas are built before enum cases exist, so an untyped slot is first typed
//!   syntactically: `public $p = E::A->name;` got the `int` guess for a property read and
//!   `public $p = E::A;` the `string` guess for a scoped constant, which lowering then refused
//!   to store. Typed slots are validated against their declaration instead (issue #566).
//! - Every class carries its own copy of inherited slots, so each class is retyped from its
//!   own defaults. Only the storage type changes; offsets and defaults stay as built.
//! - A default whose semantic type cannot be inferred keeps its syntactic type, and typing
//!   adds no compile-time warnings of its own. A default that reads a self-referencing
//!   constant fails inference (`infer_constant_initializer_type`), so its slot is left as built.

use crate::parser::ast::Expr;
use crate::types::deferred_defaults::default_value_depends_on_scoped_constant;
use crate::types::{PhpType, TypeEnv};

use super::super::Checker;

/// Replaces the syntactic type of untyped instance and static slots whose default depends on a
/// scoped constant with the type the default evaluates to.
pub(super) fn retype_untyped_scoped_constant_slots(checker: &mut Checker) {
    let mut class_names: Vec<String> = checker.classes.keys().cloned().collect();
    class_names.sort();
    for class_name in class_names {
        let Some(class) = checker.classes.get(&class_name) else { continue };
        let instance: Vec<_> = class.properties.iter().enumerate()
            .filter(|(index, (name, _))| !class.property_slot_is_declared(*index, name))
            .filter_map(|(index, (name, _))| {
                let default = class.defaults.get(index)?.as_ref()?;
                Some((index, declaring_class(&class.property_declaring_classes, name, &class_name), default.clone()))
            })
            .collect();
        let statics: Vec<_> = class.static_properties.iter().enumerate()
            .filter(|(_, (name, _))| !class.declared_static_properties.contains(name))
            .filter_map(|(index, (name, _))| {
                let default = class.static_defaults.get(index)?.as_ref()?;
                Some((index, declaring_class(&class.static_property_declaring_classes, name, &class_name), default.clone()))
            })
            .collect();
        let instance = semantic_slot_types(checker, instance);
        let statics = semantic_slot_types(checker, statics);
        let Some(class) = checker.classes.get_mut(&class_name) else { continue };
        for (index, ty) in instance {
            class.properties[index].1 = ty;
        }
        for (index, ty) in statics {
            class.static_properties[index].1 = ty;
        }
    }
}

/// Names the class whose scope a slot's default was written in, defaulting to `class_name`.
fn declaring_class(
    declaring: &std::collections::HashMap<String, String>,
    property: &str,
    class_name: &str,
) -> String {
    declaring.get(property).cloned().unwrap_or_else(|| class_name.to_string())
}

/// Infers the storage type of each scoped-constant default in its declaring class's scope.
/// Returns only the slots whose default could be typed semantically.
fn semantic_slot_types(
    checker: &mut Checker,
    slots: Vec<(usize, String, Expr)>,
) -> Vec<(usize, PhpType)> {
    let mut typed = Vec::new();
    for (index, owner, default) in slots {
        if !default_value_depends_on_scoped_constant(&default) {
            continue;
        }
        let previous_class = checker.current_class.replace(owner);
        let reported = checker.warnings.len();
        let inferred = checker.infer_type(&default, &TypeEnv::default());
        // Typing a slot is not a use of the constants it reads: a deprecated constant is
        // reported when the default is evaluated, as it was before this pass typed the slot.
        checker.warnings.truncate(reported);
        checker.current_class = previous_class;
        if let Ok(ty) = inferred {
            typed.push((index, super::classes::widen_false_literal_storage_type(ty)));
        }
    }
    typed
}
