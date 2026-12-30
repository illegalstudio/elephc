//! Purpose:
//! Describes physical previous-exception slots for non-compact Throwable objects.
//!
//! Called from:
//! - `super::user::emit_runtime_data_user()`.
//!
//! Key details:
//! - Offset low bits encode boxed storage and a property-reference indirection.
//! - Physical slot order selects the inherited field before any private shadow.

use std::collections::HashMap;

use elephc_core::class_schema::ClassInfo;
use elephc_core::value_model::PhpType;

/// Emits a bounded class-id table, preserving holes left by class reachability pruning.
pub fn emit_previous_slots(
    out: &mut String,
    max_class_id: Option<u64>,
    classes: &HashMap<u64, &ClassInfo>,
) {
    let count = max_class_id.map_or(0, |id| id + 1);
    out.push_str(".p2align 3\n.globl _class_previous_slot_count\n_class_previous_slot_count:\n");
    out.push_str(&format!("    .quad {count}\n"));
    out.push_str(".globl _class_previous_slots\n_class_previous_slots:\n");
    for id in 0..count {
        let descriptor = classes.get(&id).map_or(0, |class| previous_slot_descriptor(class));
        out.push_str(&format!("    .quad {descriptor}\n"));
    }
}

/// Encodes one physical slot; zero means this class has no previous-exception field.
pub fn previous_slot_descriptor(class: &ClassInfo) -> u64 {
    let Some((index, (name, ty))) = class.properties.iter().enumerate()
        .find(|(_, (name, _))| name == "previous") else {
        return 0;
    };
    let boxed = u64::from(matches!(ty.codegen_repr(), PhpType::Mixed));
    let reference = u64::from(class.property_slot_is_reference(index, name));
    (8 + index as u64 * 16) | boxed | (reference << 1)
}
