//! Purpose:
//! Declarative eval registry entry for `socket_set_timeout`, PHP's alias of `stream_set_timeout`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Both hooks forward to `stream_set_timeout`'s binding through the shared alias hook.

eval_builtin! {
    contract: "socket_set_timeout",
    area: Filesystem,
    direct: Alias,
    values: Alias,
}
