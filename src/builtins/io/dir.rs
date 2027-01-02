//! Purpose:
//! Home of the PHP `dir` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `dir()` is php-src's `opendir()` with `createobject` set: the same open, then a `Directory`
//!   object holding the path and the handle (`crate::codegen::lower_inst::builtins::io::lower_dir`).
//! - `$directory` binds as a `string` by PHP's rules at run time, through the caller's
//!   `strict_types`, so the arguments lower with `PreserveValues`: a raw value reaches the
//!   backend's string guard unconverted, and a `Stringable` object converts there.
//! - A NUL byte in the path throws PHP's `ValueError` (the contract's `path_arguments` entry
//!   and the lowering's scan of a converted value).
//! - `$context` binds as `resource|null`: `check` refuses a value of another known type with
//!   PHP's `TypeError`, and the lowering checks a `mixed` value at run time. elephc's directory
//!   streams take no context, so an accepted one is not used, as for `opendir()`.

use crate::builtins::semantics::{runtime_fn_semantics, BuiltinArgumentLowering, BuiltinSemantics};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "dir",
    check: check,
    semantics: BuiltinSemantics {
        argument_lowering: BuiltinArgumentLowering::PreserveValues,
        ..runtime_fn_semantics(crate::ir::RuntimeFnId::Dir)
    },
}

/// Returns `Directory|false`, refusing a `$context` whose static type can be neither a resource
/// nor null.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    super::context_support::check_context_argument(cx, 1)?;
    Ok(cx.checker.normalize_union_type(vec![
        PhpType::Object("Directory".to_string()),
        PhpType::False,
    ]))
}
