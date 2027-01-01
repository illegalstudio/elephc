//! Purpose:
//! Home of PHP's `header_remove` builtin and its web response-state semantics.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - An omitted or null name clears all pending response headers; a supplied name removes matching headers
//!   case-insensitively without changing the response status.

builtin! {
    contract: "header_remove",
    semantics: semantics(),
}

/// Keeps the nullable operand boxed: its null is tested by the backend at run time.
const fn semantics() -> crate::builtins::semantics::BuiltinSemantics {
    let mut semantics =
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::HeaderRemove);
    semantics.argument_lowering =
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveNullable;
    semantics
}
