//! Purpose:
//! Declarative eval registry entry for `set_file_buffer`, PHP's alias of `stream_set_write_buffer`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Both hooks forward to `stream_set_write_buffer`'s binding through the shared alias hook.

eval_builtin! {
    contract: "set_file_buffer",
    area: Filesystem,
    direct: Alias,
    values: Alias,
}
