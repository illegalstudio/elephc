//! Purpose:
//! Home of the PHP `parse_ini_string` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_parse_ini_core` runs php-src's ini scanner and grammar natively and boxes the array
//!   it builds, or `false` after a syntax error or an invalid scanner mode, so the result is a
//!   fresh `Mixed`.
//! - The constants and `${name}` references of the text read tables the lowering emits from
//!   what the compilation knows: the program's global constants and its `get_cfg_var()`
//!   configuration (`crate::codegen::lower_inst::builtins::parse_ini`). Environment variables
//!   are read at run time.
//! - `check` refuses an array at the `bool` and `int` parameters, which the registry's own
//!   pass does not do for scalar types other than `string` (#2884).
//! - The arguments reach the lowering unconverted (`PreserveValues`): it binds all three by
//!   PHP's parameter rules, left to right, so a value known only at run time is refused or
//!   converted as PHP would, and the first refused argument is the one the `TypeError` names.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "parse_ini_string",
    check: check,
    semantics: crate::builtins::semantics::BuiltinSemantics {
        argument_lowering: crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues,
        ..crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::ParseIniString)
    },
}

/// Refuses what php's `string $ini_string`, `bool $process_sections` and `int $scanner_mode`
/// throw `TypeError` for when the argument is a statically known array, and answers the
/// declared `array|false`.
///
/// A checker hook skips the registry's own pass, so the hook runs the `string` refusal itself.
/// Scalars coerce in php's coercive mode, and a mixed value is left to the runtime.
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
