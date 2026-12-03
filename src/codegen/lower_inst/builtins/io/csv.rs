//! Purpose:
//! Lowers the CSV builtins `str_getcsv()`, `fgetcsv()`, and `fputcsv()` onto the shared
//! CSV runtime family (`__rt_csv_controls`, `__rt_csv_parse`, `__rt_fgetcsv`, `__rt_fputcsv`).
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions` for `RuntimeFnId::{StrGetcsv, Fgetcsv, Fputcsv}`.
//!
//! Key details:
//! - Omitted trailing operands take PHP 8.5's defaults (`","`, `"\""`, `"\\"`, `"\n"`); the
//!   `$escape` deprecation for an omitted escape is raised earlier by the builtin's EIR hook.
//! - `__rt_csv_controls` validates and packs the three control strings first, so a bad
//!   control throws php-src's `ValueError` before any stream byte is read or written.

use super::*;
use super::super::strings::load_as_int;

/// `__rt_csv_controls` selector for `str_getcsv()` messages.
const SELECTOR_STR_GETCSV: i64 = 0;
/// `__rt_csv_controls` selector for `fgetcsv()` messages.
const SELECTOR_FGETCSV: i64 = 1;
/// `__rt_csv_controls` selector for `fputcsv()` messages.
const SELECTOR_FPUTCSV: i64 = 2;

/// PHP 8.5 defaults for the separator, enclosure, and escape controls, in operand order.
const CONTROL_DEFAULTS: [&[u8]; 3] = [b",", b"\"", b"\\"];

/// Loads one string operand into the string result registers, or a literal default when the
/// call omitted it.
fn load_string_or_default(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    index: usize,
    default: &[u8],
    context: &str,
) -> Result<()> {
    if let Some(value) = inst.operands.get(index).copied() {
        return load_string_to_result(ctx, value, context);
    }
    let (label, len) = ctx.data.add_string(default);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
    Ok(())
}

/// Validates and packs the separator/enclosure/escape operands starting at `first`, leaving
/// the packed control word in the integer result register.
fn emit_csv_controls(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    first: usize,
    selector: i64,
    name: &str,
) -> Result<()> {
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    for (offset, default) in CONTROL_DEFAULTS.iter().enumerate() {
        load_string_or_default(ctx, inst, first + offset, default, name)?;
        abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg_pair(ctx.emitter, "x5", "x6");
            abi::emit_pop_reg_pair(ctx.emitter, "x3", "x4");
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            abi::emit_load_int_immediate(ctx.emitter, "x0", selector);
        }
        Arch::X86_64 => {
            abi::emit_pop_reg_pair(ctx.emitter, "r9", "r10");
            abi::emit_pop_reg_pair(ctx.emitter, "rcx", "r8");
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
            abi::emit_load_int_immediate(ctx.emitter, "rdi", selector);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_csv_controls");
    Ok(())
}

/// Lowers `str_getcsv(string, separator?, enclosure?, escape?)` through the shared parser.
pub(crate) fn lower_str_getcsv(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "str_getcsv", 1, 4)?;
    emit_csv_controls(ctx, inst, 1, SELECTOR_STR_GETCSV, "str_getcsv control")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    let subject = expect_operand(inst, 0)?;
    load_string_to_result(ctx, subject, "str_getcsv string")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // pass the record pointer to the CSV parser
            ctx.emitter.instruction("mov x1, x2");                              // pass the record length to the CSV parser
            ctx.emitter.instruction("mov x2, #-1");                             // string mode: no stream to pull lines from
            abi::emit_pop_reg(ctx.emitter, "x3");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the record pointer to the CSV parser
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the record length to the CSV parser
            ctx.emitter.instruction("mov rdx, -1");                             // string mode: no stream to pull lines from
            abi::emit_pop_reg(ctx.emitter, "rcx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_csv_parse");
    store_if_result(ctx, inst)
}

/// Lowers `fgetcsv(stream, length?, separator?, enclosure?, escape?)`.
///
/// A null or omitted `$length` reads an unbounded line, like `0`.
pub(crate) fn lower_fgetcsv(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "fgetcsv", 1, 5)?;
    emit_csv_controls(ctx, inst, 2, SELECTOR_FGETCSV, "fgetcsv control")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    match inst.operands.get(1).copied() {
        Some(length) => load_as_int(ctx, length, "fgetcsv length")?,
        None => abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0),
    }
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    let stream = expect_operand(inst, 0)?;
    load_stream_fd_to_result(ctx, stream, "fgetcsv")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x1");
            abi::emit_pop_reg(ctx.emitter, "x2");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the stream fd to the fgetcsv runtime helper
            abi::emit_pop_reg(ctx.emitter, "rsi");
            abi::emit_pop_reg(ctx.emitter, "rdx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_fgetcsv");
    box_indexed_array_or_false_result(ctx);                                     // EOF is a null result, which PHP reports as false
    store_if_result(ctx, inst)
}

/// Lowers `fputcsv(stream, fields, separator?, enclosure?, escape?, eol?)` for string arrays.
///
/// An empty `[]` literal (`array<never>`) is accepted too: its zero-length header writes only
/// the line ending.
pub(crate) fn lower_fputcsv(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "fputcsv", 2, 6)?;
    let fields = expect_operand(inst, 1)?;
    let fields_type = ctx.value_php_type(fields)?.codegen_repr();
    if !matches!(&fields_type, PhpType::Array(elem) if **elem == PhpType::Never) {
        require_string_array(fields_type, "fputcsv fields")?;
    }
    emit_csv_controls(ctx, inst, 2, SELECTOR_FPUTCSV, "fputcsv control")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    load_string_or_default(ctx, inst, 5, b"\n", "fputcsv eol")?;
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    ctx.load_value_to_result(fields)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    let stream = expect_operand(inst, 0)?;
    load_stream_fd_to_result(ctx, stream, "fputcsv")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x1");
            abi::emit_pop_reg_pair(ctx.emitter, "x3", "x4");
            abi::emit_pop_reg(ctx.emitter, "x2");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the stream fd to the fputcsv runtime helper
            abi::emit_pop_reg(ctx.emitter, "rsi");
            abi::emit_pop_reg_pair(ctx.emitter, "rcx", "r8");
            abi::emit_pop_reg(ctx.emitter, "rdx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_fputcsv");
    store_if_result(ctx, inst)
}
