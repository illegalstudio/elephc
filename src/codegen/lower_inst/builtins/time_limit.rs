//! Purpose:
//! Lowers PHP's execution time limit: `set_time_limit()` and the internal reader and writer of
//! `max_execution_time` that the injected ini wrappers call.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions` for the matching `RuntimeFnId`s.
//!
//! Key details:
//! - The startup `max_execution_time` text comes from `--ini` / `elephc.toml` (`0` by default)
//!   and is emitted into the program's data: the runtime answers it until the program changes
//!   the directive.
//! - The runtime helpers live in `crate::codegen_support::runtime::system::time_limit`; the
//!   prologue configuration that arms the startup value is `crate::codegen::frame`'s.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::scalar_param_guard::{emit_builtin_int_argument, BuiltinScalarParam};
use crate::codegen::{abi, Result};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget};

use super::strings::load_value_as_string_to_regs;
use super::{ensure_arg_count, expect_operand, store_if_result};

/// Loads the startup `max_execution_time` literal into the argument registers `first` and
/// `first + 1`.
fn load_startup_text(ctx: &mut FunctionContext<'_>, first: usize) {
    let startup = crate::codegen_support::startup_max_execution_time();
    let (label, len) = ctx.data.add_string(startup.as_bytes());
    let pointer = abi::int_arg_reg_name(ctx.emitter.target, first);
    let length = abi::int_arg_reg_name(ctx.emitter.target, first + 1);
    abi::emit_symbol_address(ctx.emitter, pointer, &label);
    abi::emit_load_int_immediate(ctx.emitter, length, len as i64);
}

/// Lowers `set_time_limit($seconds)`, which always answers `true`.
///
/// A value PHP's `int` parameter refuses (a non-numeric string, an array, an object, and under
/// the caller's `strict_types=1` anything but an int) throws `TypeError` before the directive or
/// the timer changes, as in PHP: casting it would turn `"abc"` or `false` into 0 and silently
/// lift the limit. A coercive `null` binds as 0 after PHP's null-argument deprecation.
pub(crate) fn lower_set_time_limit(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "set_time_limit", 1)?;
    // A direct call carries its file's `strict_types`; a callable wrapper defers it (`None`)
    // and binds coercively here, after its descriptor invoker validated the argument.
    let strict = matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    );
    let param = BuiltinScalarParam { function: "set_time_limit", position: 1, name: "seconds", strict };
    emit_builtin_int_argument(ctx, expect_operand(inst, 0)?, &param)?;
    let result = abi::int_result_reg(ctx.emitter);
    let seconds = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_reg_move(ctx.emitter, seconds, result);
    load_startup_text(ctx, 1);
    abi::emit_call_label(ctx.emitter, "__rt_set_time_limit");
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_ini_time_limit_get()`: a fresh copy of the directive text.
pub(crate) fn lower_ini_time_limit_get(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "__elephc_ini_time_limit_get", 0)?;
    load_startup_text(ctx, 0);
    abi::emit_call_label(ctx.emitter, "__rt_time_limit_get");
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_ini_time_limit_set($value)`: stores the text, rearms the
/// timer and answers the previous text.
pub(crate) fn lower_ini_time_limit_set(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "__elephc_ini_time_limit_set";
    ensure_arg_count(inst, name, 1)?;
    let pointer = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let length = abi::int_arg_reg_name(ctx.emitter.target, 1);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    load_startup_text(ctx, 2);
    abi::emit_call_label(ctx.emitter, "__rt_time_limit_set");
    store_if_result(ctx, inst)
}
