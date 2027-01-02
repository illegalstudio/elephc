//! Purpose:
//! Lowers the typed PHP Core runtime and introspection EIR operation family.
//!
//! Called from:
//! - `super::lower_instruction()` for `Op::CoreBuiltin`.
//!
//! Key details:
//! - Results declared as `mixed` are returned as owned boxed runtime cells.
//! - Static compiler metadata is preferred over PHP-name-driven runtime dispatch.

use crate::codegen::{abi, emit_box_current_value_as_mixed};
use crate::ir::{CoreBuiltinOp, Immediate, Instruction};
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::{expect_operand, store_if_result};
use crate::codegen::{CodegenIrError, Result};

mod assert_callback;
mod backtrace;
mod backtrace_sensitive;
mod constants;
mod handlers;
mod introspection;
mod output;
mod resources;
mod shutdown;
mod ticks;

/// Publishes source and frame-reader metadata before an instruction can enter PHP code.
pub(super) fn prepare_backtrace_call_site(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    backtrace::prepare_call_site(ctx, inst)
}

/// Publishes the source file/line read by a warning emitted on this instruction's cold path.
pub(super) fn publish_diagnostic_site(ctx: &mut FunctionContext<'_>, inst: &Instruction) {
    backtrace::publish_diagnostic_site(ctx, inst)
}

/// Saves the published site around an implicit `__toString()` call.
pub(super) fn push_output_site(ctx: &mut FunctionContext<'_>) -> bool {
    backtrace::push_output_site(ctx)
}

/// Restores the site saved by `push_output_site()`.
pub(super) fn pop_output_site(ctx: &mut FunctionContext<'_>, pushed: bool) {
    backtrace::pop_output_site(ctx, pushed)
}

/// Publishes the deferred call site on the warning branch of a cached runtime dispatch.
pub(super) fn prepare_deferred_call_site(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    backtrace::prepare_deferred_call_site(ctx, inst)
}

/// Emits the function-level frame reader the prologue publishes in the activation record.
pub(in crate::codegen) fn emit_function_frame_reader(
    ctx: &mut FunctionContext<'_>,
    label: &str,
    materialize: bool,
) -> Result<()> {
    backtrace::emit_function_frame_reader(ctx, label, materialize)
}

/// Lowers one selector-validated PHP Core operation.
pub(super) fn lower_core_builtin(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let operation = core_operation(inst)?;
    match operation {
        CoreBuiltinOp::DebugBacktrace => backtrace::lower_debug_backtrace(ctx, inst)?,
        CoreBuiltinOp::DebugPrintBacktrace => {
            backtrace::lower_debug_print_backtrace(ctx, inst)?
        }
        CoreBuiltinOp::ErrorReporting => handlers::lower_error_reporting(ctx, inst)?,
        CoreBuiltinOp::RestoreErrorHandler => handlers::lower_restore_error_handler(ctx)?,
        CoreBuiltinOp::RestoreExceptionHandler => {
            handlers::lower_restore_exception_handler(ctx)?
        }
        CoreBuiltinOp::SetErrorHandler => handlers::lower_set_error_handler(ctx, inst)?,
        CoreBuiltinOp::SetExceptionHandler => handlers::lower_set_exception_handler(ctx, inst)?,
        CoreBuiltinOp::GetErrorHandler => handlers::lower_get_error_handler(ctx),
        CoreBuiltinOp::GetExceptionHandler => handlers::lower_get_exception_handler(ctx),
        CoreBuiltinOp::TriggerError => handlers::lower_trigger_error(ctx, inst, None)?,
        CoreBuiltinOp::BuiltinDeprecated => handlers::lower_trigger_error(ctx, inst, Some(b"Deprecated: "))?,
        CoreBuiltinOp::BuiltinNotice => handlers::lower_trigger_error(ctx, inst, Some(b"Notice: "))?,
        CoreBuiltinOp::BuiltinWarning => handlers::lower_trigger_error(ctx, inst, Some(b"Warning: "))?,
        CoreBuiltinOp::BuiltinWarningAt => handlers::lower_trigger_error(ctx, inst, Some(b"Warning: "))?,
        CoreBuiltinOp::BuiltinDeprecatedAt => handlers::lower_trigger_error(ctx, inst, Some(b"Deprecated: "))?,
        CoreBuiltinOp::StrZero => handlers::lower_str_zero(ctx, inst)?,
        CoreBuiltinOp::RegisterShutdownFunction => shutdown::lower_register_shutdown_function(ctx, inst)?,
        CoreBuiltinOp::Tick => ticks::lower_tick(ctx, inst)?,
        CoreBuiltinOp::RegisterTickFunction => ticks::lower_register_tick_function(ctx, inst)?,
        CoreBuiltinOp::UnregisterTickFunction => ticks::lower_unregister_tick_function(ctx, inst)?,
        CoreBuiltinOp::AssertCallbackTake => assert_callback::lower_assert_callback_take(ctx),
        CoreBuiltinOp::AssertCallbackCurrent => assert_callback::lower_assert_callback_current(ctx),
        CoreBuiltinOp::AssertCallbackBind => assert_callback::lower_assert_callback_bind(ctx, inst)?,
        CoreBuiltinOp::AssertCallbackRefuse => assert_callback::lower_assert_callback_refuse(ctx, inst)?,
        CoreBuiltinOp::AssertCallbackSettle => assert_callback::lower_assert_callback_settle(ctx),
        CoreBuiltinOp::EchoIfFlagSet => output::lower_echo_if_flag_set(ctx, inst)?,
        CoreBuiltinOp::HeadersSent => output::lower_headers_sent(ctx),
        CoreBuiltinOp::OutputStartFile => output::lower_output_start_file(ctx),
        CoreBuiltinOp::OutputStartLine => output::lower_output_start_line(ctx),
        CoreBuiltinOp::DeflateSync => super::builtins::strings::lower_deflate_sync(ctx, inst)?,
        CoreBuiltinOp::ObCompressionStarted => output::lower_ob_compression_started(ctx),
        CoreBuiltinOp::DiagnosticCallerLine => backtrace::lower_diagnostic_caller_line(ctx),
        CoreBuiltinOp::DiagnosticCallerFile => backtrace::lower_diagnostic_caller_file(ctx),
        CoreBuiltinOp::DeprecatedOnceBegin => handlers::lower_deprecated_once_begin(ctx, inst)?,
        CoreBuiltinOp::PublishCallStrictness => handlers::lower_publish_call_strictness(ctx, inst)?,
        CoreBuiltinOp::CallStrictTypes => handlers::lower_call_strict_types(ctx, inst)?,
        CoreBuiltinOp::GetDefinedConstants => constants::lower_get_defined_constants(ctx, inst)?,
        CoreBuiltinOp::GetDefinedVars => {
            return Err(CodegenIrError::invalid_module(
                "get_defined_vars must be lowered from its caller scope",
            ));
        }
        CoreBuiltinOp::GetDefinedFunctions => {
            introspection::lower_get_defined_functions(ctx, inst)?
        }
        CoreBuiltinOp::GetExtensionFuncs => {
            introspection::lower_get_extension_funcs(ctx, inst)?
        }
        CoreBuiltinOp::GetIncludedFiles => introspection::lower_get_included_files(ctx)?,
        CoreBuiltinOp::GetResources => resources::lower_get_resources(ctx, inst)?,
        CoreBuiltinOp::GetMangledObjectVars => {
            crate::codegen::lower_inst::builtins::types::emit_mangled_object_vars(ctx, inst)?;
        }
    }
    store_if_result(ctx, inst)
}

/// Decodes the typed selector carried by a validated Core operation.
fn core_operation(inst: &Instruction) -> Result<CoreBuiltinOp> {
    let Some(Immediate::I64(selector)) = inst.immediate.as_ref() else {
        return Err(CodegenIrError::invalid_module(
            "core_builtin missing selector immediate",
        ));
    };
    CoreBuiltinOp::from_i64(*selector).ok_or_else(|| {
        CodegenIrError::invalid_module(format!("invalid core_builtin selector {selector}"))
    })
}

/// Boxes PHP null as a fresh Mixed result.
fn emit_null_mixed_result(ctx: &mut FunctionContext<'_>) {
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Void);
}

/// Emits an integer-backed PHP boolean result.
fn emit_bool_result(ctx: &mut FunctionContext<'_>, value: bool) {
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        i64::from(value),
    );
}
