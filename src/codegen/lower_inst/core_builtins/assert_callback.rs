//! Purpose:
//! Lowers the typed Core operations that bind the `assert.callback` callback for `assert()`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::core_builtins::lower_core_builtin`.
//!
//! Key details:
//! - `AssertCallbackTake` answers the callback stored since the last binding (retained), or null.
//! - `AssertCallbackCurrent` answers the callback a failed `assert()` calls (retained), for the
//!   resolver that binds it in the scope of `assert()`'s caller.
//! - `AssertCallbackBind` hands the runtime a retained descriptor and the scope word of the
//!   binding site: the resolver's, which php-src uses, or the installing code's, which a
//!   callable wrapper's `assert()` keeps. The call is weak-mode, as engine-initiated calls are,
//!   and warns for a by-reference parameter.
//! - `AssertCallbackRefuse` stores php-src's `Invalid callback ...` text for a callback that
//!   cannot be called; `assert()` raises it as an `Error` when an assertion fails.
//! - The second operand of Bind and Refuse is the `_assert_bindings` entry: the callback
//!   installed at run time, the startup `assert.callback`, or the failed assertion's.
//! - `AssertCallbackSettle` rethrows what an error handler threw for the `ini_set()`
//!   deprecation, which the runtime keeps until the callback is bound.

use crate::codegen::abi;
use crate::codegen::callable_descriptor;
use crate::codegen::Result;
use crate::ir::Instruction;

use super::super::super::context::FunctionContext;
use super::super::expect_operand;

/// Answers the pending callback, retained, or a null cell.
pub(super) fn lower_assert_callback_take(ctx: &mut FunctionContext<'_>) {
    abi::emit_call_label(ctx.emitter, "__rt_assert_callback_take");
}

/// Answers the callback a failed `assert()` calls, retained: the stored one, else a string cell
/// with the startup `assert.callback`, else a null cell.
pub(super) fn lower_assert_callback_current(ctx: &mut FunctionContext<'_>) {
    abi::emit_call_label(ctx.emitter, "__rt_assert_callback_current");
}

/// Rethrows the exception an error handler threw for the deprecation of the store just bound.
pub(super) fn lower_assert_callback_settle(ctx: &mut FunctionContext<'_>) {
    abi::emit_call_label(ctx.emitter, "__rt_assert_callback_settle");
}

/// Stores a retained descriptor and this site's scope word in one `_assert_bindings` entry.
pub(super) fn lower_assert_callback_bind(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let descriptor = expect_operand(inst, 0)?;
    let which = expect_operand(inst, 1)?;
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(descriptor)?;
    callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    ctx.load_value_to_result(which)?;
    let target = ctx.emitter.target;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), result);
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 1));
    let scope = (ctx.lexical_class_id() << 2)
        | crate::codegen::runtime_callable_invoker::CALLABLE_PROFILE_WARN_BY_REF;
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), scope);
    abi::emit_call_label(ctx.emitter, "__rt_assert_callback_bind");
    Ok(())
}

/// Stores the refusal text of a callback that cannot be called in one `_assert_bindings` entry.
pub(super) fn lower_assert_callback_refuse(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let message = expect_operand(inst, 0)?;
    let which = expect_operand(inst, 1)?;
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(which)?;
    abi::emit_push_reg(ctx.emitter, result);
    ctx.load_string_value_to_regs(
        message,
        abi::int_arg_reg_name(target, 1),
        abi::int_arg_reg_name(target, 2),
    )?;
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 0));
    abi::emit_call_label(ctx.emitter, "__rt_assert_callback_refuse");
    Ok(())
}
