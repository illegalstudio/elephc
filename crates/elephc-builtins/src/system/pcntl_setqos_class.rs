//! Purpose:
//! Binds macOS `pcntl_setqos_class` to its typed PCNTL runtime operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The required value must use the target-injected enum's exact object type.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_chopper::syntax::names::php_symbol_key;
use elephc_core::value_model::PhpType;

const PCNTL_QOS_CLASS: &str = "Pcntl\\QosClass";

/// Validates the required enum object and returns PHP's `void` result type.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let value = &cx.args[0];
    let ty = cx.checker.infer_type(value, cx.env)?;
    let valid = matches!(
        ty.codegen_repr(),
        PhpType::Object(ref name) if php_symbol_key(name) == php_symbol_key(PCNTL_QOS_CLASS)
    );
    if !valid {
        return Err(CompileError::new(
            value.span,
            &format!(
                "pcntl_setqos_class() parameter $qos_class must be of type Pcntl\\QosClass, {ty:?} given"
            ),
        ));
    }
    Ok(PhpType::Void)
}

builtin! {
    contract: "pcntl_setqos_class",
    check: check,
    lazy_check: true,
    semantics: crate::semantics::pcntl_semantics(
        elephc_ir::PcntlRuntime::SetQosClass,
    ),
}
