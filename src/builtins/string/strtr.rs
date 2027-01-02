//! Purpose:
//! Home of the PHP `strtr` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - php-src exposes one function with two shapes: `strtr($string, $from, $to)` translates
//!   bytes pairwise (truncated to the shorter of `$from`/`$to`), and `strtr($string, $pairs)`
//!   applies replacement pairs longest-match-first in a single left-to-right pass.
//! - `$from` is declared `Mixed` because it is `array|string` in php-src; the check hook
//!   enforces php-src's own `TypeError` wording at compile time, where elephc can already see
//!   the argument's type.
//! - The native pair path reads string values straight out of the runtime hash; a call with
//!   other or gradual values is lowered to `crate::str_replace_prelude`, which converts them.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinEffects, BuiltinSemanticInput, BuiltinSemantics,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::PhpType;

builtin! {
    contract: "strtr",
    check: check,
    semantics: strtr_semantics(),
}

/// Builds runtime semantics whose effects depend on the pair values the call can hand over.
const fn strtr_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(crate::ir::RuntimeFnId::Strtr);
    semantics.effects = BuiltinEffects::Shared(strtr_effects);
    semantics
}

/// Keeps the native effects only when no operand can run PHP code. A `__toString()` operand or
/// pair value can do anything, and an array pair value warns.
fn strtr_effects(input: &BuiltinSemanticInput<'_>) -> crate::ir::Effects {
    let scalar = |ty: &PhpType| {
        matches!(
            ty,
            PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Void
        )
    };
    let string_pairs = |ty: &PhpType| {
        matches!(
            ty,
            PhpType::Array(value) | PhpType::AssocArray { value, .. }
                if matches!(value.codegen_repr(), PhpType::Str | PhpType::Never)
        )
    };
    // With source arguments (the AST optimizer) `arg_types` are declared types, which say
    // nothing about the value, so only literals are trusted. EIR hands over operand types.
    let literal = |arg: &Expr| {
        matches!(
            arg.kind,
            ExprKind::StringLiteral(_) | ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
        )
    };
    let quiet = if input.args.is_empty() {
        match input.arg_types {
            [string, pairs] => scalar(string) && string_pairs(pairs),
            [string, from, to] => scalar(string) && scalar(from) && scalar(to),
            _ => false,
        }
    } else {
        input.args.iter().all(literal)
    };
    if quiet {
        crate::ir::RuntimeFnId::Strtr.effects()
    } else {
        crate::ir::RuntimeFnId::Sprintf.effects()
    }
}

/// Validates the `strtr` call shape and returns its `string` result type.
///
/// Argument types are inferred by the common registry dispatch path before this hook fires,
/// and arity is pre-validated by the registry. The two-argument form requires an array
/// `$from`, and the three-argument form requires a string `$from`;
/// both mismatches carry php-src's own `TypeError` wording.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let from = cx.checker.infer_type(from_argument(cx.args), cx.env)?;
    if cx.args.len() >= 3 {
        if matches!(from, PhpType::Array(_) | PhpType::AssocArray { .. }) {
            return Err(CompileError::new(
                cx.span,
                "strtr(): Argument #2 ($from) must be of type string, array given",
            ));
        }
        return Ok(PhpType::Str);
    }
    // A gradual `$from` is converted and checked by the helper the call is lowered to.
    let may_be_pairs = match &from {
        PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Iterable
        | PhpType::Mixed => true,
        PhpType::Union(members) => members
            .iter()
            .any(|member| matches!(member, PhpType::Array(_) | PhpType::AssocArray { .. })),
        _ => false,
    };
    if !may_be_pairs {
        return Err(CompileError::new(
            cx.span,
            "strtr(): Argument #2 ($from) must be of type array, string given",
        ));
    }
    Ok(PhpType::Str)
}

/// Returns the `$from` argument expression from a call's source-order argument list.
///
/// A `from:` named argument is matched by name first so `strtr($s, from: [...])` validates
/// like the positional spelling; otherwise the second positional argument is used. The
/// registry guarantees at least two arguments before this hook runs, so the caller always
/// gets an expression back.
fn from_argument(args: &[crate::parser::ast::Expr]) -> &crate::parser::ast::Expr {
    for arg in args {
        if let ExprKind::NamedArg { name, value } = &arg.kind {
            if name == "from" {
                return value;
            }
        }
    }
    args.iter()
        .filter(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. }))
        .nth(1)
        .unwrap_or(&args[args.len() - 1])
}
