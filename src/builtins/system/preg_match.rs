//! Purpose:
//! Home of the PHP `preg_match` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The third param `matches` is a by-reference array output and the optional flags and offset
//!   parameters follow PHP's public five-parameter signature.
//! - `lazy_check: true` suppresses the registry's default pre-inference loop so the hook
//!   can infer args[0] and args[1] (pattern and subject) while deliberately skipping
//!   inference of args[2] (`$matches`). `$matches` is a write-only output parameter;
//!   it is not declared before the call and inferring it would produce an
//!   "Undefined variable" error.
//! - `check` validates that args[2] (when present) is a `Variable` expression; passing
//!   a non-variable to the by-ref `$matches` param is a compile error.
//! - A literal pattern with the `u` modifier returns `int|false`: an invalid UTF-8 subject fails.
//! - A call that passes `$flags` or `$offset` (see `uses_extended_capture()`) fills
//!   `$matches` with boxed Mixed cells, because `PREG_OFFSET_CAPTURE` and
//!   `PREG_UNMATCHED_AS_NULL` produce arrays and nulls.
//! - So does a capturing `preg_match()` whose pattern may report a `(*MARK:name)` (see
//!   `pattern_may_report_mark()`): PHP then adds a string-keyed `MARK` entry, and only the
//!   boxed `array<mixed>` form may hold hash storage behind an indexed static type. The
//!   typed `array<string>` form is kept for a literal pattern without backtracking verbs.
//! - `preg_match_all()` keeps the typed `array<array<string>>` matrix only for a literal pattern
//!   without named groups and without a potential `(*MARK)` verb. A named capture group or mark
//!   verb makes the runtime build a hash-backed matrix whose cells are boxed Mixed, so the call
//!   takes the boxed form too (`pattern_declares_named_capture_group()`).
//! - Checker, EIR lowering and the backend all key the output representation on
//!   `preg_match_uses_boxed_capture()`, through `capture_output_type()`, which also types
//!   the `preg_match_all()` output.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

builtin! {
    contract: "preg_match",
    check: check,
    lazy_check: true,
    semantics: crate::builtins::semantics::with_argument_lowering(
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::PregMatch),
        crate::builtins::semantics::BuiltinArgumentLowering::PositionalRegex,
    ),
}

/// Infers every input while leaving the by-reference capture destination write-only.
///
/// Infers args[0] (pattern) and args[1] (subject) to trigger type-environment side
/// effects, but deliberately skips inference of args[2] (`$matches`) because it is a
/// write-only output parameter that is undefined before the call. Shared call validation
/// owns l-value enforcement for the by-reference destination.
/// The result is PHP `int|false`: `1` or `0` for a completed search, and `false` when
/// the pattern is invalid or uses the removed `/e` modifier.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    check_capture_output_storage(cx)?;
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
            "preg_match() parameter $matches must be passed a variable",
        ));
    }
    for index in 3..cx.args.len().min(5) {
        cx.checker.infer_type(&cx.args[index], cx.env)?;
    }
    Ok(PhpType::Union(vec![PhpType::Int, PhpType::False]))
}

/// Returns whether a preg call with this pattern can report failure in its RESULT.
///
/// php returns false (or null for the replace family) when the pattern does not compile, and
/// when a match fails outright -- a subject that is not valid UTF-8 under `u`. The compiler has
/// no PCRE of its own, so every call is typed for the failure value (see the body); the
/// literal-pattern classifiers that once narrowed some calls were removed with that rule.
pub(crate) fn preg_pattern_can_fail(pattern: &crate::parser::ast::Expr) -> bool {
    // PCRE2 compiles the pattern at run time and the compiler has no PCRE of its own, so no
    // literal is known to compile: a lookbehind it rejects, a quantifier it cannot repeat, a
    // `(*VERB)` it does not know. php answers false (null for the replace family) for each, and
    // `preg_match_all()` with an `$offset` past the subject answers false too, so every call is
    // typed for the failure value instead of keeping a narrow result that would hand back the
    // subject, an empty array or a raw error count.
    let _ = pattern;
    true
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

/// Resolves the `$pattern` argument and returns whether `predicate` accepts it.
///
/// Literal indexed spreads are flattened and static string-keyed spreads count as the named
/// arguments they expand to, matching `passes_parameter_from()`.
fn pattern_argument_satisfies(
    args: &[crate::parser::ast::Expr],
    predicate: impl FnOnce(Option<&crate::parser::ast::Expr>) -> bool,
) -> bool {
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
    predicate(pattern)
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
    pattern_argument_satisfies(args, |pattern| {
        !matches!(pattern.map(|expr| &expr.kind), Some(ExprKind::StringLiteral(text)) if !text.contains("(*"))
    })
}

/// Returns true when a literal `$pattern` declares a named capture group (`(?<name>`,
/// `(?'name'` or `(?P<name>`), which makes PHP list every capture under its name before its
/// number.
///
/// Non-literal patterns may carry a name and are boxed by `pattern_may_report_mark()`; escaped
/// parentheses and the `(?<=`/`(?<!` lookbehind forms are not group names.
pub(crate) fn pattern_declares_named_capture_group(args: &[crate::parser::ast::Expr]) -> bool {
    pattern_argument_satisfies(args, |pattern| {
        let Some(expr) = pattern else {
            return false;
        };
        let ExprKind::StringLiteral(pattern) = &expr.kind else {
            return false;
        };
        let bytes = pattern.as_bytes();
        let mut index = 0usize;
        while index + 2 < bytes.len() {
            if bytes[index] == b'\\' {
                index += 2;                                                 // an escaped byte cannot open a group
                continue;
            }
            if bytes[index] != b'(' || bytes[index + 1] != b'?' {
                index += 1;
                continue;
            }
            let rest = &bytes[index + 2..];
            let named = match rest.first() {
                Some(b'<') => !matches!(rest.get(1), Some(b'=' | b'!')),     // `(?<=` and `(?<!` are lookbehind
                Some(b'\'') => true,
                Some(b'P') => matches!(rest.get(1), Some(b'<')),
                _ => false,
            };
            if named {
                return true;
            }
            index += 2;
        }
        false
    })
}

/// Returns the type a `preg_match()` / `preg_match_all()` call writes to `$matches`, or `None`
/// for any other builtin.
///
/// The typed forms have one fixed shape: `array<string>` for `preg_match()`, and the
/// `PREG_PATTERN_ORDER` matrix `array<array<string>>` for `preg_match_all()`. Passing `$flags`
/// or `$offset` selects the boxed form, because the flags decide the shape at run time, and so
/// does a pattern that may report a mark or declare a named capture group: `preg_match_all()`
/// then builds a hash-backed matrix with boxed cells instead of the typed numbered rows.
/// Checker, EIR lowering and the backend all key the output representation on this function.
pub(crate) fn capture_output_type(
    canonical: &str,
    args: &[crate::parser::ast::Expr],
) -> Option<PhpType> {
    let boxed = match canonical {
        "preg_match" => preg_match_uses_boxed_capture(args),
        "preg_match_all" => {
            uses_extended_capture(args)
                || pattern_may_report_mark(args)
                || pattern_declares_named_capture_group(args)
        }
        _ => return None,
    };
    let element = match canonical {
        "preg_match" if boxed => PhpType::Mixed,
        "preg_match_all" if boxed => PhpType::Mixed,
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

/// Rejects capture writes that would replace a frozen scalar reference with an array pointer.
pub(super) fn check_capture_output_storage(cx: &BuiltinCheckCtx) -> Result<(), CompileError> {
    let Some(argument) = cx.args.get(2).filter(|_| !cx.argument_was_omitted(2)) else { return Ok(()); };
    let ExprKind::Variable(name) = &argument.kind else { return Ok(()); };
    if cx.checker.active_ref_params.contains(name)
        && !cx.checker.boxed_ref_aliased_locals.contains(name)
        && cx.env.get(name).is_some_and(|ty| matches!(ty.codegen_repr(),
            PhpType::Int | PhpType::Bool | PhpType::Float | PhpType::Str))
    {
        return Err(CompileError::new(argument.span,
            "regex capture output cannot retype a native reference"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::ast::Expr;
    use crate::span::Span;

    /// Builds a positional string-literal argument.
    fn literal(text: &str) -> Expr {
        Expr::new(ExprKind::StringLiteral(text.into()), Span::dummy())
    }

    /// Builds a positional variable argument.
    fn variable(name: &str) -> Expr {
        Expr::new(ExprKind::Variable(name.into()), Span::dummy())
    }

    /// Builds a named argument.
    fn named(name: &str, value: Expr) -> Expr {
        Expr::new(ExprKind::NamedArg { name: name.into(), value: Box::new(value) }, Span::dummy())
    }

    /// Returns the `$matches` type of a `preg_match()` call with these arguments.
    fn output(args: &[Expr]) -> PhpType {
        capture_output_type("preg_match", args).expect("preg_match has a capture type")
    }

    /// A literal pattern without a backtracking verb keeps the typed `array<string>` capture.
    #[test]
    fn literal_pattern_without_verbs_keeps_the_typed_capture() {
        let typed = PhpType::Array(Box::new(PhpType::Str));
        assert_eq!(output(&[literal("/(a)(b)?/"), variable("s"), variable("m")]), typed);
        assert_eq!(
            output(&[named("subject", variable("s")), named("pattern", literal("/a/")), named("matches", variable("m"))]),
            typed
        );
    }

    /// A pattern that may report a mark selects the boxed `array<mixed>` capture: a literal
    /// with any `(*` verb, and every pattern that is not a literal.
    #[test]
    fn pattern_that_may_report_a_mark_selects_the_boxed_capture() {
        let boxed = PhpType::Array(Box::new(PhpType::Mixed));
        for pattern in ["/a(*MARK:x)/", "{^(?|/a(*:1)|/b(*:2))$}", "/a(*PRUNE:p)b/", "/(*UTF8)a/"] {
            assert_eq!(output(&[literal(pattern), variable("s"), variable("m")]), boxed, "{pattern}");
        }
        assert_eq!(output(&[variable("regex"), variable("s"), variable("m")]), boxed);
        assert_eq!(
            output(&[named("matches", variable("m")), named("subject", variable("s")), named("pattern", variable("regex"))]),
            boxed
        );
        let spread = Expr::new(ExprKind::Spread(Box::new(variable("args"))), Span::dummy());
        assert_eq!(output(&[spread]), boxed);
    }

    /// Without `$matches` nothing is captured, so a pattern that may report a mark does not
    /// move a count-only call to the boxed helper; `$flags` and `$offset` still do.
    #[test]
    fn count_only_call_stays_off_the_boxed_helper() {
        assert!(!preg_match_uses_boxed_capture(&[variable("regex"), variable("s")]));
        assert!(!preg_match_uses_boxed_capture(&[literal("/a(*MARK:x)/"), variable("s")]));
        assert!(preg_match_uses_boxed_capture(&[variable("regex"), variable("s"), variable("m")]));
        assert!(preg_match_uses_boxed_capture(&[
            literal("/a/"),
            variable("s"),
            variable("m"),
            Expr::new(ExprKind::IntLiteral(0), Span::dummy()),
        ]));
    }

    /// `preg_match_all()` keeps the typed matrix only for a literal pattern that declares no
    /// named group and cannot report a `MARK`; a named group, mark-capable literal or runtime
    /// pattern selects the boxed `array<mixed>` matrix, matching the runtime's hash-backed
    /// storage.
    #[test]
    fn preg_match_all_capture_type_follows_the_pattern_shape() {
        let matrix = capture_output_type("preg_match_all", &[literal("/(\\d)(\\w)/"), variable("s"), variable("m")])
            .expect("preg_match_all has a capture type");
        assert!(is_capture_matrix(&matrix));
        let boxed = PhpType::Array(Box::new(PhpType::Mixed));
        for args in [
            vec![literal("/(?<word>\\w+)/"), variable("s"), variable("m")],
            vec![literal("/(?'word'\\w+)/"), variable("s"), variable("m")],
            vec![literal("/(?P<word>\\w+)/"), variable("s"), variable("m")],
            vec![literal("/a(*MARK:x)/"), variable("s"), variable("m")],
            vec![variable("regex"), variable("s"), variable("m")],
        ] {
            assert_eq!(capture_output_type("preg_match_all", &args), Some(boxed.clone()), "{args:?}");
        }
        // Lookbehind and escaped parentheses are not named capture groups.
        for pattern in ["/(?<=a)b/", "/(?<!a)b/", "/(\\(?<x>/"] {
            let args = [literal(pattern), variable("s"), variable("m")];
            let capture = capture_output_type("preg_match_all", &args).expect("capture type");
            assert!(is_capture_matrix(&capture), "{pattern}");
        }
    }
}
