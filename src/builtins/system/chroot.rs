//! Purpose:
//! Home of the PHP `chroot` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `$directory` binds as a `string` by PHP's rules at run time, through the caller's
//!   `strict_types`, so the arguments lower with `PreserveValues`: a raw value reaches the
//!   backend's string guard unconverted.
//! - A NUL byte in the path throws php's `ValueError` (the contract's `path_arguments` entry
//!   and the lowering's scan of a converted value).
//! - `__rt_chroot` warns `<strerror> (errno <n>)` when `chroot()` or the `chdir("/")` that follows
//!   fails, as php-src does.

use crate::builtins::semantics::{runtime_fn_semantics, BuiltinArgumentLowering, BuiltinSemantics};

builtin! {
    contract: "chroot",
    semantics: BuiltinSemantics {
        argument_lowering: BuiltinArgumentLowering::PreserveValues,
        ..runtime_fn_semantics(crate::ir::RuntimeFnId::Chroot)
    },
}
