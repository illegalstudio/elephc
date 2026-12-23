//! Purpose:
//! Home of the PHP `get_browser` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_get_browser` answers from the browscap table the program loads at startup from the
//!   `browscap` directive (`--ini` / `elephc.toml`), as php-src's module startup does.
//! - The answer is always boxed (`Mixed`): a `stdClass`, an array with `$return_array`, or
//!   `false`.
//! - The arguments reach the lowering unconverted (`PreserveValues`): it binds them by PHP's
//!   parameter rules, left to right, so a value known only at run time is refused or converted
//!   as PHP would (`crate::codegen::lower_inst::builtins::get_browser`).

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "get_browser",
    check: check,
    semantics: crate::builtins::semantics::BuiltinSemantics {
        argument_lowering: crate::builtins::semantics::BuiltinArgumentLowering::PreserveValues,
        ..crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::GetBrowser)
    },
}

/// Refuses a statically known array at `?string $user_agent` or `bool $return_array`; the
/// answer is a boxed `object|array|false`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let not_array = |_: &crate::parser::ast::Expr, ty: &PhpType| {
        !matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
    };
    crate::types::checker::builtins::reject_hooked_arg_type(cx, 0, "?string", not_array)?;
    crate::types::checker::builtins::reject_hooked_arg_type(cx, 1, "bool", not_array)?;
    Ok(PhpType::Mixed)
}
