//! Purpose:
//! Home of the PHP `array_multisort` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The contract is php's `array_multisort(&$array, &...$rest)`: a by-reference first array and a
//!   by-reference tail. The `ref` markers are mandatory for in-place mutation.
//! - The name resolver rewrites every call except two variables or properties to
//!   `__elephc_array_multisort` (`crate::array_gradual_prelude`), which takes any number of arrays
//!   and sort flags. Of the two-operand calls that reach this builtin, the lowering
//!   (`compat_preludes`) keeps the native helper for two integer arrays or two boxed values and sends
//!   the rest (hashes, string or float arrays, an integer flag) to the same helper.
//! - `check` accepts every operand type: whether it is an array or a flag is php's run-time answer.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "array_multisort",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ArrayMultisort,
    ),
}

/// Infers every operand and returns `Ok(PhpType::Bool)`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    for index in 0..cx.args.len() {
        cx.checker.infer_type(&cx.args[index], cx.env)?;
    }
    Ok(PhpType::Bool)
}
