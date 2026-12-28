//! Purpose:
//! Home of the PHP `phpinfo` builtin: its declaration and backend-neutral EIR lowering.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - elephc binaries have no runtime extension registry, so `phpinfo()` renders the
//!   compile-time module set. The fileinfo row is always present because the compiler
//!   ships the extension surface on every supported target.
//! - The `$flags` argument is accepted and evaluated. `INFO_MODULES` selects the compact
//!   module table, zero prints only the page header, and every other value emits the complete
//!   compile-time table (what the fileinfo compatibility corpus needs).

use crate::builtins::semantics::{
    BuiltinCallablePolicy, BuiltinEffects, BuiltinLowering, BuiltinLoweringContext,
    BuiltinLoweringError, BuiltinRequirements, BuiltinResultOwnership, BuiltinResultType,
    BuiltinRuntimeFunctions, BuiltinSemantics, BuiltinTargetStrategy, BuiltinTargetSupport,
    BuiltinValidation, LoweredBuiltinValue, NormalizedBuiltinCall,
};
use crate::ir::{Immediate, Op};
use crate::types::PhpType;

builtin! {
    contract: "phpinfo",
    semantics: BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        // An output handler can throw while the text is written.
        effects: BuiltinEffects::Static(crate::ir::Effects::OUTPUT.union(crate::ir::Effects::MAY_THROW)),
        result_ownership: BuiltinResultOwnership::NonHeap,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirGraph,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        argument_lowering: crate::builtins::semantics::BuiltinArgumentLowering::Standard,
        array_key_input: None,
        callable: BuiltinCallablePolicy::StaticOnly("phpinfo() accepts no callback"),
        lowering: BuiltinLowering::Eir(lower),
    },
}

/// Renders the compile-time module table and returns PHP's boolean success value.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    if let Some(flags) = call.operands.first() {
        // PHP evaluates the argument even when the selected section is ignored here.
        let _ = flags;
    }
    let flags = call
        .operands
        .first()
        .copied()
        .and_then(|value| ctx.constant_i64(value));
    let text = crate::phpinfo_table::render(flags);
    let data = ctx.intern_string(&text);
    let message = ctx.emit_value(
        Op::ConstStr,
        Vec::new(),
        Some(Immediate::Data(data)),
        PhpType::Str,
        Op::ConstStr.default_effects(),
        Some(call.span),
    );
    ctx.emit_void(
        Op::EchoValue,
        vec![message.value],
        None,
        Op::EchoValue.default_effects(),
        Some(call.span),
    );
    // The compile-time table names the loaded extensions but cannot know libcurl's runtime
    // feature bits. When the curl prelude is part of the program, append its section from the
    // same `curl_version()` answer PHP reports, so `phpinfo()` and the runtime never disagree.
    if ctx.has_function("curl_version") || ctx.has_class("CurlHandle") {
        let _ = ctx.emit_user_call(
            "__elephc_curl_phpinfo_section",
            Vec::new(),
            PhpType::Void,
            Some(call.span),
        );
    }
    Ok(ctx.emit_value(
        Op::ConstBool,
        Vec::new(),
        Some(Immediate::Bool(true)),
        PhpType::Bool,
        Op::ConstBool.default_effects(),
        Some(call.span),
    ))
}
