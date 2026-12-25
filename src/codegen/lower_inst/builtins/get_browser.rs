//! Purpose:
//! Lowers `get_browser(?string $user_agent = null, bool $return_array = false)` onto
//! `__rt_get_browser`, which answers from the browscap table loaded at startup.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions::group_11`.
//!
//! Key details:
//! - The arguments bind by php's parameter rules, left to right and by the caller's
//!   `strict_types`, as the highlighters' do: `$user_agent` as a `?string` (null, statically or
//!   boxed, leaves the agent to `$_SERVER`), then `$return_array` as a `bool`. A callable
//!   wrapper passes both as `mixed` so the invoker casts nothing first.
//! - A `Stringable` agent's text is a fresh heap string: a cleanup record releases it if
//!   `$return_array` or the call throws, and the lowering frees it after the call.
//! - The answer is a boxed `Mixed`: a `stdClass`, an array or `false`.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::scalar_param_guard::{
    emit_builtin_bool_argument, emit_builtin_nullable_string_argument, BuiltinScalarParam,
};
use crate::codegen::{abi, CodegenIrError, Result};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget, ValueId};

use super::store_if_result;

// The temporary stack area the arguments bind into, in bytes from its base.
const ARG_AGENT: usize = 0;
const ARG_AGENT_LEN: usize = 8;
/// 1 once a non-null agent bound.
const ARG_GIVEN: usize = 16;
/// An owned `Stringable` text, or 0.
const ARG_OWNER: usize = 24;
/// The cleanup record that releases that text if `$return_array` or the call throws.
const ARG_RECORD: usize = 32;
const ARG_ARRAY: usize = ARG_RECORD + crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE;
const ARG_AREA: usize = (ARG_ARRAY + 8 + 15) & !15;

/// Lowers `get_browser()`.
pub(crate) fn lower_get_browser(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "get_browser";
    if inst.operands.len() > 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "{name} expected 0 to 2 args, got {}",
            inst.operands.len()
        )));
    }
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    // A direct call carries its file's `strict_types`; a callable wrapper reads its caller's.
    let strict = matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    );
    abi::emit_reserve_temporary_stack(ctx.emitter, ARG_AREA);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    for slot in [ARG_AGENT, ARG_AGENT_LEN, ARG_GIVEN, ARG_OWNER] {
        abi::emit_store_to_sp(ctx.emitter, result, slot);
    }
    if let Some(agent) = inst.operands.first().copied() {
        let param = BuiltinScalarParam { function: name, position: 1, name: "user_agent", strict };
        emit_nullable_agent(ctx, inst, agent, &param)?;
        // -- `__toString()` ran user code: later diagnostics name this call's line again --
        crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    }
    // -- from here on the record releases an owned text if anything throws --
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    for word in (0..crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE).step_by(8) {
        abi::emit_store_to_sp(ctx.emitter, result, ARG_RECORD + word);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    abi::emit_guard_owned_at_stack(ctx.emitter, result, "__rt_exception_release_owned", ARG_RECORD);
    match inst.operands.get(1).copied() {
        Some(flag) => {
            let param = BuiltinScalarParam { function: name, position: 2, name: "return_array", strict };
            emit_builtin_bool_argument(ctx, flag, &param)?;
        }
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_store_to_sp(ctx.emitter, result, ARG_ARRAY);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 0), ARG_AGENT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), ARG_AGENT_LEN);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 2), ARG_GIVEN);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 3), ARG_ARRAY);
    abi::emit_call_label(ctx.emitter, crate::codegen_support::runtime::GET_BROWSER);
    // -- the text was only lent: drop the record, then an owned text, keeping the answer --
    abi::emit_store_to_sp(ctx.emitter, result, ARG_ARRAY);
    abi::emit_unguard_owned_at_stack(ctx.emitter, ARG_RECORD);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_ARRAY);
    abi::emit_release_temporary_stack(ctx.emitter, ARG_AREA);
    store_if_result(ctx, inst)
}

/// Binds `$user_agent` as php's `?string`: null, statically or in a box, leaves `ARG_GIVEN` at
/// 0; any other value binds as a `string` into `ARG_AGENT` / `ARG_AGENT_LEN`, its owned text
/// recorded at `ARG_OWNER`.
fn emit_nullable_agent(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    agent: ValueId,
    param: &BuiltinScalarParam<'_>,
) -> Result<()> {
    let done = ctx.next_label("get_browser_agent_done");
    emit_builtin_nullable_string_argument(ctx, inst, agent, param, ARG_OWNER, &done)?;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, pointer, ARG_AGENT);
    abi::emit_store_to_sp(ctx.emitter, length, ARG_AGENT_LEN);
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_store_to_sp(ctx.emitter, result, ARG_GIVEN);
    ctx.emitter.label(&done);
    Ok(())
}
