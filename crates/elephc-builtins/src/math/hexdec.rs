//! Purpose:
//! Home of the PHP `hexdec` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - Matches php-src's signature `hexdec(string $hex_string): int|float`. The union return
//!   type cannot be spelled in the `builtin!` `returns:` field, so the declared type is
//!   `Mixed` (the shared codegen representation of a union) and the `check` hook supplies the
//!   precise `int|float` contract.
//! - Characters that are not hexadecimal digits are IGNORED rather than ending the scan, and the
//!   result widens to `float` once it would exceed `PHP_INT_MAX`; both behaviours live in the
//!   shared `__rt_base_to_number` runtime helper.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "hexdec",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Hexdec,
    ),
}

/// Returns `PhpType::Union([Int, Float])` for a `hexdec` call.
///
/// The `builtin!` macro cannot express a union return type inline, so the precise
/// `int|float` contract is supplied here. A value that fits `PHP_INT_MAX` is an `int`;
/// anything larger widens to `float`, which is only decidable at runtime.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Union(vec![PhpType::Int, PhpType::Float]))
}
