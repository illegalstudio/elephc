//! Purpose:
//! Lowers `register_shutdown_function()`'s typed Core operation onto the runtime queue.
//!
//! Called from:
//! - `crate::codegen::lower_inst::core_builtins::lower_core_builtin`.
//!
//! Key details:
//! - The queue takes its own owners: a retained descriptor and a boxed copy of the argument
//!   container, normalized exactly as a `call_user_func()` invocation would pass it.
//! - The scope word is the registration site's: php-src resolves the callable where
//!   `register_shutdown_function()` is called, so a private method registered from inside its
//!   class stays callable at shutdown. Calls are weak-mode, as engine-initiated calls are, and
//!   ask for PHP's warning when a by-reference parameter receives a value.

use crate::codegen::abi;
use crate::codegen::callable_descriptor;
use crate::codegen::Result;
use crate::ir::Instruction;

use super::super::super::context::FunctionContext;
use super::super::expect_operand;

/// Queues the descriptor and argument container of one `register_shutdown_function()` call.
pub(super) fn lower_register_shutdown_function(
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
    abi::emit_call_label(ctx.emitter, "__rt_shutdown_register");
    Ok(())
}
