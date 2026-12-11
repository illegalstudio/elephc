//! Purpose:
//! Declarative eval registry entry for `key_exists`, PHP's alias of `array_key_exists`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Both hooks forward to `array_key_exists`'s binding through the shared alias hook.

eval_builtin! {
    contract: "key_exists",
    area: Array,
    direct: Alias,
    values: Alias,
}
