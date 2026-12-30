//! Purpose:
//! Home of the PHP `array_reduce` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The initial value defaults to null and the carry may change PHP type at each step.
//! - Callback inference receives a dynamic carry before an unannotated closure is checked.
//! - The backend returns an independently owned Mixed result, including for an empty source.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "array_reduce",
    check: check,
    lazy_check: true,
    semantics: crate::semantics::with_argument_lowering(
        crate::semantics::runtime_fn_semantics(elephc_ir::RuntimeFnId::ArrayReduce),
        crate::semantics::BuiltinArgumentLowering::MaterializeDefaults,
    ),
}

/// Infers each operand and checks a callback whose carry is not restricted to the initial type.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let arr_ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    let callback_arg_types = [
        PhpType::Mixed,
        crate::checker_builtins::array_element_type(&arr_ty),
    ];
    crate::checker_builtins::check_array_callback_builtin_call(
        cx.checker,
        &cx.args[1],
        &callback_arg_types,
        cx.span,
        cx.env,
        "array_reduce() callback",
    )?;
    if let Some(initial) = cx.args.get(2) {
        cx.checker.infer_type(initial, cx.env)?;
    }
    Ok(PhpType::Mixed)
}
