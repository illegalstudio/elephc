//! Purpose:
//! Lowers the shared Error and Exception `__toString` bodies to PHP's Throwable text operation.
//!
//! Called from:
//! - Function-body lowering after normal parameter ownership and local setup.
//!
//! Key details:
//! - A real body fills the vtable slot, the interface tables, `_class_tostring_ptrs` and the
//!   method symbol together, so every string context reaches the same code and a user override
//!   replaces it like any other method.
//! - The operation borrows the receiver and returns a string the caller owns.

use crate::ir::{Effects, Immediate, Op, RuntimeCallTarget};
use crate::types::PhpType;
use super::context::LoweringContext;

/// Replaces only the two checker-provided bodies, leaving user overrides untouched.
pub(super) fn lower(ctx: &mut LoweringContext<'_, '_>) -> bool {
    let Some((class, method)) = ctx.owner_name().rsplit_once("::") else {
        return false;
    };
    if !matches!(class, "Error" | "Exception") || !method.eq_ignore_ascii_case("__toString") {
        return false;
    }
    let receiver = ctx.load_local("this", None);
    let text = ctx.emit_owned_value(
        Op::RuntimeCall,
        vec![receiver.value],
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ThrowableToString)),
        PhpType::Str,
        Effects::all(),
        None,
    );
    super::stmt::terminate_return(ctx, Some(text.value));
    true
}
