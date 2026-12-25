//! Purpose:
//! Lowers ext/standard's `time_nanosleep()` and `time_sleep_until()`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions` for the matching `RuntimeFnId`s.
//!
//! Key details:
//! - The arguments bind by PHP's `int` and `float` rules here, by the call site's
//!   `strict_types`, before the helper sleeps: a direct call carries its file's mode, and a
//!   callable wrapper defers it (`None`) and binds coercively after its descriptor invoker
//!   validated the arguments.
//! - The helpers in `crate::codegen_support::runtime::system::time_sleep` report php-src's
//!   `ValueError`s and warning instead of raising them, so the diagnostics name this call's line.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::exceptions::{emit_value_error_unless, ValueGuard};
use crate::codegen::lower_inst::scalar_param_guard::{
    emit_builtin_float_argument, emit_builtin_int_argument, BuiltinScalarParam,
};
use crate::codegen::platform::Arch;
use crate::codegen::{abi, Result};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget};

use super::{ensure_arg_count, expect_operand, store_if_result};

/// php-src's `ValueError` for a `time_nanosleep()` duration `nanosleep()` refuses with `EINVAL`.
const NANOSLEEP_EINVAL: &str = "Nanoseconds was not in the range 0 to 999 999 999 or seconds was negative";

/// Returns whether the call binds its arguments under `strict_types=1`.
fn strict_call(inst: &Instruction) -> bool {
    matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    )
}

/// Lowers `time_nanosleep($seconds, $nanoseconds)`.
///
/// Both arguments bind first, in order, so a refused `$nanoseconds` throws its `TypeError` before
/// a negative `$seconds` throws its `ValueError`, as php-src's parameter parsing does.
pub(crate) fn lower_time_nanosleep(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "time_nanosleep";
    ensure_arg_count(inst, name, 2)?;
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let strict = strict_call(inst);
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    let param = BuiltinScalarParam { function: name, position: 1, name: "seconds", strict };
    emit_builtin_int_argument(ctx, expect_operand(inst, 0)?, &param)?;
    abi::emit_store_to_sp(ctx.emitter, result, 0);
    let param = BuiltinScalarParam { function: name, position: 2, name: "nanoseconds", strict };
    emit_builtin_int_argument(ctx, expect_operand(inst, 1)?, &param)?;
    abi::emit_store_to_sp(ctx.emitter, result, 8);
    let seconds = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let nanoseconds = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, seconds, 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, nanoseconds, 8);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    emit_value_error_unless(
        ctx,
        ValueGuard::SignedAtLeast(seconds, 0),
        "time_nanosleep(): Argument #1 ($seconds) must be greater than or equal to 0",
    );
    emit_value_error_unless(
        ctx,
        ValueGuard::SignedAtLeast(nanoseconds, 0),
        "time_nanosleep(): Argument #2 ($nanoseconds) must be greater than or equal to 0",
    );
    abi::emit_call_label(ctx.emitter, "__rt_time_nanosleep");
    // -- a null cell is nanosleep()'s EINVAL, php-src's range ValueError --
    emit_value_error_unless(ctx, ValueGuard::NotEqualToImmediate(result, 0), NANOSLEEP_EINVAL);
    store_if_result(ctx, inst)
}

/// Lowers `time_sleep_until($timestamp)`, which answers a bool.
pub(crate) fn lower_time_sleep_until(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "time_sleep_until";
    ensure_arg_count(inst, name, 1)?;
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let param = BuiltinScalarParam { function: name, position: 1, name: "timestamp", strict: strict_call(inst) };
    emit_builtin_float_argument(ctx, expect_operand(inst, 0)?, &param)?;
    abi::emit_call_label(ctx.emitter, "__rt_time_sleep_until");
    let result = abi::int_result_reg(ctx.emitter);
    let answered = ctx.next_label("time_sleep_until_answered");
    let past = ctx.next_label("time_sleep_until_past");
    // -- statuses 0 and 1 are the answer; 2 warns for a past target, 3 is out of range --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {result}, #{}", crate::codegen_support::runtime::SLEEP_UNTIL_PAST)); // is the status a plain answer?
            ctx.emitter.instruction(&format!("b.lo {answered}"));               // false or true binds as it is
            ctx.emitter.instruction(&format!("b.eq {past}"));                   // a past target warns
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {result}, {}", crate::codegen_support::runtime::SLEEP_UNTIL_PAST)); // is the status a plain answer?
            ctx.emitter.instruction(&format!("jb {answered}"));                 // false or true binds as it is
            ctx.emitter.instruction(&format!("je {past}"));                     // a past target warns
        }
    }
    let message = format!(
        "{name}(): Argument #1 ($timestamp) must be between 0 and {}",
        crate::codegen_support::runtime::SLEEP_UNTIL_CEILING
    );
    debug_assert_eq!(crate::codegen_support::runtime::SLEEP_UNTIL_RANGE, 3);
    crate::codegen::lower_inst::exceptions::emit_value_error(ctx, &message);
    // -- a target already past warns and answers false, as php-src does --
    ctx.emitter.label(&past);
    crate::codegen::lower_inst::runtime_class_messages::emit_static_diagnostic(
        ctx,
        "Warning: time_sleep_until(): Argument #1 ($timestamp) must be greater than or equal to the current time\n",
        true,
    );
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    ctx.emitter.label(&answered);
    store_if_result(ctx, inst)
}
