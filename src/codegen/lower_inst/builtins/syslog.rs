//! Purpose:
//! Lowers `openlog()`, `syslog()` and `closelog()` onto their runtime helpers, and the
//! internal setter of the live `syslog.filter`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions::group_11`.
//!
//! Key details:
//! - The arguments bind left to right by PHP's parameter rules through the caller's
//!   `strict_types`, with the shared scalar guards: a `Stringable` object converts, an array or
//!   another object throws `TypeError`, and coercive mode converts a scalar and deprecates
//!   `null`. A callable wrapper passes them as `mixed` so the invoker casts nothing first.
//! - The `string` keeps its NUL bytes, as php's `Z_PARAM_STRING` and `Z_PARAM_STR` do: the
//!   C library reads a prefix up to the first one, and `syslog()` writes them as `\x00`. From
//!   php 8.6 on, the prefix is a `Z_PARAM_PATH`, which throws `ValueError` for one.
//! - A `Stringable` argument's text is a fresh heap string: a cleanup record releases it if a
//!   later argument throws, and the lowering frees it after the call.
//! - The three answer `true`.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::scalar_param_guard::{
    emit_builtin_int_argument, emit_builtin_string_argument, BuiltinScalarParam,
};
use crate::codegen::{abi, Result};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget};

use super::{ensure_arg_count, expect_operand, store_if_result};

// The temporary stack area the arguments bind into, in bytes from its base.
const ARG_TEXT: usize = 0;
const ARG_TEXT_LEN: usize = 8;
/// `openlog()`'s `$flags`, or `syslog()`'s `$priority`.
const ARG_FIRST_INT: usize = 16;
/// `openlog()`'s `$facility`.
const ARG_SECOND_INT: usize = 24;
/// An owned `Stringable` text, or 0.
const ARG_OWNER: usize = 32;
/// The cleanup record that releases that text if a later argument throws.
const ARG_RECORD: usize = 48;
const ARG_AREA: usize = ARG_RECORD + crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE;

/// Returns whether the call binds its arguments under `strict_types=1`: a direct call carries
/// its file's mode, and a callable wrapper reads its caller's.
fn strict_call(inst: &Instruction) -> bool {
    matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    )
}

/// Binds the `string` operand `index` as parameter `position` named `param_name`, stores its
/// text, and arms the cleanup record for an owned `Stringable` text.
fn bind_text(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    index: usize,
    param_name: &str,
) -> Result<()> {
    let param = BuiltinScalarParam { function: name, position: index + 1, name: param_name, strict: strict_call(inst) };
    emit_builtin_string_argument(ctx, inst, expect_operand(inst, index)?, &param, ARG_OWNER)?;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_store_to_sp(ctx.emitter, length, ARG_TEXT_LEN);
    // -- `__toString()` ran user code: later diagnostics name this call's line again --
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    // -- from here on the record releases an owned text if anything throws --
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    for word in (0..crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE).step_by(8) {
        abi::emit_store_to_sp(ctx.emitter, result, ARG_RECORD + word);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    abi::emit_guard_owned_at_stack(ctx.emitter, result, "__rt_exception_release_owned", ARG_RECORD);
    Ok(())
}

/// Binds the `int` operand `index` as parameter `position` named `param_name` and stores it
/// at `slot`.
fn bind_int(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    index: usize,
    param_name: &str,
    slot: usize,
) -> Result<()> {
    let param = BuiltinScalarParam { function: name, position: index + 1, name: param_name, strict: strict_call(inst) };
    emit_builtin_int_argument(ctx, expect_operand(inst, index)?, &param)?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, result, slot);
    Ok(())
}

/// Calls `runtime_label`, then drops the cleanup record and frees an owned text, and answers
/// `true`.
fn call_and_release(ctx: &mut FunctionContext<'_>, inst: &Instruction, runtime_label: &str) -> Result<()> {
    abi::emit_call_label(ctx.emitter, runtime_label);
    // -- the text was only lent: drop the record, then an owned text --
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_unguard_owned_at_stack(ctx.emitter, ARG_RECORD);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
    abi::emit_release_temporary_stack(ctx.emitter, ARG_AREA);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    store_if_result(ctx, inst)
}

/// Throws php 8.6's `ValueError` when the prefix bound at `ARG_TEXT` holds a NUL byte.
fn refuse_prefix_nul(ctx: &mut FunctionContext<'_>) {
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, ARG_TEXT_LEN);
    let scan = ctx.next_label("openlog_nul_scan");
    let nul = ctx.next_label("openlog_nul");
    let clean = ctx.next_label("openlog_no_nul");
    crate::codegen::lower_inst::str_nul_guard::emit_nul_scan(ctx, &scan, &nul, &clean);
    ctx.emitter.label(&nul);
    crate::codegen::lower_inst::exceptions::emit_value_error(
        ctx,
        "openlog(): Argument #1 ($prefix) must not contain any null bytes",
    );
    ctx.emitter.label(&clean);
}

/// Lowers `openlog($prefix, $flags, $facility)`.
pub(crate) fn lower_openlog(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "openlog";
    ensure_arg_count(inst, name, 3)?;
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    assert!(ARG_AREA % 16 == 0 && ARG_OWNER + 8 <= ARG_RECORD);
    abi::emit_reserve_temporary_stack(ctx.emitter, ARG_AREA);
    // -- the arguments bind left to right, so the first one php refuses is the one named --
    bind_text(ctx, inst, name, 0, "prefix")?;
    if crate::codegen::compile_php_version() >= crate::php_version::PhpVersion::Php86 {
        refuse_prefix_nul(ctx);
    }
    bind_int(ctx, inst, name, 1, "flags", ARG_FIRST_INT)?;
    bind_int(ctx, inst, name, 2, "facility", ARG_SECOND_INT)?;
    let target = ctx.emitter.target;
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 0), ARG_TEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), ARG_TEXT_LEN);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 2), ARG_FIRST_INT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 3), ARG_SECOND_INT);
    call_and_release(ctx, inst, "__rt_openlog")
}

/// Lowers `syslog($priority, $message)`.
pub(crate) fn lower_syslog(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "syslog";
    ensure_arg_count(inst, name, 2)?;
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    assert!(ARG_AREA % 16 == 0 && ARG_OWNER + 8 <= ARG_RECORD);
    abi::emit_reserve_temporary_stack(ctx.emitter, ARG_AREA);
    // -- `$priority` binds before `$message`, whose text may need the cleanup record --
    bind_int(ctx, inst, name, 0, "priority", ARG_FIRST_INT)?;
    bind_text(ctx, inst, name, 1, "message")?;
    let target = ctx.emitter.target;
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 0), ARG_FIRST_INT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), ARG_TEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 2), ARG_TEXT_LEN);
    call_and_release(ctx, inst, "__rt_syslog")
}

/// Lowers `closelog()`.
pub(crate) fn lower_closelog(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "closelog", 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_closelog");
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_set_syslog_filter($mode)`: stores the `PHP_SYSLOG_FILTER_*`
/// number the next `syslog()` reads.
pub(crate) fn lower_set_syslog_filter(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "__elephc_set_syslog_filter", 1)?;
    ctx.load_value_to_result(expect_operand(inst, 0)?)?;
    ctx.emitter.comment("__elephc_set_syslog_filter()");
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, crate::codegen_support::runtime::SYSLOG_FILTER, 0);
    store_if_result(ctx, inst)
}
