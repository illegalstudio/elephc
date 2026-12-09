//! Purpose:
//! Home of the PHP `preg_match_all` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The third param `matches` is by-reference (`ref matches: Mixed = DefaultSpec::EmptyArray`).
//! - Optional `$flags` accepts `PREG_PATTERN_ORDER`, `PREG_SET_ORDER`,
//!   `PREG_OFFSET_CAPTURE`, and `PREG_UNMATCHED_AS_NULL`; optional `$offset` starts
//!   the search at a byte offset.
//! - `lazy_check: true` suppresses the registry's default pre-inference loop so the hook
//!   can infer pattern, subject, and flags while skipping write-only `$matches`.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "preg_match_all",
    check: check,
    lazy_check: true,
    semantics: crate::builtins::semantics::with_argument_lowering(
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::PregMatchAll),
        crate::builtins::semantics::BuiltinArgumentLowering::PositionalRegex,
    ),
}

/// Validates optional `$matches` / `$flags` / `$offset` and returns the match-count type.
///
/// Infers the pattern, subject, flags, and offset arguments. `$matches` is write-only and
/// is not inferred here. Shared by-reference validation rejects non-lvalues;
/// unsupported non-local destinations receive an explicit diagnostic instead of count-only execution.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    super::preg_match::check_capture_output_storage(cx)?;
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    cx.checker.infer_type(&cx.args[1], cx.env)?;
    if cx.args.len() >= 3
        && !cx.argument_was_omitted(2)
        && !cx
            .checker
            .is_by_ref_argument_lvalue(&cx.args[2], cx.env)?
    {
        return Err(CompileError::new(
            cx.args[2].span,
            "preg_match_all() parameter $matches must be passed a variable",
        ));
    }
    for index in 3..cx.args.len().min(5) {
        cx.checker.infer_type(&cx.args[index], cx.env)?;
    }
    if crate::builtins::system::preg_match::preg_pattern_can_fail(&cx.args[0]) {
        return Ok(PhpType::Union(vec![PhpType::Int, PhpType::False]));
    }
    Ok(PhpType::Int)
}
