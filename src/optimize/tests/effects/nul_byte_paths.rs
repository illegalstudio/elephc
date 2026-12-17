//! Purpose:
//! Regression tests for the optimizer effect model of builtins that refuse a NUL byte in a
//! path or command argument.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A builtin whose `path_args` use the `Throw` policy can raise `ValueError`, so a call whose
//!   argument may hold a NUL byte must be `may_throw`; otherwise a surrounding `try`/`catch` whose
//!   only statement is that call could be pruned.
//! - A string literal without a NUL byte cannot throw and keeps the call non-throwing.
//! - The `ReturnFalse` policy (`is_file`, `filesize`, ...) never throws.

use super::*;

/// Builds a direct call to `name` over the given arguments.
fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::new(
        ExprKind::FunctionCall {
            name: Name::from(name),
            args,
        },
        Span::dummy(),
    )
}

/// Builds a string literal expression.
fn string(text: &str) -> Expr {
    Expr::new(ExprKind::StringLiteral(text.to_string()), Span::dummy())
}

/// A throwing path argument that may hold a NUL byte makes the call `may_throw`.
#[test]
fn test_throwing_path_call_with_unknown_argument_may_throw() {
    for name in ["file_get_contents", "unlink", "mkdir", "realpath", "exec"] {
        assert!(
            expr_effect(&call(name, vec![Expr::var("path")])).may_throw,
            "{name}($path) can throw a ValueError"
        );
    }
    assert!(expr_effect(&call("rename", vec![string("a"), Expr::var("to")])).may_throw);
    assert!(expr_effect(&call("file_put_contents", vec![string("a\0b"), string("x")])).may_throw);
}

/// A literal path without a NUL byte never makes the NUL policy add a throw: the call's effects
/// equal those of the same call over a builtin that declares no path arguments for that slot.
#[test]
fn test_literal_path_without_nul_byte_adds_no_throw() {
    use crate::builtins::semantics::{resolve_builtin_effects, BuiltinSemanticInput};
    use crate::ir::Effects;
    let def = crate::builtins::registry::lookup("realpath").unwrap();
    let literal = [string(".")];
    let literal_input = BuiltinSemanticInput {
        name: "realpath",
        args: &literal,
        arg_types: &[crate::types::PhpType::Str],
        span: Span::dummy(),
        semantic_profile: elephc_semantics::SemanticProfile::PERMISSIVE,
        source_mode: crate::source::SourceMode::Php,
    };
    let nul_literal = [string("a\0b")];
    let nul_input = BuiltinSemanticInput {
        name: "realpath",
        args: &nul_literal,
        arg_types: &[crate::types::PhpType::Str],
        span: Span::dummy(),
        semantic_profile: elephc_semantics::SemanticProfile::PERMISSIVE,
        source_mode: crate::source::SourceMode::Php,
    };
    let crate::builtins::semantics::BuiltinEffects::Static(declared) = def.spec.semantics.effects
    else {
        panic!("realpath declares static effects");
    };
    assert_eq!(
        resolve_builtin_effects(def, &literal_input),
        declared,
        "a clean literal must leave the declared effects untouched"
    );
    assert!(resolve_builtin_effects(def, &nul_input).contains(Effects::MAY_THROW));
}

/// The `false`-answering family never throws on a NUL byte.
#[test]
fn test_false_family_path_call_never_adds_a_throw() {
    for name in ["is_file", "file_exists", "is_dir"] {
        let with_variable = expr_effect(&call(name, vec![Expr::var("path")])).may_throw;
        let with_literal = expr_effect(&call(name, vec![string("x")])).may_throw;
        assert_eq!(with_variable, with_literal, "{name}() must not gain a throw from the NUL policy");
    }
}
