//! Purpose:
//! Home of the PHP `mail` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The arguments bind by PHP's rules at run time, through the caller's `strict_types`, so they
//!   lower with `PreserveValues`: a raw value reaches the backend's guards unconverted.
//! - The message goes to the `sendmail_path` command through `popen()`, so the builtin is
//!   host-only: the checker refuses it for a target whose sandbox forbids spawning a process.
//! - `mail()` refuses a NUL byte in every string argument, but in php's binding order, so the
//!   lowering checks them and the contract has no `path_arguments` entry.

use crate::builtins::semantics::{host_only_runtime_fn_semantics, BuiltinArgumentLowering, BuiltinSemantics};

builtin! {
    contract: "mail",
    semantics: BuiltinSemantics {
        argument_lowering: BuiltinArgumentLowering::PreserveValues,
        ..host_only_runtime_fn_semantics(crate::ir::RuntimeFnId::Mail)
    },
}
