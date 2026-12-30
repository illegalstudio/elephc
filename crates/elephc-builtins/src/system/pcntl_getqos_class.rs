//! Purpose:
//! Binds macOS `pcntl_getqos_class` to its typed PCNTL runtime operation.
//!
//! Called from:
//! - `crate::registry` while collecting AOT builtin homes.
//!
//! Key details:
//! - The checker result is the platform-injected `Pcntl\QosClass` enum object.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

/// Returns the exact builtin enum object type exposed by php-src on macOS.
fn check(_cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(PhpType::Object("Pcntl\\QosClass".to_string()))
}

builtin! {
    contract: "pcntl_getqos_class",
    check: check,
    semantics: crate::semantics::pcntl_semantics(
        elephc_ir::PcntlRuntime::GetQosClass,
    ),
}
