//! Purpose:
//! Declarative eval registry entry for `socket_set_blocking`, PHP's alias of `stream_set_blocking`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Both hooks forward to `stream_set_blocking`'s binding through the shared alias hook.

eval_builtin! {
    contract: "socket_set_blocking",
    area: Filesystem,
    direct: Alias,
    values: Alias,
}
