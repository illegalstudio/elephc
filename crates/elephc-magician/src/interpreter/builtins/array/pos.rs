//! Purpose:
//! Declarative eval registry entry for `pos`, PHP's alias of `current`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Both hooks forward to `current`'s binding through the shared alias hook.

eval_builtin! {
    contract: "pos",
    area: Array,
    direct: Alias,
    values: Alias,
}
