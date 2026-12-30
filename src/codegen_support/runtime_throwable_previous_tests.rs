//! Root-side test for `codegen_support::runtime::data::throwable_previous`: it needs the
//! full type checker (`crate::types::check`), which only exists in the root crate.

#![allow(unused_imports, unused_variables, unused_mut, dead_code, non_snake_case)]

use std::collections::HashMap;

use crate::codegen_support::runtime::data::throwable_previous::{
    emit_previous_slots, previous_slot_descriptor,
};
use crate::types::PhpType;

/// Verifies physical slot selection, boxed/reference flags, and sparse class-id tables.
#[test]
fn previous_descriptors_preserve_storage_and_class_id_holes() {
    let tokens = crate::lexer::tokenize("<?php class PreviousLayout { public int $prefix = 1; public ?Throwable $previous = null; }").unwrap();
    let program = crate::parser::parse(&tokens).unwrap();
    let checked = crate::types::check(&program).unwrap();
    let mut class = checked.classes["PreviousLayout"].clone();
    assert_eq!(previous_slot_descriptor(&class), 25);
    class.properties.push(("previous".into(), PhpType::Object("Throwable".into())));
    assert_eq!(previous_slot_descriptor(&class), 25, "a shadow must not replace the base field");
    class.property_reference_slots = vec![false, true, false];
    assert_eq!(previous_slot_descriptor(&class), 27);
    class.properties[1].1 = PhpType::Object("Throwable".into());
    assert_eq!(previous_slot_descriptor(&class), 26);
    let mut out = String::new();
    emit_previous_slots(&mut out, Some(2), &HashMap::from([(2, &class)]));
    assert!(out.ends_with("_class_previous_slots:\n    .quad 0\n    .quad 0\n    .quad 26\n"));
    class.properties.clear();
    assert_eq!(previous_slot_descriptor(&class), 0);
}
