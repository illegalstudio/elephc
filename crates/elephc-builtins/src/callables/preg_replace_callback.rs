//! Purpose:
//! Home of the PHP `preg_replace_callback` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `lazy_check: true` is required: `contextual_closure_sig` injects `array<string>` for the
//!   closure's `$matches` parameter BEFORE the closure body is inferred. Pre-inference would
//!   mistype the closure. The check hook controls argument inference order.
//! - The actual check logic lives in the checker submodule
//!   `crate::checker_builtins::callables::preg_replace_callback::check`, which also
//!   enforces the arity guard independently (needed for the first-class-callable path).

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "preg_replace_callback",
    check: check,
    lazy_check: true,
    semantics: crate::semantics::with_argument_lowering(
        crate::semantics::runtime_fn_semantics(
            elephc_ir::RuntimeFnId::PregReplaceCallback,
        ),
        crate::semantics::BuiltinArgumentLowering::PregReplaceCallback,
    ),
}

/// Delegates to `check_preg_replace_callback_first_class_call`, which controls closure
/// argument inference order and injects `array<string>` as the contextual type for
/// `$matches` before the closure body is inferred.
///
/// That function lives in the checker's callables module (re-exported as `pub(crate)` from
/// `types::checker::builtins`) and is already used for the first-class-callable path; the
/// home simply reuses it so both paths share the same implementation.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::checker_builtins::check_preg_replace_callback_first_class_call(
        cx.checker,
        cx.args,
        cx.span,
        cx.env,
    )
}
