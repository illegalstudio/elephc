//! Purpose:
//! Declarative eval registry entry for `socket_get_status`, PHP's alias of `stream_get_meta_data`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Both hooks forward to `stream_get_meta_data`'s binding through the shared alias hook.

eval_builtin! {
    contract: "socket_get_status",
    area: Filesystem,
    direct: Alias,
    values: Alias,
}
