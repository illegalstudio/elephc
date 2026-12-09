//! Purpose:
//! Lowers the shared Error and Exception constructor bodies to a layout-aware EIR operation.
//!
//! Called from:
//! - Function-body lowering after normal parameter ownership and local setup.
//!
//! Key details:
//! - Inherited constructors must work on both compact builtins and ordinary subclass objects.
//! - The native operation borrows parameters; ordinary function cleanup owns their shadows.

use crate::ir::{Effects, Immediate, Op, RuntimeCallTarget};
use super::context::LoweringContext;

/// Replaces only the two checker-provided constructor bodies, leaving user overrides untouched.
///
/// The checker's body is a prologue (the argument-count check and the "message given" flag, see
/// `builtin_types::exception`), lowered as ordinary statements before the native initialization.
pub(super) fn lower(ctx: &mut LoweringContext<'_, '_>, body: &[crate::parser::ast::Stmt]) -> bool {
    let Some((class, method)) = ctx.owner_name().rsplit_once("::") else {
        return false;
    };
    if !matches!(class, "Error" | "Exception") || !method.eq_ignore_ascii_case("__construct") {
        return false;
    }
    super::numeric_storage::lower_body(ctx, body);
    let operands = [
        "this",
        "message",
        "code",
        "previous",
        crate::codegen_support::throwable_layout::MESSAGE_GIVEN_PARAM,
    ]
    .into_iter()
        .map(|name| ctx.load_local(name, None).value).collect();
    ctx.emit_void(
        Op::RuntimeCall,
        operands,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ThrowableInitialize)),
        Effects::all(),
        None,
    );
    true
}
