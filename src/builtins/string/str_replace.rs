//! Purpose:
//! Home of the PHP `str_replace` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The native runtime replaces one string in one string. Array operands and the
//!   by-reference `$count` are lowered to `crate::str_replace_prelude` helpers.
//! - The result follows the subject: `string`, `array` or `mixed`; `str_ireplace` shares that.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinEffects, BuiltinResultType, BuiltinSemanticInput,
    BuiltinSemantics, BuiltinValidation,
};
use crate::types::PhpType;

builtin! {
    contract: "str_replace",
    semantics: str_replace_semantics(),
}


/// The result type both replacement builtins share.
pub(super) const RESULT_TYPE: BuiltinResultType =
    BuiltinResultType::Shared(subject_shaped_result_type);

/// The effects both replacement builtins share.
pub(super) const EFFECTS: BuiltinEffects = BuiltinEffects::Shared(str_replace_effects);

/// Builds runtime semantics whose result follows php's subject-shaped return type.
const fn str_replace_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(crate::ir::RuntimeFnId::StrReplace);
    semantics.result_type = RESULT_TYPE;
    semantics.effects = EFFECTS;
    semantics.validation = VALIDATION;
    semantics
}

/// The validation both replacement builtins share.
pub(super) const VALIDATION: BuiltinValidation = BuiltinValidation::Shared(refuse_dynamic_count);

/// Refuses a dynamic property as `$count` unless its object and name are read without side
/// effects: they are evaluated again when the count is assigned after the call.
fn refuse_dynamic_count(input: &BuiltinSemanticInput<'_>) -> Result<(), CompileError> {
    let count = input.args.iter().enumerate().find_map(|(position, arg)| match &arg.kind {
        ExprKind::NamedArg { name, value } => (name == "count").then_some(value.as_ref()),
        _ => (position == 3).then_some(arg),
    });
    let plain = |part: &Expr| {
        matches!(
            part.kind,
            ExprKind::Variable(_) | ExprKind::This | ExprKind::StringLiteral(_)
        )
    };
    if count.is_some_and(|count| {
        matches!(&count.kind, ExprKind::DynamicPropertyAccess { object, property }
            if !(plain(object) && plain(property)))
    }) {
        return Err(CompileError::new(
            input.span,
            &format!(
                "{}(): Argument #4 ($count) as a dynamic property needs a variable object and name",
                input.name
            ),
        ));
    }
    Ok(())
}

/// Adds the write of the by-reference `$count` to the four-argument form's effects.
fn str_replace_effects(input: &BuiltinSemanticInput<'_>) -> crate::ir::Effects {
    let mut base = crate::ir::RuntimeFnId::StrReplace.effects();
    // The helper raises php's `TypeError` and "Array to string conversion" warning.
    if input.arg_types.iter().any(may_be_array) {
        base |= crate::ir::Effects::MAY_THROW | crate::ir::Effects::MAY_WARN;
    }
    if input.args.len() >= 4 {
        base | crate::ir::Effects::WRITES_HEAP | crate::ir::Effects::WRITES_LOCAL
    } else {
        base
    }
}

/// Returns whether a value of type `ty` can be an array at run time.
fn may_be_array(ty: &PhpType) -> bool {
    match ty {
        PhpType::Mixed | PhpType::Iterable | PhpType::Array(_) | PhpType::AssocArray { .. } => true,
        PhpType::Union(members) => members.iter().any(may_be_array),
        _ => false,
    }
}

/// Returns PHP's `array` for an array subject, `mixed` for one that may be either, and `string`
/// for a subject that cannot be an array.
pub(crate) fn subject_shaped_result_type(input: &BuiltinSemanticInput<'_>) -> PhpType {
    // A run-time spread can hand over an array subject its element type does not show.
    if input
        .args
        .iter()
        .any(|arg| matches!(arg.kind, crate::parser::ast::ExprKind::Spread(_)))
    {
        return PhpType::Mixed;
    }
    match input.arg_types.get(2) {
        Some(PhpType::Array(_) | PhpType::AssocArray { .. }) => PhpType::php_array(),
        Some(subject) if subject.is_php_array() => PhpType::php_array(),
        Some(subject) if may_be_array(subject) => PhpType::Mixed,
        _ => PhpType::Str,
    }
}
