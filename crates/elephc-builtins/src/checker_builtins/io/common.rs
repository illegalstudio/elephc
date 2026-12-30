//! Purpose:
//! Type-checks PHP IO builtin common helpers and signatures.
//! Validates argument categories, resource handling, and return types before codegen sees calls.
//!
//! Called from:
//! - `crate::checker_builtins::io::common::ensure_stream_resource()` — used by
//!   check hooks in `src/builtins/io/` (fstat, stream_socket_shutdown, stream_socket_get_name,
//!   stream_socket_sendto, stream_socket_enable_crypto, stream_socket_accept,
//!   stream_socket_recvfrom, stream_filter_append, stream_filter_prepend, flock, and others).
//!
//! Key details:
//! - Return types and diagnostics must stay aligned with `elephc_core::signatures` and builtin codegen emitters.

use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::Expr;
use {elephc_core::value_model::PhpType, elephc_core::value_model::TypeEnv};

/// Validates that `arg` is a stream resource (or a type that accepts a stream resource).
///
/// Emits a type error if the argument is not a compatible stream type. Widened to
/// `pub(crate)` so `fstat`'s check hook in `src/builtins/io/fstat.rs` can call it;
/// `streams.rs` continues to use it via `super::common::ensure_stream_resource`.
pub fn ensure_stream_resource(
    checker: &mut dyn elephc_resolver::checker_access::CheckerAccess,
    name: &str,
    arg: &Expr,
    env: &TypeEnv,
) -> Result<(), CompileError> {
    let actual = checker.infer_type(arg, env)?;
    let expected = PhpType::stream_resource();
    if stream_arg_accepts(checker, &expected, &actual) {
        Ok(())
    } else {
        Err(CompileError::new(
            arg.span,
            &format!("{}() expects resource, got {}", name, actual),
        ))
    }
}

/// Checks whether `actual` can satisfy a stream resource expectation.
///
/// Returns true if `checker.type_accepts(expected, actual)` is true, if `actual` is `Mixed`,
/// or if `actual` is a `Union` containing at least one resource-accepting member while all
/// members are either resource-accepting or `Bool`. Called only by `ensure_stream_resource`.
fn stream_arg_accepts(checker: &dyn elephc_resolver::checker_access::CheckerAccess, expected: &PhpType, actual: &PhpType) -> bool {
    if checker.type_accepts(expected, actual) || matches!(actual, PhpType::Mixed) {
        return true;
    }
    match actual {
        PhpType::Union(members) => {
            let has_resource = members
                .iter()
                .any(|member| checker.type_accepts(expected, member));
            let only_resource_or_false = members
                .iter()
                .all(|member| {
                    checker.type_accepts(expected, member)
                        || matches!(member, PhpType::Bool | PhpType::False)
                });
            has_resource && only_resource_or_false
        }
        _ => false,
    }
}
