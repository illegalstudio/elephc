//! Purpose:
//! Home of the PHP `preg_match` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The third param `matches` is by-reference (`ref matches: Mixed = DefaultSpec::EmptyArray`),
//!   matching the golden signature where `ref_params[2] = true`.
//! - `lazy_check: true` suppresses the registry's default pre-inference loop so the hook
//!   can infer args[0] and args[1] (pattern and subject) while deliberately skipping
//!   inference of args[2] (`$matches`). `$matches` is a write-only output parameter;
//!   it is not declared before the call and inferring it would produce an
//!   "Undefined variable" error.
//! - `check` validates that args[2] (when present) is a `Variable` expression; passing
//!   a non-variable to the by-ref `$matches` param is a compile error.

use crate::builtins::spec::{BuiltinCheckCtx, DefaultSpec};
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

builtin! {
    name: "preg_match",
    area: System,
    params: [pattern: Str, subject: Str, ref matches: Mixed = DefaultSpec::EmptyArray, flags: Int = crate::builtins::spec::DefaultSpec::Int(0), offset: Int = crate::builtins::spec::DefaultSpec::Int(0)],
    returns: Int,
    check: check,
    lazy_check: true,
    semantics: crate::builtins::semantics::with_argument_lowering(
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::PregMatch),
        crate::builtins::semantics::BuiltinArgumentLowering::PositionalRegex,
    ),
    summary: "Performs a regular expression match.",
}

/// Validates that `$matches`, when supplied, is a variable expression.
///
/// Infers args[0] (pattern) and args[1] (subject) to trigger type-environment side
/// effects, but deliberately skips inference of args[2] (`$matches`) because it is a
/// write-only output parameter that is undefined before the call. Passing a non-variable
/// (such as a literal or function call) to `$matches` is a compile-time error.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    cx.checker.infer_type(&cx.args[1], cx.env)?;
    if cx.args.len() == 3 && !matches!(cx.args[2].kind, ExprKind::Variable(_)) {
        return Err(CompileError::new(
            cx.args[2].span,
            "preg_match() parameter $matches must be passed a variable",
        ));
    }
    Ok(cx.checker.normalize_union_type(vec![PhpType::Int, PhpType::False]))
}

/// Returns true when a source-order `preg_match()` / `preg_match_all()` argument list passes
/// `$flags` or `$offset`.
///
/// Such calls run through the boxed-Mixed capture helper, so `$matches` becomes
/// `array<mixed>` instead of the typed three-argument form.
pub(crate) fn uses_extended_capture(args: &[crate::parser::ast::Expr]) -> bool {
    passes_parameter_from(args, &["flags", "offset"], 3)
}

/// Returns true when a source-order `preg_match()` argument list writes the boxed
/// `array<mixed>` capture instead of the typed `array<string>` one.
///
/// That is a call that passes `$flags` or `$offset`, or one that passes `$matches` with a
/// pattern that may report a mark: `MARK` is a string key, so a marked match returns hash
/// storage, which only the boxed form's consumers dispatch on at run time.
pub(crate) fn preg_match_uses_boxed_capture(args: &[crate::parser::ast::Expr]) -> bool {
    uses_extended_capture(args)
        || (passes_parameter_from(args, &["matches"], 2) && pattern_may_report_mark(args))
}

/// Returns true unless the `$pattern` argument is a string literal without a backtracking
/// verb, the only patterns known at compile time to report no mark.
///
/// PCRE2 reports a mark for `(*MARK:name)`, `(*:name)` and the named forms of `(*PRUNE)`,
/// `(*SKIP)`, `(*THEN)` and `(*COMMIT)`, which all start with `(*`. A literal containing
/// `(*` for another reason (an escaped parenthesis, a start-of-pattern option) only takes
/// the boxed form without need. Every non-literal pattern, and a pattern passed through a
/// spread, may carry a verb.
pub(crate) fn pattern_may_report_mark(args: &[crate::parser::ast::Expr]) -> bool {
    let positional = crate::types::call_args::expand_planned_positional_spreads(args);
    let args = crate::types::call_args::expand_static_assoc_spread_args(
        positional.as_deref().unwrap_or(args),
    );
    let pattern = args.iter().enumerate().find_map(|(index, arg)| match &arg.kind {
        ExprKind::NamedArg { name, value } if name.as_str() == "pattern" => Some(value.as_ref()),
        ExprKind::NamedArg { .. } | ExprKind::Spread(_) => None,
        _ if index == 0 => Some(arg),
        _ => None,
    });
    !matches!(pattern.map(|expr| &expr.kind), Some(ExprKind::StringLiteral(text)) if !text.contains("(*"))
}

/// Returns the type a `preg_match()` / `preg_match_all()` call writes to `$matches`, or `None`
/// for any other builtin.
///
/// The typed forms have one fixed shape: `array<string>` for `preg_match()`, and the
/// `PREG_PATTERN_ORDER` matrix `array<array<string>>` for `preg_match_all()`. Passing `$flags`
/// or `$offset` selects the boxed form, because the flags decide the shape at run time, and
/// so does a `preg_match()` pattern that may report a mark (`preg_match_uses_boxed_capture()`).
/// Checker, EIR lowering and the backend all key the output representation on this function.
pub(crate) fn capture_output_type(
    canonical: &str,
    args: &[crate::parser::ast::Expr],
) -> Option<PhpType> {
    let element = match canonical {
        "preg_match" if preg_match_uses_boxed_capture(args) => PhpType::Mixed,
        "preg_match_all" if uses_extended_capture(args) => PhpType::Mixed,
        "preg_match" => PhpType::Str,
        "preg_match_all" => PhpType::Array(Box::new(PhpType::Str)),
        _ => return None,
    };
    Some(PhpType::Array(Box::new(element)))
}

/// Returns whether `ty` is the typed `preg_match_all()` capture, `array<array<string>>`.
pub(crate) fn is_capture_matrix(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Array(row)
        if matches!(row.as_ref(), PhpType::Array(cell) if **cell == PhpType::Str))
}

/// Returns true when a source-order argument list may pass a parameter at or after
/// `first_index`, positionally or through one of the `named` parameters.
///
/// Literal indexed spreads are flattened and static string-keyed spreads count as the
/// named arguments they expand to; any other spread conservatively counts as passing.
pub(crate) fn passes_parameter_from(
    args: &[crate::parser::ast::Expr],
    named: &[&str],
    first_index: usize,
) -> bool {
    let positional = crate::types::call_args::expand_planned_positional_spreads(args);
    let args = crate::types::call_args::expand_static_assoc_spread_args(
        positional.as_deref().unwrap_or(args),
    );
    args.iter().enumerate().any(|(index, arg)| match &arg.kind {
        ExprKind::NamedArg { name, .. } => named.contains(&name.as_str()),
        ExprKind::Spread(_) => true,
        _ => index >= first_index,
    })
}
