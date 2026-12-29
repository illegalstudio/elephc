//! Purpose:
//! Lowers `chroot()`, `cli_set_process_title()` and `cli_get_process_title()` onto their runtime
//! helpers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions::group_11`.
//!
//! Key details:
//! - The `string` argument binds by PHP's parameter rules through the caller's `strict_types`,
//!   as the highlighters' does: a `Stringable` object converts, an array or another object
//!   throws `TypeError`, and coercive mode converts a scalar and deprecates `null`. A callable
//!   wrapper passes it as `mixed` so the invoker casts nothing first.
//! - `chroot()` refuses a path with a NUL byte as php's `Z_PARAM_PATH` does, after it binds;
//!   `cli_set_process_title()` keeps NUL bytes in the title, as php's `Z_PARAM_STRING` does.
//! - A `Stringable` argument's text is a fresh heap string: a cleanup record releases it if the
//!   `ValueError` or a warning handler throws, and the lowering frees it after the call.
//! - The runtime raises the warnings after `publish_diagnostic_site`, so they name the call.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::scalar_param_guard::{emit_builtin_string_argument, BuiltinScalarParam};
use crate::codegen::{abi, Result};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget};

use super::{ensure_arg_count, expect_operand, store_if_result};

// The temporary stack area the argument binds into, in bytes from its base.
const ARG_TEXT: usize = 0;
const ARG_TEXT_LEN: usize = 8;
/// The runtime's answer while an owned text is released.
const ARG_RESULT: usize = 16;
/// An owned `Stringable` text, or 0.
const ARG_OWNER: usize = 24;
/// The cleanup record that releases that text if the call throws.
const ARG_RECORD: usize = 32;
const ARG_AREA: usize = ARG_RECORD + crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE;

/// Lowers `chroot($directory)`.
pub(crate) fn lower_chroot(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_string_call(ctx, inst, "chroot", "directory", "__rt_chroot", true)
}

/// Lowers `cli_set_process_title($title)`.
pub(crate) fn lower_cli_set_process_title(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_string_call(ctx, inst, "cli_set_process_title", "title", "__rt_cli_set_process_title", false)
}

/// Lowers `cli_get_process_title()`, which answers a fresh `Mixed` cell.
pub(crate) fn lower_cli_get_process_title(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "cli_get_process_title", 0)?;
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    abi::emit_call_label(ctx.emitter, "__rt_cli_get_process_title");
    store_if_result(ctx, inst)
}

/// Binds the one `string` argument of `name`, refusing a NUL byte when `path` is set, and calls
/// `runtime_label` with its pointer and length; the runtime answers a bare boolean.
fn lower_string_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    param_name: &str,
    runtime_label: &str,
    path: bool,
) -> Result<()> {
    ensure_arg_count(inst, name, 1)?;
    let subject = expect_operand(inst, 0)?;
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    // A direct call carries its file's `strict_types`; a callable wrapper reads its caller's.
    let strict = matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    );
    assert!(ARG_AREA % 16 == 0 && ARG_OWNER + 8 <= ARG_RECORD);
    abi::emit_reserve_temporary_stack(ctx.emitter, ARG_AREA);
    let param = BuiltinScalarParam { function: name, position: 1, name: param_name, strict };
    emit_builtin_string_argument(ctx, inst, subject, &param, ARG_OWNER)?;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_store_to_sp(ctx.emitter, length, ARG_TEXT_LEN);
    // -- `__toString()` ran user code: later diagnostics name this call's line again --
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    // -- from here on the record releases an owned text if anything throws --
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    for word in (0..crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE).step_by(8) {
        abi::emit_store_to_sp(ctx.emitter, result, ARG_RECORD + word);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    abi::emit_guard_owned_at_stack(ctx.emitter, result, "__rt_exception_release_owned", ARG_RECORD);
    if path {
        // -- php's Z_PARAM_PATH refuses a NUL byte once the path is bound --
        abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, ARG_TEXT);
        abi::emit_load_temporary_stack_slot(ctx.emitter, length, ARG_TEXT_LEN);
        let scan = ctx.next_label("process_path_nul_scan");
        let nul = ctx.next_label("process_path_nul");
        let clean = ctx.next_label("process_path_no_nul");
        crate::codegen::lower_inst::str_nul_guard::emit_nul_scan(ctx, &scan, &nul, &clean);
        ctx.emitter.label(&nul);
        let message = format!("{name}(): Argument #1 (${param_name}) must not contain any null bytes");
        super::super::exceptions::emit_value_error(ctx, &message);
        ctx.emitter.label(&clean);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 0), ARG_TEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), ARG_TEXT_LEN);
    abi::emit_call_label(ctx.emitter, runtime_label);
    // -- the text was only lent: drop the record, then an owned text, keeping the answer --
    abi::emit_store_to_sp(ctx.emitter, result, ARG_RESULT);
    abi::emit_unguard_owned_at_stack(ctx.emitter, ARG_RECORD);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    elephc_memoir::buffers::owned_bytes::emit_release_safe(ctx.emitter, result);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_RESULT);
    abi::emit_release_temporary_stack(ctx.emitter, ARG_AREA);
    store_if_result(ctx, inst)
}
