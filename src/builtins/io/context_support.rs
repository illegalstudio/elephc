//! Purpose:
//! The static check of the `?resource $context` parameter that directory builtins share.
//!
//! Called from:
//! - The `check` hooks of `dir()` and `scandir()` in `crate::builtins::io`.
//!
//! Key details:
//! - A value of a type that can be neither a resource nor null is refused here with php's
//!   `TypeError` text; one whose type is known only at run time is checked by the lowering
//!   (`crate::codegen::lower_inst::builtins::io::directory_object`).

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

/// Refuses the argument at `index` when its static type cannot bind to `?resource $context`.
/// An omitted argument is accepted.
pub(crate) fn check_context_argument(cx: &mut BuiltinCheckCtx, index: usize) -> Result<(), CompileError> {
    if cx.args.len() <= index || cx.argument_was_omitted(index) {
        return Ok(());
    }
    let context = cx.checker.infer_type(&cx.args[index], cx.env)?;
    if context_may_bind(&context) {
        return Ok(());
    }
    Err(CompileError::new(
        cx.args[index].span,
        &format!(
            "{}(): Argument #{} ($context) must be of type resource or null, {} given",
            cx.name,
            index + 1,
            crate::types::diagnostic_names::php_type_name(&context)
        ),
    ))
}

/// Whether a value of static type `ty` can bind to PHP's `?resource $context`: a resource, null,
/// or a type whose run-time value is only known then (`mixed`, a union holding one of the two).
fn context_may_bind(ty: &PhpType) -> bool {
    match ty {
        PhpType::Resource(_) | PhpType::Void | PhpType::Mixed => true,
        PhpType::Union(members) => members.iter().any(context_may_bind),
        _ => false,
    }
}
