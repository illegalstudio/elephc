//! Purpose:
//! Eval registry entry for `passthru`.
//!
//! Called from:
//! - `crate::interpreter::builtins::network_env` by-value dispatch.
//!
//! Key details:
//! - Source and dynamic calls write `$result_code` back through the command path that
//!   `exec.rs` owns.

eval_builtin! {
    contract: "passthru",
    area: NetworkEnv,
    direct: none,
    values: NetworkEnv,
}
