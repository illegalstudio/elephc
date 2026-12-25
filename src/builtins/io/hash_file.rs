//! Purpose:
//! Home of the PHP `hash_file` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - A stream URL (`compress.zlib://`, `php://memory`, `phar://`, ...) reads through the shared
//!   run-time dispatch `__rt_path_read_contents`, so the shared path-reader requirements link the
//!   decoders and bridges it can reach (all of them for a path known only at run time).
//! - `check` returns `Union(Str, Bool)` reflecting PHP behaviour where `hash_file`
//!   returns the digest string or `false` when the file cannot be read.
//! - The `check` hook links `elephc_crypto`: `hash_file` reads the file then hashes
//!   through the crypto bridge (full algorithm set, raw `$binary` output).
//! - The contract declares PHP's four parameters and caps `max_args` at 3, exactly as
//!   `hash` does: `$options` reaches the hash prelude's `__elephc_hash_file_opts` from a
//!   direct call only, and a callable wrapper keeps the three operands the backend lowers.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "hash_file",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::HashFile,
    ),
    requirements: crate::builtins::semantics::hash_file_requirements,
}

/// Returns `Union(Str, Bool)` and links `elephc_crypto` for the digest routine.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    for arg in cx.args {
        cx.checker.infer_type(arg, cx.env)?;
    }
    Ok(PhpType::Union(vec![PhpType::Str, PhpType::False]))
}
