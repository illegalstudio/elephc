//! Purpose:
//! Home of the PHP `sys_getloadavg` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_sys_getloadavg` reads the three load averages with libc `getloadavg()`, as
//!   php-src does, and boxes them as a list of floats, or `false` when libc fails.
//! - The result type is pinned to `Mixed` for the checker and EIR, as for `getopt()`: the
//!   contract's `array|false` would refuse the answer where PHP code passes it to an `array`
//!   parameter, which PHP accepts unless the value is `false`.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinResultType, BuiltinSemanticInput, BuiltinSemantics,
};
use crate::types::PhpType;

builtin! {
    contract: "sys_getloadavg",
    semantics: sys_getloadavg_semantics(),
}

/// Builds runtime-call semantics whose result keeps the boxed array-or-false payload.
const fn sys_getloadavg_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(crate::ir::RuntimeFnId::SysGetloadavg);
    semantics.result_type = BuiltinResultType::Shared(mixed_result);
    semantics
}

/// Returns Mixed because the result is a list, or `false` when libc fails.
fn mixed_result(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::Mixed
}
