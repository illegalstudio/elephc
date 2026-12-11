//! Purpose:
//! Declarative eval registry entry for `stream_register_wrapper`, PHP's alias of `stream_wrapper_register`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Both hooks forward to `stream_wrapper_register`'s binding through the shared alias hook.

eval_builtin! {
    contract: "stream_register_wrapper",
    area: Filesystem,
    direct: Alias,
    values: Alias,
}
