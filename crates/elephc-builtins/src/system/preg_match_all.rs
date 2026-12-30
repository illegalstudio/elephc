//! Purpose:
//! Home of the PHP `preg_match_all` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - The third param `matches` is by-reference (`ref matches: Mixed = DefaultSpec::EmptyArray`).
//! - Optional `$flags` accepts `PREG_PATTERN_ORDER`, `PREG_SET_ORDER`,
//!   `PREG_OFFSET_CAPTURE`, and `PREG_UNMATCHED_AS_NULL`; optional `$offset` starts
//!   the search at a byte offset.
//! - `lazy_check: true` suppresses the registry's default pre-inference loop so the hook
//!   can infer pattern, subject, and flags while skipping write-only `$matches`.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::ExprKind;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "preg_match_all",
    check: check,
    lazy_check: true,
    semantics: crate::semantics::with_argument_lowering(
        crate::semantics::runtime_fn_semantics(elephc_ir::RuntimeFnId::PregMatchAll),
        crate::semantics::BuiltinArgumentLowering::PositionalRegex,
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
    if let Some(matches) = cx.args.get(2) {
        if !cx.argument_was_omitted(2) && !matches!(matches.kind, ExprKind::Variable(_)) {
            return Err(CompileError::new(matches.span,
                "preg_match_all(): non-local $matches destinations are not supported"));
        }
    }
    for index in 3..cx.args.len().min(5) {
        cx.checker.infer_type(&cx.args[index], cx.env)?;
    }
    Ok(PhpType::Mixed)
}
