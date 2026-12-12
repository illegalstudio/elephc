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
use crate::codegen::{abi, Result};
use crate::ir::Instruction;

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
/// A runtime value PHP's `int` parameter refuses (a non-numeric string, an array, an object)
/// throws `TypeError` before the directive or the timer changes, as in PHP: casting it would
/// turn `"abc"` into 0 and silently lift the limit.
pub(crate) fn lower_set_time_limit(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "set_time_limit", 1)?;
    crate::codegen::lower_inst::scalar_param_guard::emit_builtin_int_argument(
        ctx,
        expect_operand(inst, 0)?,
        "set_time_limit(): Argument #1 ($seconds) must be of type int, ",
        "set_time_limit",
    )?;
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
