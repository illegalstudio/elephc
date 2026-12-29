//! Purpose:
//! The checks and link requirements `highlight_string()`, `highlight_file()`, `show_source()`
//! and `php_strip_whitespace()` share.
//!
//! Called from:
//! - The four builtin homes in `crate::builtins::system`.
//!
//! Key details:
//! - The result type is the lowering's mode, so it must agree with
//!   `crate::codegen::lower_inst::builtins::highlight`: `Bool` echoes, `Str` returns the text,
//!   and `Mixed` boxes the answer and reads `$return` at run time.

use crate::builtins::semantics::{BuiltinRequirement, BuiltinRequirementInput};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

/// Refuses a statically known array at the string parameter or at `bool $return`, then types
/// the call: `Bool` for a literal `false`, `returned` for a literal `true` (`Str` when the
/// builtin cannot fail, `Mixed` for a file builtin's `string|false`), `Mixed` otherwise.
/// A spread the planner could not expand at compile time may carry `$return` whatever its
/// position, so it makes the call `Mixed`: the lowering then binds the flag at run time.
pub(super) fn check_highlight(cx: &mut BuiltinCheckCtx, returned: PhpType) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::reject_hooked_array_args_at_string_params(cx)?;
    crate::types::checker::builtins::reject_hooked_arg_type(cx, 1, "bool", |_, ty| {
        !matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
    })?;
    if cx.args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        return Ok(PhpType::Mixed);
    }
    Ok(match cx.args.get(1).map(|flag| &flag.kind) {
        Some(ExprKind::BoolLiteral(true)) => returned,
        Some(ExprKind::BoolLiteral(false)) | None => PhpType::Bool,
        Some(_) => PhpType::Mixed,
    })
}

/// Resolves what a file highlighter links: the tokenizer bridge, and what the name reads
/// through as an include does (`parse_ini_file_requirements`).
pub(super) fn highlight_file_requirements(input: &BuiltinRequirementInput<'_>) -> Vec<BuiltinRequirement> {
    let mut requirements = vec![BuiltinRequirement::Bridge("elephc_tokenizer")];
    requirements.extend(crate::builtins::semantics::parse_ini_file_requirements(input));
    requirements
}
