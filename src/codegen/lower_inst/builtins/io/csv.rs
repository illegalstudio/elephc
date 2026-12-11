//! Purpose:
//! Lowers the CSV builtins `str_getcsv()`, `fgetcsv()`, and `fputcsv()` onto the shared
//! CSV runtime family (`__rt_csv_controls`, `__rt_csv_parse`, `__rt_fgetcsv`, `__rt_fputcsv`).
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions` for `RuntimeFnId::{StrGetcsv, Fgetcsv, Fputcsv}`.
//!
//! Key details:
//! - Omitted trailing operands take PHP 8.5's defaults (`","`, `"\""`, `"\\"`, `"\n"`).
//! - `__rt_csv_controls` validates and packs the three control strings and returns a negative
//!   code for the first invalid one. The `ValueError` is raised here, at the call site, so it
//!   carries the caller's file and line like every other builtin argument error.
//! - php-src's order is kept: control `ValueError`s, then the `$escape` deprecation (an
//!   omitted `$escape` operand), then `fgetcsv()`'s `$length` range check, all before any
//!   stream byte is read or written.

use super::*;
use super::super::strings::load_as_int;
use crate::codegen::lower_inst::exceptions::{emit_value_error_unless, ValueGuard};
use crate::codegen::lower_inst::runtime_class_messages::emit_static_diagnostic;

/// PHP 8.5 defaults for the separator, enclosure, and escape controls, in operand order.
const CONTROL_DEFAULTS: [&[u8]; 3] = [b",", b"\"", b"\\"];

/// One CSV builtin's diagnostic identity: its name, and the operand index of `$separator`
/// (its PHP argument number minus one); `$enclosure` and `$escape` follow it.
#[derive(Clone, Copy)]
struct CsvBuiltin {
    name: &'static str,
    first_control: usize,
}

/// `str_getcsv(string, separator, enclosure, escape)`.
const STR_GETCSV: CsvBuiltin = CsvBuiltin { name: "str_getcsv", first_control: 1 };
/// `fgetcsv(stream, length, separator, enclosure, escape)`.
const FGETCSV: CsvBuiltin = CsvBuiltin { name: "fgetcsv", first_control: 2 };
/// `fputcsv(stream, fields, separator, enclosure, escape, eol)`.
const FPUTCSV: CsvBuiltin = CsvBuiltin { name: "fputcsv", first_control: 2 };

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

/// Validates and packs the separator/enclosure/escape operands, leaving the packed control
/// word in the integer result register.
///
/// An invalid control throws php-src's `ValueError` from this call site. A valid set is
/// followed by the `$escape` deprecation when the call omitted that operand.
fn emit_csv_controls(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    builtin: CsvBuiltin,
) -> Result<()> {
    let first = builtin.first_control;
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    for (offset, default) in CONTROL_DEFAULTS.iter().enumerate() {
        load_string_or_default(ctx, inst, first + offset, default, builtin.name)?;
        abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg_pair(ctx.emitter, "x5", "x6");
            abi::emit_pop_reg_pair(ctx.emitter, "x3", "x4");
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        }
        Arch::X86_64 => {
            abi::emit_pop_reg_pair(ctx.emitter, "r9", "r10");
            abi::emit_pop_reg_pair(ctx.emitter, "rcx", "r8");
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_csv_controls");
    let result = abi::int_result_reg(ctx.emitter);
    let message = |position: usize, control: &str, requirement: &str| {
        format!(
            "{}(): Argument #{} (${}) must be {}",
            builtin.name,
            first + position + 1,
            control,
            requirement
        )
    };
    emit_value_error_unless(
        ctx,
        ValueGuard::NotEqualToImmediate(result, -1),
        &message(0, "separator", "a single character"),
    );
    emit_value_error_unless(
        ctx,
        ValueGuard::NotEqualToImmediate(result, -2),
        &message(1, "enclosure", "a single character"),
    );
    emit_value_error_unless(
        ctx,
        ValueGuard::SignedAtLeast(result, 0),
        &message(2, "escape", "empty or a single character"),
    );
    if inst.operands.len() <= first + 2 {
        abi::emit_push_reg(ctx.emitter, result);
        emit_static_diagnostic(
            ctx,
            &format!(
                "Deprecated: {}(): the $escape parameter must be provided as its default value will change\n",
                builtin.name
            ),
            true,
        );
        abi::emit_pop_reg(ctx.emitter, result);
    }
    Ok(())
}

/// Lowers `str_getcsv(string, separator?, enclosure?, escape?)` through the shared parser.
pub(crate) fn lower_str_getcsv(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "str_getcsv", 1, 4)?;
    emit_csv_controls(ctx, inst, STR_GETCSV)?;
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
    emit_csv_controls(ctx, inst, FGETCSV)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    match inst.operands.get(1).copied() {
        Some(length) => {
            load_as_int(ctx, length, "fgetcsv length")?;
            let result = abi::int_result_reg(ctx.emitter);
            let message = "fgetcsv(): Argument #2 ($length) must be between 0 and 9223372036854775806";
            emit_value_error_unless(ctx, ValueGuard::SignedAtLeast(result, 0), message);
            emit_value_error_unless(ctx, ValueGuard::SignedAtMost(result, i64::MAX - 1), message);
        }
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
    emit_csv_controls(ctx, inst, FPUTCSV)?;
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
    super::stream_file_ops::emit_write_failure_notice(ctx, "fputcsv");
    box_negative_int_or_false_result(ctx, "fputcsv");
    store_if_result(ctx, inst)
}
