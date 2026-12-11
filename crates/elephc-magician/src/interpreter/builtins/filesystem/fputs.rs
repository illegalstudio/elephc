//! Purpose:
//! Declarative eval registry entry for `fputs`, PHP's alias of `fwrite`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Both hooks forward to `fwrite`'s binding through the shared alias hook.

eval_builtin! {
    contract: "fputs",
    area: Filesystem,
    direct: Alias,
    values: Alias,
}
