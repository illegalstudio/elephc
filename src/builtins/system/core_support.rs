//! Purpose:
//! Shares typed EIR semantics across PHP Core runtime and introspection builtin homes.
//!
//! Called from:
//! - The individual Core builtin modules under `crate::builtins::system`.
//!
//! Key details:
//! - User error handlers retain both their PHP-visible callback value and normalized descriptor.
//! - Trigger operations carry source file and line metadata as ordinary typed EIR operands.

use crate::builtins::semantics::{
    callable_accepts_any_source, BuiltinArgumentLowering, BuiltinCallablePolicy,
    BuiltinEffects, BuiltinLowerFn, BuiltinLowering, BuiltinLoweringContext,
    BuiltinLoweringError, BuiltinRequirements, BuiltinResultType,
    BuiltinRuntimeFunctions, BuiltinSemantics, BuiltinTargetStrategy, BuiltinTargetSupport,
    BuiltinValidation, LoweredBuiltinValue, NormalizedBuiltinCall,
};
use crate::ir::{CoreBuiltinOp, Immediate, Op};
use crate::types::PhpType;

/// Builds the common semantic descriptor for one typed Core builtin operation.
pub const fn core_builtin_semantics(
    operation: CoreBuiltinOp,
    lower: BuiltinLowerFn,
) -> BuiltinSemantics {
    BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Static(operation.effects()),
        result_ownership: operation.result_ownership(),
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirPrimitive,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        argument_lowering: BuiltinArgumentLowering::Standard,
        callable: BuiltinCallablePolicy::Dynamic(callable_accepts_any_source),
        lowering: BuiltinLowering::Eir(lower),
    }
}

/// Builds Core semantics whose backend result is always a boxed Mixed cell.
pub const fn boxed_core_builtin_semantics(
    operation: CoreBuiltinOp,
    lower: BuiltinLowerFn,
) -> BuiltinSemantics {
    let mut semantics = core_builtin_semantics(operation, lower);
    semantics.result_type = BuiltinResultType::Shared(boxed_result_type);
    semantics
}

/// Builds Core semantics for a PHP builtin that forbids generic dynamic invocation.
pub const fn core_builtin_direct_only_semantics(
    operation: CoreBuiltinOp,
    lower: BuiltinLowerFn,
    reason: &'static str,
) -> BuiltinSemantics {
    let mut semantics = core_builtin_semantics(operation, lower);
    semantics.callable = BuiltinCallablePolicy::DirectOnly(reason);
    semantics
}

/// Selects the physical boxed representation used by container-or-false Core results.
fn boxed_result_type(
    _input: &crate::builtins::semantics::BuiltinSemanticInput<'_>,
) -> PhpType {
    PhpType::Mixed
}

/// Returns the checker-facing associative map used by constant and variable introspection.
pub fn check_string_mixed_hash(
    _cx: &mut crate::builtins::spec::BuiltinCheckCtx,
) -> Result<PhpType, crate::errors::CompileError> {
    Ok(PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Mixed),
    })
}

/// Returns the checker-facing two-list schema of `get_defined_functions()`.
pub fn check_defined_functions(
    _cx: &mut crate::builtins::spec::BuiltinCheckCtx,
) -> Result<PhpType, crate::errors::CompileError> {
    Ok(PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Array(Box::new(PhpType::Str))),
    })
}

/// Returns the checker-facing string-array schema used by include introspection.
pub fn check_string_array(
    _cx: &mut crate::builtins::spec::BuiltinCheckCtx,
) -> Result<PhpType, crate::errors::CompileError> {
    Ok(PhpType::Array(Box::new(PhpType::Str)))
}

/// Returns the checker-facing array-or-false result of extension function lookup.
pub fn check_extension_functions(
    cx: &mut crate::builtins::spec::BuiltinCheckCtx,
) -> Result<PhpType, crate::errors::CompileError> {
    Ok(cx.checker.normalize_union_type(vec![
        PhpType::Array(Box::new(PhpType::Str)),
        PhpType::False,
    ]))
}

/// Returns the checker-facing indexed Mixed array used by traces and resource inventories.
pub fn check_mixed_array(
    _cx: &mut crate::builtins::spec::BuiltinCheckCtx,
) -> Result<PhpType, crate::errors::CompileError> {
    Ok(PhpType::Array(Box::new(PhpType::Mixed)))
}

/// Returns the checker-facing integer-keyed resource inventory.
pub fn check_resource_hash(
    _cx: &mut crate::builtins::spec::BuiltinCheckCtx,
) -> Result<PhpType, crate::errors::CompileError> {
    Ok(PhpType::AssocArray {
        key: Box::new(PhpType::Int),
        value: Box::new(PhpType::Mixed),
    })
}

/// Lowers one normalized Core call, adding callback and source metadata where required.
pub fn lower_core_builtin(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    operation: CoreBuiltinOp,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let operands = match operation {
        CoreBuiltinOp::DebugBacktrace => {
            let mut operands = vec![
                operand_or_const_int(ctx, call, 0, 1),
                operand_or_const_int(ctx, call, 1, 0),
            ];
            operands.extend(ctx.current_frame_arguments(call.span));
            operands
        }
        CoreBuiltinOp::DebugPrintBacktrace => {
            let mut operands = vec![
                operand_or_const_int(ctx, call, 0, 0),
                operand_or_const_int(ctx, call, 1, 0),
            ];
            operands.extend(ctx.current_frame_arguments(call.span));
            operands
        }
        CoreBuiltinOp::ErrorReporting => {
            vec![operand_or_const_null(ctx, call, 0)]
        }
        CoreBuiltinOp::SetErrorHandler => lower_handler_operands(ctx, call, true)?,
        CoreBuiltinOp::SetExceptionHandler => lower_handler_operands(ctx, call, false)?,
        CoreBuiltinOp::TriggerError => lower_trigger_operands(ctx, call, 1_024)?,
        CoreBuiltinOp::BuiltinNotice => lower_trigger_operands(ctx, call, 8)?,
        CoreBuiltinOp::BuiltinWarning => lower_trigger_operands(ctx, call, 2)?,
        CoreBuiltinOp::BuiltinWarningAt => lower_trigger_operands_at_line(ctx, call, 2)?,
        CoreBuiltinOp::BuiltinDeprecatedAt => lower_trigger_operands_at_line(ctx, call, 8_192)?,
        CoreBuiltinOp::BuiltinDeprecated => lower_trigger_operands(ctx, call, 8_192)?,
        CoreBuiltinOp::GetDefinedConstants => {
            vec![operand_or_const_bool(ctx, call, 0, false)]
        }
        CoreBuiltinOp::GetResources => vec![operand_or_const_null(ctx, call, 0)],
        CoreBuiltinOp::GetDefinedFunctions => {
            vec![operand_or_const_bool(ctx, call, 0, true)]
        }
        CoreBuiltinOp::GetDefinedVars => {
            return Err(BuiltinLoweringError::new(
                "get_defined_vars() must use caller-scope EIR specialization",
            ));
        }
        CoreBuiltinOp::GetIncludedFiles => Vec::new(),
        // Direct calls are intercepted before builtin lowering (`ir_lower::expr::
        // shutdown_functions`), which builds the argument container like `call_user_func()`.
        // Only a callback taken from a spread reaches this point, for the tick functions too.
        CoreBuiltinOp::RegisterShutdownFunction => {
            return Err(BuiltinLoweringError::new(
                "register_shutdown_function() needs its callback as a positional or named argument, not from an unpacked array",
            ));
        }
        CoreBuiltinOp::RegisterTickFunction => {
            return Err(BuiltinLoweringError::new(
                "register_tick_function() needs its callback as a positional or named argument, not from an unpacked array",
            ));
        }
        CoreBuiltinOp::UnregisterTickFunction => {
            return Err(BuiltinLoweringError::new(
                "unregister_tick_function() needs its callback as a positional or named argument, not from an unpacked array",
            ));
        }
        _ => call.operands.to_vec(),
    };
    let internal_diagnostic = matches!(
        operation,
        CoreBuiltinOp::BuiltinNotice
            | CoreBuiltinOp::BuiltinWarning
            | CoreBuiltinOp::BuiltinWarningAt
            | CoreBuiltinOp::BuiltinDeprecated
            | CoreBuiltinOp::BuiltinDeprecatedAt
    );
    let operands = if internal_diagnostic {
        escape_internal_message(ctx, call, operands)
    } else {
        operands
    };
    // The escaped copy is the diagnostic's own temporary: the handler arguments and the
    // error_get_last() record copy it, so it is released once the diagnostic is done.
    let message_copy = internal_diagnostic.then(|| operands.first().copied()).flatten();
    let handler_temporaries = if matches!(
        operation,
        CoreBuiltinOp::SetErrorHandler | CoreBuiltinOp::SetExceptionHandler,
    ) {
        let mut owners = vec![operands[1]];
        if operands[0] != call.operand(0)? {
            owners.push(operands[0]);
        }
        owners
    } else {
        Vec::new()
    };
    let result = ctx.emit_value(
        Op::CoreBuiltin,
        operands,
        Some(Immediate::I64(operation.as_i64())),
        call.result_type.clone(),
        operation.effects(),
        Some(call.span),
    );
    for owner in handler_temporaries.into_iter().chain(message_copy) {
        ctx.emit_void(
            Op::Release, vec![owner], None, Op::Release.default_effects(), Some(call.span),
        );
    }
    Ok(result)
}

/// Replaces an internal diagnostic's message operand with its php_verror form: escaped once
/// under the live html_errors when it has the `name(...)` shape, so the handler, the
/// `error_get_last()` record and both php_error_cb copies all see the same text.
fn escape_internal_message(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    mut operands: Vec<crate::ir::ValueId>,
) -> Vec<crate::ir::ValueId> {
    if let Some(message) = operands.first_mut() {
        *message = ctx
            .emit_runtime_call(
                crate::ir::RuntimeCallTarget::ErrorDocrefEscape,
                vec![*message],
                PhpType::Str,
                crate::ir::Effects::READS_GLOBAL,
                Some(call.span),
            )
            .value;
    }
    operands
}

/// Returns one supplied operand or emits the integer default required by the Core signature.
fn operand_or_const_int(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    index: usize,
    default: i64,
) -> crate::ir::ValueId {
    call.operands.get(index).copied().unwrap_or_else(|| {
        ctx.emit_value(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(default)),
            PhpType::Int,
            Op::ConstI64.default_effects(),
            Some(call.span),
        )
        .value
    })
}

/// Returns one supplied operand or emits the boolean default required by the Core signature.
fn operand_or_const_bool(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    index: usize,
    default: bool,
) -> crate::ir::ValueId {
    call.operands.get(index).copied().unwrap_or_else(|| {
        ctx.emit_value(
            Op::ConstBool,
            Vec::new(),
            Some(Immediate::Bool(default)),
            PhpType::Bool,
            Op::ConstBool.default_effects(),
            Some(call.span),
        )
        .value
    })
}

/// Returns one supplied operand or emits PHP null for a nullable optional parameter.
fn operand_or_const_null(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    index: usize,
) -> crate::ir::ValueId {
    call.operands.get(index).copied().unwrap_or_else(|| {
        ctx.emit_value(
            Op::ConstNull,
            Vec::new(),
            None,
            PhpType::Void,
            Op::ConstNull.default_effects(),
            Some(call.span),
        )
        .value
    })
}

/// Preserves a handler's original PHP value and also produces a uniform callable descriptor.
fn lower_handler_operands(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    with_mask: bool,
) -> Result<Vec<crate::ir::ValueId>, BuiltinLoweringError> {
    let callback = call.operand(0)?;
    let callback_type = ctx.value_php_type(callback).codegen_repr();
    let descriptor = if matches!(callback_type, PhpType::Void | PhpType::Never) {
        ctx.emit_value(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(0)),
            PhpType::Callable,
            Op::ConstI64.default_effects(),
            Some(call.span),
        )
    } else {
        ctx.emit_value(
            Op::NormalizeCallable,
            vec![callback],
            None,
            PhpType::Callable,
            Op::NormalizeCallable.default_effects(),
            Some(call.span),
        )
    };
    // Normalize before allocating the display box so rejected callbacks cannot strand it.
    // An already-boxed callback is borrowed; MixedBox would only forward its pointer.
    let original = if matches!(callback_type, PhpType::Mixed | PhpType::Union(_)) {
        callback
    } else {
        ctx.emit_value(
            Op::MixedBox,
            vec![callback],
            None,
            PhpType::Mixed,
            Op::MixedBox.default_effects(),
            Some(call.span),
        )
        .value
    };
    let mut operands = vec![original, descriptor.value];
    if with_mask {
        let default_mask = ctx.error_reporting_mask();
        operands.push(operand_or_const_int(ctx, call, 1, default_mask));
    }
    Ok(operands)
}

/// Builds the operands of a warning reported at the caller-supplied source line.
///
/// Used by the tokenizer prelude, whose diagnostics name the line inside the scanned source
/// rather than the line of the `token_get_all()` call.
fn lower_trigger_operands_at_line(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    level: i64,
) -> Result<Vec<crate::ir::ValueId>, BuiltinLoweringError> {
    // Zend reports token_get_all() diagnostics through php_error_docref(NULL, ...), which
    // leaves the file field empty even when the tokenized source comes from a real file.
    let file_data = ctx.intern_string("");
    let file = ctx.emit_value(
        Op::ConstStr,
        Vec::new(),
        Some(Immediate::Data(file_data)),
        PhpType::Str,
        Op::ConstStr.default_effects(),
        Some(call.span),
    );
    let level = ctx.emit_value(
        Op::ConstI64,
        Vec::new(),
        Some(Immediate::I64(level)),
        PhpType::Int,
        Op::ConstI64.default_effects(),
        Some(call.span),
    );
    Ok(vec![call.operand(0)?, level.value, file.value, call.operand(1)?])
}

/// Builds the `[message, level, file, line]` operands of one engine diagnostic.
///
/// `default_level` fills in the level when the call omits it, and a prelude call reports at the
/// caller frame's published line instead of the synthetic prelude span.
fn lower_trigger_operands(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    default_level: i64,
) -> Result<Vec<crate::ir::ValueId>, BuiltinLoweringError> {
    // `__elephc_builtin_deprecated(message, file, line)` can pin a diagnostic to an engine
    // location such as INI startup's `Unknown on line 0`. Other user-error calls keep the
    // source/caller location computed below.
    if call.operands.len() >= 3 {
        let level = ctx.emit_value(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(default_level)),
            PhpType::Int,
            Op::ConstI64.default_effects(),
            Some(call.span),
        );
        return Ok(vec![
            call.operand(0)?,
            level.value,
            call.operand(1)?,
            call.operand(2)?,
        ]);
    }
    // A source-written call carries its own file, which may be an included file. An injected
    // prelude call has a synthetic span, so it reads the file the entering call site published
    // instead of baking the module's entry path.
    let file = if call.span.is_from_source() {
        let path = crate::source::canonical_span_source_path(call.span)
            .or_else(|| ctx.source_path().map(str::to_string))
            .unwrap_or_else(|| "unknown".to_string());
        let file_data = ctx.intern_string(&path);
        ctx.emit_value(
            Op::ConstStr,
            Vec::new(),
            Some(Immediate::Data(file_data)),
            PhpType::Str,
            Op::ConstStr.default_effects(),
            Some(call.span),
        )
    } else {
        ctx.emit_value(
            Op::CoreBuiltin,
            Vec::new(),
            Some(Immediate::I64(CoreBuiltinOp::DiagnosticCallerFile.as_i64())),
            PhpType::Str,
            CoreBuiltinOp::DiagnosticCallerFile.effects(),
            Some(call.span),
        )
    };
    let line = if !call.span.is_from_source() && default_level != 1_024 {
        ctx.emit_value(
            Op::CoreBuiltin,
            Vec::new(),
            Some(Immediate::I64(CoreBuiltinOp::DiagnosticCallerLine.as_i64())),
            PhpType::Int,
            CoreBuiltinOp::DiagnosticCallerLine.effects(),
            Some(call.span),
        )
    } else {
        ctx.emit_value(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(i64::from(call.span.line))),
            PhpType::Int,
            Op::ConstI64.default_effects(),
            Some(call.span),
        )
    };
    Ok(vec![
        call.operand(0)?,
        operand_or_const_int(ctx, call, 1, default_level),
        file.value,
        line.value,
    ])
}

macro_rules! core_builtin_home {
    ($contract:literal, $operation:ident, check: $check:path, no_first_class: $reason:literal) => {
        builtin! {
            contract: $contract,
            check: $check,
            semantics: crate::builtins::system::core_support::core_builtin_direct_only_semantics(
                crate::ir::CoreBuiltinOp::$operation,
                lower,
                $reason,
            ),
        }

        /// Lowers this PHP Core builtin through its typed EIR selector.
        fn lower(
            ctx: &mut dyn crate::builtins::semantics::BuiltinLoweringContext,
            call: &crate::builtins::semantics::NormalizedBuiltinCall<'_>,
        ) -> Result<
            crate::builtins::semantics::LoweredBuiltinValue,
            crate::builtins::semantics::BuiltinLoweringError,
        > {
            crate::builtins::system::core_support::lower_core_builtin(
                ctx,
                call,
                crate::ir::CoreBuiltinOp::$operation,
            )
        }
    };
    ($contract:literal, $operation:ident) => {
        builtin! {
            contract: $contract,
            semantics: crate::builtins::system::core_support::core_builtin_semantics(
                crate::ir::CoreBuiltinOp::$operation,
                lower,
            ),
        }

        /// Lowers this PHP Core builtin through its typed EIR selector.
        fn lower(
            ctx: &mut dyn crate::builtins::semantics::BuiltinLoweringContext,
            call: &crate::builtins::semantics::NormalizedBuiltinCall<'_>,
        ) -> Result<
            crate::builtins::semantics::LoweredBuiltinValue,
            crate::builtins::semantics::BuiltinLoweringError,
        > {
            crate::builtins::system::core_support::lower_core_builtin(
                ctx,
                call,
                crate::ir::CoreBuiltinOp::$operation,
            )
        }
    };
    ($contract:literal, $operation:ident, check: $check:path) => {
        builtin! {
            contract: $contract,
            check: $check,
            semantics: crate::builtins::system::core_support::core_builtin_semantics(
                crate::ir::CoreBuiltinOp::$operation,
                lower,
            ),
        }

        /// Lowers this PHP Core builtin through its typed EIR selector.
        fn lower(
            ctx: &mut dyn crate::builtins::semantics::BuiltinLoweringContext,
            call: &crate::builtins::semantics::NormalizedBuiltinCall<'_>,
        ) -> Result<
            crate::builtins::semantics::LoweredBuiltinValue,
            crate::builtins::semantics::BuiltinLoweringError,
        > {
            crate::builtins::system::core_support::lower_core_builtin(
                ctx,
                call,
                crate::ir::CoreBuiltinOp::$operation,
            )
        }
    };
    ($contract:literal, $operation:ident, check_boxed: $check:path) => {
        builtin! {
            contract: $contract,
            check: $check,
            semantics: crate::builtins::system::core_support::boxed_core_builtin_semantics(
                crate::ir::CoreBuiltinOp::$operation,
                lower,
            ),
        }

        /// Lowers this PHP Core builtin through its typed boxed EIR selector.
        fn lower(
            ctx: &mut dyn crate::builtins::semantics::BuiltinLoweringContext,
            call: &crate::builtins::semantics::NormalizedBuiltinCall<'_>,
        ) -> Result<
            crate::builtins::semantics::LoweredBuiltinValue,
            crate::builtins::semantics::BuiltinLoweringError,
        > {
            crate::builtins::system::core_support::lower_core_builtin(
                ctx,
                call,
                crate::ir::CoreBuiltinOp::$operation,
            )
        }
    };
}

pub(crate) use core_builtin_home;
