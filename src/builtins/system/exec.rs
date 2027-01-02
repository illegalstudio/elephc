//! Purpose:
//! Home of the PHP `exec` builtin, with the checker hook and the EIR lowering it shares with
//! `system` and `passthru`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//! - `crate::builtins::system::{system, passthru}`, for the shared parts.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the command throw php's
//!   `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - `$output` and `$result_code` are by-reference outputs PHP code does not predeclare, so
//!   `lazy_check` leaves them uninferred, the checker types them after the call
//!   (`effects::command_output_type`), and the lowering assigns them through
//!   `store_operand_local`, which routes by storage kind.
//! - `$output` is also read: php appends to the array the variable holds. Its boxed value is
//!   the second operand of the runtime call, whose presence selects the collecting mode.
//! - The runtime leaves both outputs in the program's data (`EXEC_OUTPUT`, `EXEC_STATUS`), and
//!   two operations read them right after the call, before any PHP code runs.
//! - A property or array element is rejected at check time: PHP accepts them, but the
//!   lowering has no way to write back into one.
//! - A runtime-selected call (`array_map('exec', $commands)`) takes the command only.

use crate::builtins::semantics::{
    eir_runtime_semantics, BuiltinArgumentLowering, BuiltinLowerFn, BuiltinLoweringContext, BuiltinLoweringError,
    BuiltinSemantics, BuiltinTargetSupport, LoweredBuiltinValue, NormalizedBuiltinCall,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::ir::{RuntimeCallTarget, RuntimeFnId, ValueId};
use crate::names::php_symbol_key;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

builtin! {
    contract: "exec",
    check: check,
    lazy_check: true,
    semantics: command_semantics(RuntimeFnId::Exec, lower, &[1, 2]),
}

/// Builds the descriptor of a command builtin whose by-reference outputs sit at `outputs`.
pub(super) const fn command_semantics(
    target: RuntimeFnId,
    lower: BuiltinLowerFn,
    outputs: &'static [usize],
) -> BuiltinSemantics {
    let mut semantics = eir_runtime_semantics(target, lower);
    semantics.target_support = BuiltinTargetSupport::HostOnly;
    semantics.argument_lowering = BuiltinArgumentLowering::WriteOnlyMixedOutputs(outputs);
    semantics
}

/// Refuses the call on targets whose sandbox forbids spawning a process, infers the command,
/// and requires a plain variable for every output among `parameters`. An output that a named
/// argument skipped arrives as its `null` default; a `null` the program wrote never does, because
/// the call planner refuses a literal for a by-reference parameter.
pub(super) fn check_command(cx: &mut BuiltinCheckCtx, parameters: &[&str]) -> Result<(), CompileError> {
    crate::builtins::spec::reject_if_process_spawn_forbidden(cx)?;
    for (index, arg) in cx.args.iter().enumerate() {
        let (parameter, value) = match &arg.kind {
            ExprKind::NamedArg { name, value } => (Some(php_symbol_key(name)), value.as_ref()),
            _ => (parameters.get(index).map(|name| (*name).to_string()), arg),
        };
        match parameter.as_deref() {
            Some(output @ ("output" | "result_code")) => {
                if !matches!(value.kind, ExprKind::Variable(_) | ExprKind::Null) {
                    return Err(CompileError::new(
                        value.span,
                        &format!("{}() parameter ${output} must be passed a variable", cx.name),
                    ));
                }
            }
            _ => {
                cx.checker.infer_type(value, cx.env)?;
            }
        }
    }
    Ok(())
}

/// Checks the arguments; the last line is `string|false`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    check_command(cx, &["command", "output", "result_code"])?;
    Ok(cx.checker.normalize_union_type(vec![PhpType::Str, PhpType::False]))
}

/// Runs the command, collecting its lines when `$output` was passed, then assigns the outputs.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let output = passed_output(ctx, call, 1);
    let mut operands = vec![call.operand(0)?];
    operands.extend(output);
    let line = emit_command(ctx, call, RuntimeFnId::Exec, operands);
    if let Some(output) = output {
        assign(ctx, call, output, RuntimeFnId::ExecOutput, PhpType::php_array())?;
    }
    assign_result_code(ctx, call, 2)?;
    Ok(line)
}

/// Returns the operand at `index` when the call passed it. An omitted output arrives in one of
/// two shapes: positional planning passes no operand, and named-argument planning materializes
/// the `null` default, which has no home to store into.
fn passed_output(
    ctx: &dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    index: usize,
) -> Option<ValueId> {
    let operand = call.operands.get(index).copied()?;
    (!matches!(ctx.value_php_type(operand), PhpType::Void)).then_some(operand)
}

/// Emits the runtime call that runs the command.
pub(super) fn emit_command(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    function: RuntimeFnId,
    operands: Vec<ValueId>,
) -> LoweredBuiltinValue {
    ctx.emit_runtime_call(
        RuntimeCallTarget::Function(function),
        operands,
        call.result_type.clone(),
        function.effects(),
        Some(call.span),
    )
}

/// Assigns the command's exit status to the `$result_code` at `index`, when it was passed.
pub(super) fn assign_result_code(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    index: usize,
) -> Result<(), BuiltinLoweringError> {
    match passed_output(ctx, call, index) {
        Some(target) => assign(ctx, call, target, RuntimeFnId::ExecStatus, PhpType::Int),
        None => Ok(()),
    }
}

/// Reads what the last command left for one output and stores it into the caller's variable.
fn assign(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    target: ValueId,
    read: RuntimeFnId,
    php_type: PhpType,
) -> Result<(), BuiltinLoweringError> {
    let value = ctx.emit_runtime_call(
        RuntimeCallTarget::Function(read),
        Vec::new(),
        php_type.clone(),
        read.effects(),
        Some(call.span),
    );
    if ctx.store_operand_local(target, value.value, php_type, Some(call.span)) {
        return Ok(());
    }
    Err(BuiltinLoweringError::new(format!(
        "{}() outputs must be variables the lowering can store into",
        call.name
    )))
}
