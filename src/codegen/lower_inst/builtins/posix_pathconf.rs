//! Purpose:
//! Lowers POSIX path and descriptor limit queries without changing their PHP binding rules.
//!
//! Called from:
//! - The typed runtime function dispatcher.
//!
//! Key details:
//! - The temporary guard owns any path text produced by coercion until both arguments bind.
//! - Both bridge calls produce an integer limit or a status that maps to a PHP diagnostic or false.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::core_builtins::publish_diagnostic_site;
use crate::codegen::lower_inst::scalar_param_guard::{
    emit_builtin_descriptor_argument, emit_builtin_int_argument, emit_builtin_string_argument,
    BuiltinScalarParam,
};
use crate::codegen::platform::Arch;
use crate::codegen::{abi, Result};
use crate::codegen_support::emit_box_current_value_as_mixed;
use crate::ir::{Immediate, Instruction, RuntimeCallTarget, RuntimeFnId, ValueId};
use crate::types::PhpType;
use elephc_pcntl::{
    FPATHCONF_CLOSED_STREAM_MESSAGE, FPATHCONF_FD_OUT_OF_RANGE, FPATHCONF_FD_RANGE_WARNING,
    PATHCONF_EMPTY_PATH, PATHCONF_EMPTY_PATH_MESSAGE, PATHCONF_EMPTY_PATH_MESSAGE_83, PATHCONF_FAILED,
    PATHCONF_NUL_IN_PATH, PATHCONF_NUL_IN_PATH_MESSAGE,
};

use super::{ensure_arg_count, expect_operand, store_if_result};

const PATH_POINTER: usize = 0;
const PATH_LENGTH: usize = 8;
const PATH_OWNER: usize = 16;
const RESULT: usize = 24;
const GUARD: usize = 32;
const GUARD_SIZE: usize = crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE;
const FRAME: usize = GUARD + GUARD_SIZE;

/// Binds the two operands in order and boxes the bridge result.
pub(crate) fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    let by_path = target == RuntimeFnId::PosixPathconf;
    let (name, subject_name) = if by_path {
        ("posix_pathconf", "path")
    } else {
        ("posix_fpathconf", "file_descriptor")
    };
    ensure_arg_count(inst, name, 2)?;
    let strict = matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
            strict_types: Some(true), ..
        }))
    );
    let subject = BuiltinScalarParam { function: name, position: 1, name: subject_name, strict };
    let selector = BuiltinScalarParam { function: name, position: 2, name: "name", strict };
    let subject_value = expect_operand(inst, 0)?;
    let selector_value = expect_operand(inst, 1)?;
    let ret = abi::int_result_reg(ctx.emitter);
    let platform = ctx.emitter.target;
    let arg0 = abi::int_arg_reg_name(platform, 0);
    let arg1 = abi::int_arg_reg_name(platform, 1);
    publish_diagnostic_site(ctx, inst);
    if by_path {
        abi::emit_reserve_temporary_stack(ctx.emitter, FRAME);
        emit_builtin_string_argument(ctx, inst, subject_value, &subject, PATH_OWNER)?;
        let (pointer, length) = abi::string_result_regs(ctx.emitter);
        abi::emit_store_to_sp(ctx.emitter, pointer, PATH_POINTER);
        abi::emit_store_to_sp(ctx.emitter, length, PATH_LENGTH);
        publish_diagnostic_site(ctx, inst);
        // -- keep the coerced path alive across selector binding, including exceptions --
        abi::emit_load_int_immediate(ctx.emitter, ret, 0);
        for word in (0..GUARD_SIZE).step_by(8) {
            abi::emit_store_to_sp(ctx.emitter, ret, GUARD + word);
        }
        abi::emit_load_temporary_stack_slot(ctx.emitter, ret, PATH_OWNER);
        abi::emit_guard_owned_at_stack(ctx.emitter, ret, "__rt_exception_release_owned", GUARD);
        emit_builtin_int_argument(ctx, selector_value, &selector)?;
        abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(platform, 2), ret);
        abi::emit_load_temporary_stack_slot(ctx.emitter, arg0, PATH_POINTER);
        abi::emit_load_temporary_stack_slot(ctx.emitter, arg1, PATH_LENGTH);
        ctx.emitter.bl_c("elephc_posix_pathconf");
        abi::emit_store_to_sp(ctx.emitter, ret, RESULT);
        abi::emit_unguard_owned_at_stack(ctx.emitter, GUARD);
        abi::emit_load_temporary_stack_slot(ctx.emitter, ret, PATH_OWNER);
        abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
        abi::emit_load_temporary_stack_slot(ctx.emitter, ret, RESULT);
        abi::emit_release_temporary_stack(ctx.emitter, FRAME);
    } else {
        // -- PHP binds the selector before interpreting the untyped descriptor operand --
        emit_builtin_int_argument(ctx, selector_value, &selector)?;
        abi::emit_push_reg(ctx.emitter, ret);
        emit_descriptor(ctx, subject_value, &subject)?;
        abi::emit_reg_move(ctx.emitter, arg0, ret);
        abi::emit_pop_reg(ctx.emitter, arg1);
        let check_range = crate::codegen_support::compile_php_version().version_id() >= 80500;
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(platform, 2), i64::from(check_range));
        ctx.emitter.bl_c("elephc_posix_fpathconf");
    }
    emit_result(ctx, by_path);
    store_if_result(ctx, inst)
}

/// Unwraps a stream or binds an integer according to the call site's strictness.
fn emit_descriptor(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    param: &BuiltinScalarParam<'_>,
) -> Result<()> {
    let ty = ctx.raw_value_php_type(value)?;
    if matches!(ty, PhpType::Resource(_)) {
        ctx.load_value_to_result(value)?;
        super::posix::emit_reject_closed_stream(ctx, FPATHCONF_CLOSED_STREAM_MESSAGE);
        return Ok(());
    }
    if ty.codegen_repr() != PhpType::Mixed {
        return emit_builtin_descriptor_argument(ctx, value, param);
    }
    let scalar = ctx.next_label("fpathconf_scalar");
    let done = ctx.next_label("fpathconf_descriptor");
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // -- move the resource payload into the integer result register --
            ctx.emitter.instruction("cmp x0, #9");                              // mixed resource tag
            ctx.emitter.instruction(&format!("b.ne {scalar}"));                 // apply integer binding to other values
            ctx.emitter.instruction("mov x0, x1");                              // raw stream descriptor
        }
        Arch::X86_64 => {
            // -- move the resource payload into the integer result register --
            ctx.emitter.instruction("cmp rax, 9");                              // mixed resource tag
            ctx.emitter.instruction(&format!("jne {scalar}"));                  // apply integer binding to other values
            ctx.emitter.instruction("mov rax, rdi");                            // raw stream descriptor
        }
    }
    super::posix::emit_reject_closed_stream(ctx, FPATHCONF_CLOSED_STREAM_MESSAGE);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&scalar);
    emit_builtin_descriptor_argument(ctx, value, param)?;
    ctx.emitter.label(&done);
    Ok(())
}

fn emit_result(ctx: &mut FunctionContext<'_>, by_path: bool) {
    let failed = ctx.next_label("pathconf_false");
    let done = ctx.next_label("pathconf_result");
    if by_path {
        let empty_message = if crate::codegen_support::compile_php_version().version_id() < 80400 {
            PATHCONF_EMPTY_PATH_MESSAGE_83
        } else {
            PATHCONF_EMPTY_PATH_MESSAGE
        };
        for (status, message) in [
            (PATHCONF_EMPTY_PATH, empty_message),
            (PATHCONF_NUL_IN_PATH, PATHCONF_NUL_IN_PATH_MESSAGE),
        ] {
            let next = ctx.next_label("pathconf_next_status");
            branch_on_status(ctx, status, false, &next);
            super::super::exceptions::emit_value_error(ctx, message);
            ctx.emitter.label(&next);
        }
    } else {
        let next = ctx.next_label("fpathconf_next_status");
        branch_on_status(ctx, FPATHCONF_FD_OUT_OF_RANGE, false, &next);
        super::posix::emit_fd_range_warning(ctx, FPATHCONF_FD_RANGE_WARNING);
        abi::emit_jump(ctx.emitter, &failed);
        ctx.emitter.label(&next);
    }
    branch_on_status(ctx, PATHCONF_FAILED, true, &failed);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&failed);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    ctx.emitter.label(&done);
}

fn branch_on_status(ctx: &mut FunctionContext<'_>, status: i64, equal: bool, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let branch = if equal { "b.eq" } else { "b.ne" };
            // -- compare against a negative bridge status --
            ctx.emitter.instruction(&format!("cmn x0, #{}", -status));          // test the result against the status
            ctx.emitter.instruction(&format!("{branch} {label}"));              // select the status-specific path
        }
        Arch::X86_64 => {
            let branch = if equal { "je" } else { "jne" };
            // -- compare against a negative bridge status --
            ctx.emitter.instruction(&format!("cmp rax, {status}"));             // test the result against the status
            ctx.emitter.instruction(&format!("{branch} {label}"));              // select the status-specific path
        }
    }
}
