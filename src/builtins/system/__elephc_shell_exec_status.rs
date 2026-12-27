//! Purpose:
//! Home of the internal `__elephc_shell_exec_status` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - Reads the raw `pclose()` wait status that `__rt_shell_exec` stores in
//!   `_shell_exec_status`; the `exec`/`system`/`passthru` preludes call it right after
//!   `__elephc_exec`, so the value belongs to that command.
//! - Pure-data builtin: the `Int` return type is fully determined by the declaration.

builtin! {
    contract: "__elephc_shell_exec_status",
    semantics: crate::builtins::semantics::host_only_runtime_fn_semantics(
        crate::ir::RuntimeFnId::ShellExecStatus,
    ),
}
