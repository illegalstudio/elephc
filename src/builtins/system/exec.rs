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
//! - `$output` is also read: php appends to the array the variable holds, and replaces any other
//!   value by an empty array before the command starts, which can run a destructor. So the
//!   lowering stores an array first, and passes the variable's new value as the second operand
//!   of the runtime call, whose presence selects the collecting mode.
//! - The runtime leaves both outputs in the program's data (`EXEC_OUTPUT`, `EXEC_STATUS`). Both
//!   are read right after the call, before either assignment: an assignment releases the old
//!   value, whose destructor may run a command of its own.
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

/// Makes `$output` an array, runs the command, reads what it left, then assigns the outputs.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, BuiltinLoweringError> {
    let command = call.operand(0)?;
    let Some(output) = passed_output(ctx, call, 1) else {
        let line = emit_command(ctx, call, RuntimeFnId::Exec, vec![command]);
        assign_result_code(ctx, call, 2)?;
        return Ok(line);
    };
    let array = PhpType::php_array();
    let started = emit_step(ctx, call, RuntimeFnId::ExecOutputInit, vec![command, output], array.clone());
    store(ctx, call, output, started, array.clone())?;
    let current = ctx.reload_operand_local(output, Some(call.span)).ok_or_else(|| not_a_variable(call))?;
    let line = emit_command(ctx, call, RuntimeFnId::Exec, vec![command, current.value]);
    let lines = emit_step(ctx, call, RuntimeFnId::ExecOutput, Vec::new(), array.clone());
    let status = passed_output(ctx, call, 2).map(|target| (target, read_status(ctx, call)));
    store(ctx, call, output, lines, array)?;
    if let Some((target, status)) = status {
        store(ctx, call, target, status, PhpType::Int)?;
    }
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
        Some(target) => {
            let status = read_status(ctx, call);
            store(ctx, call, target, status, PhpType::Int)
        }
        None => Ok(()),
    }
}

/// Emits the read of the last command's exit status.
fn read_status(ctx: &mut dyn BuiltinLoweringContext, call: &NormalizedBuiltinCall<'_>) -> ValueId {
    emit_step(ctx, call, RuntimeFnId::ExecStatus, Vec::new(), PhpType::Int)
}

/// Emits one of the operations around the command and returns its value.
fn emit_step(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    function: RuntimeFnId,
    operands: Vec<ValueId>,
    php_type: PhpType,
) -> ValueId {
    let target = RuntimeCallTarget::Function(function);
    ctx.emit_runtime_call(target, operands, php_type, function.effects(), Some(call.span)).value
}

/// Stores a value into the variable an output operand was loaded from.
fn store(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
    target: ValueId,
    value: ValueId,
    php_type: PhpType,
) -> Result<(), BuiltinLoweringError> {
    if ctx.store_operand_local(target, value, php_type, Some(call.span)) {
        return Ok(());
    }
    Err(not_a_variable(call))
}

/// The error for an output operand that names no variable, which the checker refuses first.
fn not_a_variable(call: &NormalizedBuiltinCall<'_>) -> BuiltinLoweringError {
    BuiltinLoweringError::new(format!("{}() outputs must be variables the lowering can store into", call.name))
}
