//! Purpose:
//! Implements trait validation logic for flattened class metadata.
//! Applies PHP trait composition rules before object inference and method checks consume class schemas.
//!
//! Called from:
//! - `crate::types::traits`
//!
//! Key details:
//! - Merge and validation rules must report conflicts early because downstream class metadata is treated as canonical.

use std::collections::HashSet;

use elephc_core::errors::CompileError;
use elephc_chopper::syntax::names::php_symbol_key;
use elephc_chopper::syntax::parser::ast::{ClassMethod, ClassProperty};
use elephc_chopper::syntax::span::Span;

/// Validates that `properties` and `methods` within one class or trait body
/// have no duplicate names (case-sensitive). Used to catch direct member conflicts
/// before trait expansion. Returns `Ok(())` or a fatal `CompileError`.
pub fn validate_direct_members(
    properties: &[ClassProperty],
    methods: &[ClassMethod],
    span: Span,
    owner_name: &str,
) -> Result<(), CompileError> {
    let mut seen_props = HashSet::new();
    for property in properties {
        if !seen_props.insert(property.name.clone()) {
            return Err(CompileError::new(
                span,
                &format!("Duplicate property declaration in {}: {}", owner_name, property.name),
            ));
        }
    }
    validate_direct_method_duplicates(methods, span, owner_name)
}

/// Validates that `methods` within one class or trait body have no duplicate
/// (name, is_static) keys. Used during merge to catch direct method conflicts
/// before they can be hidden by trait aliasing or insteadof adaptation.
/// Returns `Ok(())` or a fatal `CompileError`.
pub fn validate_direct_method_duplicates(
    methods: &[ClassMethod],
    span: Span,
    owner_name: &str,
) -> Result<(), CompileError> {
    let mut seen = HashSet::new();
    for method in methods {
        let key = (php_symbol_key(&method.name), method.is_static);
        if !seen.insert(key) {
            return Err(CompileError::new(
                span,
                &format!("Duplicate method declaration in {}: {}", owner_name, method.name),
            ));
        }
    }
    Ok(())
}
