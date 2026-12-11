//! Purpose:
//! Home of the PHP `fpow` builtin (PHP 8.4): its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - No `check` hook is needed: both operands are floats and the result is always `Float`.
//! - Unlike `pow()` and `**`, `fpow()` never throws: `fpow(0, -1)` is `INF`, as IEEE 754
//!   defines, which is what libm `pow` returns.

builtin! {
    contract: "fpow",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Fpow,
    ),
}
