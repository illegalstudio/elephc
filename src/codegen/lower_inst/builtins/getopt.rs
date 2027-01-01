//! Purpose:
//! Lowers `getopt()`: the `$long_options` type check, the call that parses the process
//! arguments, the reads of the `$rest_index` and the throwable it left behind, and the settle
//! that throws what a long option conversion threw.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions::group_11`.
//!
//! Key details:
//! - `__rt_getopt` (`crate::codegen_support::runtime`) takes the short specification's
//!   pointer and length and the address of a borrowed tag/payload cell holding
//!   `$long_options`, or null when the call passed none. It returns a fresh `Mixed` cell.
//! - A boxed `$long_options` that holds no array raises PHP's TypeError in its own operation,
//!   which the EIR lowering emits before `$rest_index` takes 1, so the TypeError leaves the
//!   variable untouched and a handler run by the parse sees 1, as in php-src.
//! - A long option conversion that throws does not leave `__rt_getopt`: the throwable waits
//!   in `GETOPT_DEFERRED_THROW`, and the runtime's own reference to the long options in
//!   `GETOPT_LONG_OPTIONS`. The takes right after the call read and clear both words, so a
//!   `getopt()` that a destructor runs later finds them clear. The settle gets both as operands
//!   once the `$rest_index` store has run: it releases the long options, then the result, and
//!   throws.
//! - A `--web` build serves requests, not a command line: PHP-FPM, whose `register_argc_argv`
//!   is off, answers `false` and leaves `$rest_index` at 1, and so does this lowering, without
//!   calling the runtime.

use crate::codegen::abi;
use crate::codegen::{CodegenIrError, Result};
use crate::codegen_support::runtime::{
    getopt_settle_input_regs, GETOPT_DEFERRED_THROW, GETOPT_LONG_OPTIONS, GETOPT_REST_INDEX,
};
use crate::ir::Instruction;
use crate::types::PhpType;
use super::super::super::context::FunctionContext;
use super::{expect_operand, store_if_result};

/// Bytes of the borrowed `$long_options` cell on the temporary stack.
const BORROWED_BYTES: usize = 32;
/// The runtime tag of `false`.
const TAG_BOOL: i64 = 3;

/// Lowers `getopt($short_options[, $long_options])` onto `__rt_getopt`.
pub(crate) fn lower_getopt(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "getopt";
    if inst.operands.is_empty() || inst.operands.len() > 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 or 2 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let short = expect_operand(inst, 0)?;
    let long = inst.operands.get(1).copied();
    let target = ctx.emitter.target;
    if let Some(long) = long {
        long_options_boxed(ctx, long)?;
    }
    if ctx.web {
        emit_web_answer(ctx);
        return store_if_result(ctx, inst);
    }
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    if let Some(long) = long {
        abi::emit_reserve_temporary_stack(ctx.emitter, BORROWED_BYTES);
        super::arrays::store_borrowed_cell(ctx, long, 0)?;
    }
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    super::strings::load_value_as_string_to_regs(ctx, short, name, pointer, length)?;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), pointer);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 1), length);
    let cell = abi::int_arg_reg_name(target, 2);
    if long.is_some() {
        abi::emit_temporary_stack_address(ctx.emitter, cell, 0);
    } else {
        abi::emit_load_int_immediate(ctx.emitter, cell, 0);
    }
    abi::emit_call_label(ctx.emitter, "__rt_getopt");
    if long.is_some() {
        abi::emit_release_temporary_stack(ctx.emitter, BORROWED_BYTES);
    }
    store_if_result(ctx, inst)
}

/// Returns whether `$long_options` is boxed, so its type is only known at run time; a typed
/// array is accepted as it is, and any other type is a malformed module.
fn long_options_boxed(ctx: &FunctionContext<'_>, long: crate::ir::ValueId) -> Result<bool> {
    match ctx.value_php_type(long)?.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => Ok(true),
        PhpType::Array(_) | PhpType::AssocArray { .. } => Ok(false),
        other => Err(CodegenIrError::invalid_module(format!(
            "getopt expects an array or a boxed value for $long_options, got {:?}",
            other
        ))),
    }
}

/// Lowers the `$long_options` type check: a boxed value that holds no array raises PHP's
/// TypeError, and a typed array needs no check.
pub(crate) fn lower_getopt_long_options_guard(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "getopt", 1)?;
    let long = expect_operand(inst, 0)?;
    if long_options_boxed(ctx, long)? {
        let result = abi::int_result_reg(ctx.emitter);
        ctx.load_value_to_result(long)?;
        super::arrays::emit_mixed_array_argument_guard(ctx, "getopt", "#2 ($long_options)", result)?;
    }
    store_if_result(ctx, inst)
}

/// Lowers the take of what a long option conversion threw: an owned object pointer, or 0.
pub(crate) fn lower_getopt_take_throw(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_take(ctx, inst, GETOPT_DEFERRED_THROW)
}

/// Lowers the take of the runtime's own reference to the long options: an owned hash
/// pointer, or 0.
pub(crate) fn lower_getopt_take_long_options(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_take(ctx, inst, GETOPT_LONG_OPTIONS)
}

/// Moves the word `__rt_getopt` left in `symbol` into the result and clears it, right after
/// the call. A `--web` build calls no runtime, so it takes 0.
fn lower_take(ctx: &mut FunctionContext<'_>, inst: &Instruction, symbol: &str) -> Result<()> {
    super::ensure_arg_count(inst, "getopt", 1)?;
    let result = abi::int_result_reg(ctx.emitter);
    if ctx.web {
        abi::emit_load_int_immediate(ctx.emitter, result, 0);
    } else {
        abi::emit_load_symbol_to_reg(ctx.emitter, result, symbol, 0);
        abi::emit_store_zero_to_symbol(ctx.emitter, symbol, 0);
    }
    store_if_result(ctx, inst)
}

/// Lowers the settle after the `$rest_index` store: `__rt_getopt_settle` takes the call's
/// result, the taken throwable and the taken long options, releases the long options, and
/// when something threw it releases the result and throws. A `--web` build calls no runtime,
/// so it has nothing to settle.
pub(crate) fn lower_getopt_settle(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count(inst, "getopt", 3)?;
    let options = expect_operand(inst, 0)?;
    let thrown = expect_operand(inst, 1)?;
    let long = expect_operand(inst, 2)?;
    if !ctx.web {
        let [thrown_reg, long_reg] = getopt_settle_input_regs(ctx.emitter.target.arch);
        ctx.load_value_to_reg(thrown, thrown_reg)?;
        ctx.load_value_to_reg(long, long_reg)?;
        ctx.load_value_to_result(options)?;
        abi::emit_call_label(ctx.emitter, "__rt_getopt_settle");
    }
    store_if_result(ctx, inst)
}

/// Answers a `--web` call: `$rest_index` becomes 1 and the result a boxed `false`.
fn emit_web_answer(ctx: &mut FunctionContext<'_>) {
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, GETOPT_REST_INDEX, 0);
    let target = ctx.emitter.target;
    let (tag, low, high) = match target.arch {
        crate::codegen::platform::Arch::AArch64 => ("x0", "x1", "x2"),
        crate::codegen::platform::Arch::X86_64 => ("rax", "rdi", "rsi"),
    };
    abi::emit_load_int_immediate(ctx.emitter, tag, TAG_BOOL);
    abi::emit_load_int_immediate(ctx.emitter, low, 0);
    abi::emit_load_int_immediate(ctx.emitter, high, 0);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
}

/// Lowers the read of `$rest_index`: the argument index the last `getopt()` call stopped at.
/// Its operand, that call's result, only orders the read after the call.
pub(crate) fn lower_getopt_rest_index(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count(inst, "getopt", 1)?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, GETOPT_REST_INDEX, 0);
    store_if_result(ctx, inst)
}
