//! Purpose:
//! Lowers the process information builtins of ext/standard: the script identity readers
//! `getmyuid()`, `getmygid()`, `getmyinode()`, `getlastmod()` and `get_current_user()`, and
//! `getrusage()` and `sys_getloadavg()`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions` for the matching `RuntimeFnId`s.
//!
//! Key details:
//! - The runtime helpers live in `crate::codegen_support::runtime::system::process_info`;
//!   each one returns its answer ready to store: a boxed `Mixed` cell, or an owned string for
//!   `get_current_user()`.
//! - `getrusage()`'s `$mode` binds by PHP's `int` rules here, by the call site's
//!   `strict_types`, before the helper runs, as `set_time_limit()`'s `$seconds` does.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::scalar_param_guard::{emit_builtin_int_argument, BuiltinScalarParam};
use crate::codegen::{abi, Result};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget};

use super::{ensure_arg_count, ensure_arg_count_between, store_if_result};

/// Lowers one of the script identity readers: `which` selects the stat field
/// (`crate::codegen_support::runtime::SCRIPT_UID` and the rest) that `__rt_script_identity`
/// boxes, or boxes as `false` when it is negative.
pub(crate) fn lower_script_identity(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    which: i64,
) -> Result<()> {
    ensure_arg_count(inst, name, 0)?;
    let selector = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_load_int_immediate(ctx.emitter, selector, which);
    abi::emit_call_label(ctx.emitter, "__rt_script_identity");
    store_if_result(ctx, inst)
}

/// Lowers `get_current_user()`, whose helper returns an owned string in the string result
/// registers.
pub(crate) fn lower_get_current_user(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "get_current_user", 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_get_current_user");
    store_if_result(ctx, inst)
}

/// Lowers `getrusage($mode = 0)`.
///
/// A value PHP's `int` parameter refuses (a non-numeric string, an array, an object, and under
/// the caller's `strict_types=1` anything but an int) throws `TypeError` before the usage is
/// read, as in PHP; a coercive `null` binds as 0 after PHP's null-argument deprecation. An
/// omitted `$mode` is its default, 0.
pub(crate) fn lower_getrusage(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "getrusage", 0, 1)?;
    let result = abi::int_result_reg(ctx.emitter);
    match inst.operands.first().copied() {
        Some(operand) => {
            // A direct call carries its file's `strict_types`; a callable wrapper defers it
            // (`None`) and binds coercively here, after its descriptor invoker validated the
            // argument.
            let strict = matches!(
                inst.immediate,
                Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
            );
            let param = BuiltinScalarParam { function: "getrusage", position: 1, name: "mode", strict };
            emit_builtin_int_argument(ctx, operand, &param)?;
        }
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    let mode = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_reg_move(ctx.emitter, mode, result);
    abi::emit_call_label(ctx.emitter, "__rt_getrusage");
    store_if_result(ctx, inst)
}

/// Lowers `sys_getloadavg()`, whose helper boxes the three averages or `false`.
pub(crate) fn lower_sys_getloadavg(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "sys_getloadavg", 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_sys_getloadavg");
    store_if_result(ctx, inst)
}
