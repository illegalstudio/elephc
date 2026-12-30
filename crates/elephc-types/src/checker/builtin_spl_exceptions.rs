//! Purpose:
//! Injects SPL exception classes into checker metadata.
//! Models the standard hierarchy as builtin subclasses of `Exception`.
//!
//! Called from:
//! - `crate::checker::driver`
//! - `elephc_optimize::exception_flow` shares the parent edges for AST-only hierarchy construction.
//!
//! Key details:
//! - These classes inherit behavior from `Exception`; only their nominal hierarchy is inserted here.


use elephc_core::ast_probe::SPL_EXCEPTION_HIERARCHY;
use std::collections::HashMap;

use elephc_core::errors::CompileError;
use crate::traits::FlattenedClass;

use super::builtin_types::InterfaceDeclInfo;


/// Injects SPL exception class declarations into the checker metadata.
///
/// Inserts a flat class hierarchy for all standard SPL exception types
/// (`LogicException`, `RuntimeException`, and their subclasses) into both
/// `interface_map` and `class_map`. Each class is inserted as a minimal
/// marker subclass that inherits only its nominal parent — constructor,
/// `getMessage`, and message-property behavior is provided transitively by
/// `Exception` at runtime.
///
/// # Errors
/// Returns `CompileError` if any SPL exception name is already present in
/// `interface_map` or `class_map`, except for `RuntimeException` which the
/// check skips (it is allowed to be redefined).
///
/// # Inputs
/// - `interface_map`: maps interface names to declaration info; checked for conflicts.
/// - `class_map`: maps class names to flattened class metadata; populated with SPL exceptions.
/// - `wanted`: the names `builtin_throwable_gate` found the program able to reach. The
///   REDECLARATION CHECK STILL RUNS OVER THE WHOLE HIERARCHY regardless, so a user class named
///   `DomainException` is rejected exactly as before whether or not the gate wanted ours.
pub fn inject_builtin_spl_exceptions(
    interface_map: &mut HashMap<String, InterfaceDeclInfo>,
    class_map: &mut HashMap<String, FlattenedClass>,
    wanted: &std::collections::HashSet<String>,
) -> Result<(), CompileError> {
    for (name, _) in SPL_EXCEPTION_HIERARCHY {
        if *name == "RuntimeException" && class_map.contains_key(*name) {
            continue;
        }
        if interface_map.contains_key(*name) || class_map.contains_key(*name) {
            return Err(CompileError::new(
                elephc_chopper::syntax::span::Span::dummy(),
                &format!("Cannot redeclare built-in SPL exception: {}", name),
            ));
        }
    }

    for (name, parent) in SPL_EXCEPTION_HIERARCHY {
        if class_map.contains_key(*name) || !wanted.contains(*name) {
            continue;
        }
        class_map.insert(
            (*name).to_string(),
            FlattenedClass {
                name: (*name).to_string(),
                span: elephc_chopper::syntax::span::Span::dummy(),
                extends: Some((*parent).to_string()),
                implements: Vec::new(),
                is_abstract: false,
                is_final: false,
                is_readonly_class: false,
                properties: Vec::new(),
                methods: Vec::new(),
                attributes: Vec::new(),
                constants: Vec::new(),
                used_traits: Vec::new(),
                trait_aliases: Vec::new(),
            },
        );
    }

    Ok(())
}

#[cfg(test)]
pub fn hierarchy_for_gate() -> &'static [(&'static str, &'static str)] {
    SPL_EXCEPTION_HIERARCHY
}

