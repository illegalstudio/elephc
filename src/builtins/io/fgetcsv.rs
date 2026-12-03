//! Purpose:
//! Home of the PHP `fgetcsv` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `check` validates the `stream` argument is a stream resource and returns `Array<Str>`.
//! - `returns: Mixed` is used because the array type cannot be expressed through the
//!   scalar `returns:` field. Arguments are pre-inferred by the registry before the hook runs.
//! - The EIR hook raises PHP 8.4+'s `$escape` deprecation when `$escape` (operand 4) is
//!   omitted; see `crate::builtins::io::csv_support`.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "fgetcsv",
    check: check,
    semantics: crate::builtins::io::csv_support::csv_semantics(
        crate::ir::RuntimeFnId::Fgetcsv,
        lower,
    ),
}

/// Lowers `fgetcsv()` through the shared CSV hook; `$escape` is operand 4.
fn lower(
    ctx: &mut dyn crate::builtins::semantics::BuiltinLoweringContext,
    call: &crate::builtins::semantics::NormalizedBuiltinCall<'_>,
) -> Result<
    crate::builtins::semantics::LoweredBuiltinValue,
    crate::builtins::semantics::BuiltinLoweringError,
> {
    crate::builtins::io::csv_support::lower_csv_call(ctx, call, crate::ir::RuntimeFnId::Fgetcsv, 4)
}

/// Validates the stream argument is a stream resource and returns `Array<Str>|bool`.
///
/// The union is what makes the manual's own read loop terminate: `fgetcsv()` answers
/// `false` at end of file, and while the declared type was `Array<Str>` the runtime
/// returned an empty array instead — never `!== false`, so
/// `while (($row = fgetcsv($h)) !== false)` looped forever.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::io::common::ensure_stream_resource(
        cx.checker,
        cx.name,
        &cx.args[0],
        cx.env,
    )?;
    // `False`, not `Bool`: the guard narrowing strips an exact `False` member, so
    // `while (($row = fgetcsv($h)) !== false)` leaves `$row` an array in the body —
    // with `Bool` the union survives the guard and `count($row)` stops compiling.
    Ok(cx
        .checker
        .normalize_union_type(vec![PhpType::Array(Box::new(PhpType::Str)), PhpType::False]))
}
