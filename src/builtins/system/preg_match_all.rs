//! Purpose:
//! Home of the PHP `preg_match_all` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `check` returns `Union(Int, False)` like php-src: the match count, or `false`
//!   on error (bad pattern, invalid offset). `lazy_check: true` skips inference of
//!   the by-ref `$matches` out-parameter, which is undefined before the call.

use crate::builtins::spec::{BuiltinCheckCtx, DefaultSpec};
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

builtin! {
    name: "preg_match_all",
    area: System,
    params: [pattern: Str, subject: Str, ref matches: Mixed = crate::builtins::spec::DefaultSpec::EmptyArray, flags: Int = crate::builtins::spec::DefaultSpec::Int(0), offset: Int = crate::builtins::spec::DefaultSpec::Int(0)],
    returns: Mixed,
    check: check,
    lazy_check: true,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::PregMatchAll,
    ),
    summary: "Performs a global regular expression match and returns the number of matches.",
}

/// Validates `preg_match_all()` and returns its `int|false` result type.
///
/// Infers the pattern, subject, flags, and offset arguments but deliberately skips
/// inference of args[2] (`$matches`), a write-only by-ref out-parameter.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    cx.checker.infer_type(&cx.args[1], cx.env)?;
    if cx.args.len() >= 3 && !matches!(cx.args[2].kind, ExprKind::Variable(_)) {
        return Err(CompileError::new(
            cx.args[2].span,
            "preg_match_all() parameter $matches must be passed a variable",
        ));
    }
    for arg in cx.args.iter().skip(3) {
        cx.checker.infer_type(arg, cx.env)?;
    }
    Ok(cx.checker.normalize_union_type(vec![PhpType::Int, PhpType::False]))
}
