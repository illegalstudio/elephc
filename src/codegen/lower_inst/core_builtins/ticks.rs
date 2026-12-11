//! Purpose:
//! Lowers the typed Core operations behind `declare(ticks=N)`: the tick counter and the
//! registration and removal of tick functions.
//!
//! Called from:
//! - `crate::codegen::lower_inst::core_builtins::lower_core_builtin`.
//!
//! Key details:
//! - A tick counts on the program-wide counter and, when it reaches N, dispatches pending
//!   PCNTL signals first (when the module installs signal handlers) and then runs the tick
//!   functions, the order php-src's request startup registers its tick handlers in.
//! - Registration mirrors `register_shutdown_function()`: the list takes a retained descriptor
//!   and a boxed copy of the argument container, and the scope word is the registration site's.
//! - Removal borrows the descriptor and returns whether a running tick function matched.

use crate::codegen::abi;
use crate::codegen::callable_descriptor;
use crate::codegen::Result;
use crate::ir::Instruction;

use super::super::super::context::FunctionContext;
use super::super::expect_operand;

/// Counts one tickable statement and runs the tick handlers every N statements.
pub(super) fn lower_tick(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let ticks = expect_operand(inst, 0)?;
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(ticks)?;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), result);
    abi::emit_call_label(ctx.emitter, "__rt_tick_count");
    let done = ctx.next_label("tick_done");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
    if ctx.uses_pcntl_signal_handlers() {
        // pcntl registers its tick handler at request startup, before any user tick function.
        super::super::builtins::pcntl_handlers::emit_initialize_signal_bridge_slots(ctx);
        abi::emit_call_label(ctx.emitter, "__rt_pcntl_dispatch_pending");
    }
    abi::emit_call_label(ctx.emitter, "__rt_tick_run");
    ctx.emitter.label(&done);
    Ok(())
}

/// Appends the descriptor and argument container of one `register_tick_function()` call.
pub(super) fn lower_register_tick_function(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let descriptor = expect_operand(inst, 0)?;
    let container = expect_operand(inst, 1)?;
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(descriptor)?;
    callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    super::super::callables::emit_normalized_invoker_arg_container(ctx, container, false)?;
    let target = ctx.emitter.target;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 1), result);
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 0));
    let scope = (ctx.lexical_class_id() << 2)
        | crate::codegen::runtime_callable_invoker::CALLABLE_PROFILE_WARN_BY_REF;
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), scope);
    abi::emit_call_label(ctx.emitter, "__rt_tick_register");
    // php-src's register_tick_function() always returns true.
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    Ok(())
}

/// Removes the first tick function matching a borrowed descriptor; the result is whether a
/// running tick function matched.
pub(super) fn lower_unregister_tick_function(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let descriptor = expect_operand(inst, 0)?;
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(descriptor)?;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), result);
    abi::emit_call_label(ctx.emitter, "__rt_tick_unregister");
    Ok(())
}
