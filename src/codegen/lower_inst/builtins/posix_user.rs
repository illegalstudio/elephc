//! Purpose:
//! Binds PHP user lookup arguments and transfers the bridge's record to the runtime array builder.
//!
//! Called from:
//! - Typed runtime calls for `posix_getpwnam` and `posix_getpwuid`.
//!
//! Key details:
//! - Argument conversion runs before the record exists. The array builder copies the record,
//!   after which native lowering releases it and any converted username.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::scalar_param_guard::{
    emit_builtin_int_argument, emit_builtin_string_argument, BuiltinScalarParam,
};
use crate::codegen::{abi, Result};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget, RuntimeFnId};

use super::{ensure_arg_count, expect_operand, store_if_result};

const TEXT_OWNER: usize = 0;
const RECORD: usize = 8;
const RESULT: usize = 16;
const FRAME: usize = 32;

/// Lowers either account lookup, sharing result conversion and release.
pub(crate) fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    let by_name = target == RuntimeFnId::PosixGetpwnam;
    let (name, parameter, bridge) = if by_name {
        ("posix_getpwnam", "username", "elephc_posix_getpwnam")
    } else {
        ("posix_getpwuid", "user_id", "elephc_posix_getpwuid")
    };
    ensure_arg_count(inst, name, 1)?;
    let operand = expect_operand(inst, 0)?;
    let strict = matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
            strict_types: Some(true), ..
        }))
    );
    let param = BuiltinScalarParam { function: name, position: 1, name: parameter, strict };
    let platform = ctx.emitter.target;
    let ret = abi::int_result_reg(ctx.emitter);
    let arg0 = abi::int_arg_reg_name(platform, 0);
    abi::emit_reserve_temporary_stack(ctx.emitter, FRAME);
    if by_name {
        emit_builtin_string_argument(ctx, inst, operand, &param, TEXT_OWNER)?;
        let (pointer, length) = abi::string_result_regs(ctx.emitter);
        abi::emit_reg_move(ctx.emitter, arg0, pointer);
        abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(platform, 1), length);
    } else {
        emit_builtin_int_argument(ctx, operand, &param)?;
        abi::emit_reg_move(ctx.emitter, arg0, ret);
    }
    ctx.emitter.bl_c(bridge);
    abi::emit_store_to_sp(ctx.emitter, ret, RECORD);
    abi::emit_reg_move(ctx.emitter, arg0, ret);
    abi::emit_call_label(ctx.emitter, "__rt_posix_user_array");
    abi::emit_store_to_sp(ctx.emitter, ret, RESULT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg0, RECORD);
    ctx.emitter.bl_c("elephc_posix_user_free");
    if by_name {
        abi::emit_load_temporary_stack_slot(ctx.emitter, ret, TEXT_OWNER);
        abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, ret, RESULT);
    abi::emit_release_temporary_stack(ctx.emitter, FRAME);
    store_if_result(ctx, inst)
}
