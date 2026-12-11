//! Purpose:
//! Declarative eval registry entry for `doubleval`, PHP's alias of `floatval`.
//!
//! Called from:
//! - `crate::interpreter::builtins::types`.
//!
//! Key details:
//! - Both hooks forward to `floatval`'s binding through the shared alias hook.

eval_builtin! {
    contract: "doubleval",
    area: Types,
    direct: Alias,
    values: Alias,
}
