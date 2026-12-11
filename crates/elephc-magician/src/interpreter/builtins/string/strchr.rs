//! Purpose:
//! Declarative eval registry entry for `strchr`, PHP's alias of `strstr`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Both hooks forward to `strstr`'s binding through the shared alias hook.

eval_builtin! {
    contract: "strchr",
    area: String,
    direct: Alias,
    values: Alias,
}
