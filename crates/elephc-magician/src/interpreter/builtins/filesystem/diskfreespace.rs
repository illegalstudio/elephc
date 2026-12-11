//! Purpose:
//! Declarative eval registry entry for `diskfreespace`, PHP's alias of `disk_free_space`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Both hooks forward to `disk_free_space`'s binding through the shared alias hook.

eval_builtin! {
    contract: "diskfreespace",
    area: Filesystem,
    direct: Alias,
    values: Alias,
}
