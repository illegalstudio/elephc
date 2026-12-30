//! Purpose:
//! Rejects an interface named twice in one `implements` or `extends` list.
//! Shared by the class, enum and interface schema builders so the rule and message stay equal.
//!
//! Called from:
//! - `crate::checker::schema::{classes::interfaces, enums, interfaces}`
//!
//! Key details:
//! - Only a name repeated in the list is an error; `implements I, J` is valid when `J extends I`.
//! - PHP looks every listed interface up first, so an unknown name wins over a repeated one.

use std::collections::HashSet;

use elephc_core::errors::CompileError;
use elephc_chopper::syntax::names::php_symbol_key;
use elephc_chopper::syntax::span::Span;

/// Reports the first name in `listed` that repeats an earlier one, compared case-insensitively.
///
/// `kind` is PHP's word for the declaration (`Class`, `Enum` or `Interface`). Names in
/// `inherited` (the parent class's interfaces) may be repeated freely, as in PHP. Returns
/// `Ok(())` when `is_interface` rejects a listed name, leaving that error to the caller.
pub fn reject_repeated_interface(
    kind: &str,
    declaration: &str,
    listed: &[&str],
    inherited: &[String],
    is_interface: impl Fn(&str) -> bool,
    span: Span,
) -> Result<(), CompileError> {
    let mut seen = HashSet::new();
    let repeated = listed.iter().find(|name| {
        let key = php_symbol_key(name);
        !seen.insert(key.clone()) && !inherited.iter().any(|parent| php_symbol_key(parent) == key)
    });
    match repeated {
        Some(name) if listed.iter().all(|listed| is_interface(listed)) => Err(CompileError::new(
            span,
            &format!(
                "{} {} cannot implement previously implemented interface {}",
                kind, declaration, name,
            ),
        )),
        _ => Ok(()),
    }
}
