//! Purpose:
//! Home of the PHP `parse_ini_file` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_parse_ini_file` opens the file as php's include does (`include_path`, the executing
//!   script's directory, the local stream wrappers) and hands its bytes to
//!   `__rt_parse_ini_core`, which boxes the array it builds, or `false` after an open failure,
//!   a syntax error or an invalid scanner mode, so the result is a fresh `Mixed`.
//! - An include refuses every URL wrapper, so the call links only what a `compress.*://`,
//!   `php://filter` or `phar://` name reads through (`parse_ini_file_requirements`).
//! - `check` refuses an array at the `bool` and `int` parameters, as `parse_ini_string`'s does
//!   (#2884).
//! - The arguments reach the lowering unconverted (`PreserveValues`): it binds all three by
//!   PHP's parameter rules, left to right, then refuses a name with a NUL byte or an empty one,
//!   so a value known only at run time is refused or converted as PHP would.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "parse_ini_file",
    check: check,
    semantics: crate::builtins::semantics::BuiltinSemantics {
        argument_lowering: crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues,
        ..crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::ParseIniFile)
    },
    requirements: crate::builtins::semantics::parse_ini_file_requirements,
}

/// Refuses what php's `string $filename`, `bool $process_sections` and `int $scanner_mode`
/// throw `TypeError` for when the argument is a statically known array, and answers the
/// declared `array|false`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::reject_hooked_array_args_at_string_params(cx)?;
    for (index, expected) in [(1, "bool"), (2, "int")] {
        crate::types::checker::builtins::reject_hooked_arg_type(cx, index, expected, |_, ty| {
            !matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
        })?;
    }
    Ok(crate::builtins::registry::lookup(cx.name)
        .map(|def| def.return_type.clone())
        .unwrap_or(PhpType::Mixed))
}
