//! Purpose:
//! Home of the PHP `define` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `check` validates that the first argument is a string literal and registers the
//!   constant's type in `checker.constants` as a compile-time side effect.
//! - The hook calls `infer_type` on the value argument to obtain its type for registration.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::define_storage::{cell_read_type, DefineStorage};
use crate::types::PhpType;

builtin! {
    contract: "define",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Define,
    ),
}

/// Validates that the first argument is a string literal and registers the constant.
///
/// Checks that `constant_name` is a `StringLiteral` expression (AOT requirement);
/// infers the type of `value`; and registers the constant's name→type mapping in
/// `checker.constants` so that subsequent `defined()` and `constant()` calls see it.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let name_str = match &cx.args[0].kind {
        ExprKind::StringLiteral(s) => s.clone(),
        _ => {
            return Err(CompileError::new(
                cx.span,
                "define() first argument must be a string literal",
            ));
        }
    };
    let ty = cx.checker.infer_type(&cx.args[1], cx.env)?;
    let key = name_str.trim_start_matches('\\').to_string();
    let ty = match cx.checker.define_storage.get(&key) {
        Some(DefineStorage::MixedCell) => {
            cx.checker.define_types.insert(key, PhpType::Mixed);
            cx.checker.constants.insert(name_str, PhpType::Mixed);
            return Ok(PhpType::Bool);
        }
        Some(DefineStorage::Cell) => {
            let read = cell_read_type(&cx.args[1].kind, &ty);
            // A body checked again with wider locals may store a value of another type.
            let slot = cx.checker.define_types.entry(key).or_insert_with(|| read.clone());
            if *slot != read {
                *slot = PhpType::Mixed;
                cx.checker.constants.insert(name_str, PhpType::Mixed);
                return Ok(PhpType::Bool);
            }
            if read == PhpType::Mixed { ty } else { read }
        }
        _ => {
            cx.checker.define_types.entry(key).or_insert_with(|| ty.clone());
            ty
        }
    };
    cx.checker.constants.entry(name_str).or_insert(ty);
    Ok(PhpType::Bool)
}
