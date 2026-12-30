//! Purpose:
//! Lowers PHP's ini configuration functions that run natively: `get_include_path()`,
//! `set_include_path()`, `get_cfg_var()`, `ini_parse_quantity()`, `php_ini_loaded_file()` and
//! `php_ini_scanned_files()`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions` for the matching `RuntimeFnId`s.
//!
//! Key details:
//! - The configuration is fixed at compile time: the startup `include_path` and the
//!   `get_cfg_var()` table come from `--ini` / `elephc.toml`, and are emitted into the
//!   program's data. A compiled program loads no php.ini, so the two file functions answer
//!   `false` as `php -n` does.
//! - The runtime helpers live in `crate::codegen_support::runtime::system::ini_config`.

use crate::codegen::context::FunctionContext;
use crate::codegen::{abi, Result};
use crate::codegen_support::data_section::DataWord;
use crate::ir::Instruction;
use crate::types::PhpType;

use super::strings::load_value_as_string_to_regs;
use super::{ensure_arg_count, expect_operand, store_if_result};

/// Loads the startup `include_path` literal into the argument registers `first` and
/// `first + 1`.
pub(super) fn load_startup_include_path(ctx: &mut FunctionContext<'_>, first: usize) {
    let startup = crate::codegen_support::startup_include_path();
    let (label, len) = ctx.data.add_string(startup.as_bytes());
    let pointer = abi::int_arg_reg_name(ctx.emitter.target, first);
    let length = abi::int_arg_reg_name(ctx.emitter.target, first + 1);
    abi::emit_symbol_address(ctx.emitter, pointer, &label);
    abi::emit_load_int_immediate(ctx.emitter, length, len as i64);
}

/// Lowers `get_include_path()`: the live directive, or its startup value.
pub(crate) fn lower_get_include_path(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "get_include_path", 0)?;
    load_startup_include_path(ctx, 0);
    abi::emit_call_label(ctx.emitter, "__rt_get_include_path");
    store_if_result(ctx, inst)
}

/// Lowers `set_include_path($include_path)`.
///
/// The helper answers the previous value, `false` for an empty path, or `0` for a path
/// holding a NUL byte, which php-src's `Z_PARAM_PATH_STR` refuses with a `ValueError`.
pub(crate) fn lower_set_include_path(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    emit_set_include_path_call(ctx, inst, "set_include_path", false)?;
    let done = ctx.next_label("set_include_path_done");
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &done);
    super::super::exceptions::emit_value_error(
        ctx,
        "set_include_path(): Argument #1 ($include_path) must not contain any null bytes",
    );
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_ini_set_include_path($value)` the injected `ini_set()`,
/// `ini_alter()` and `ini_restore()` call: `set_include_path()` without its NUL check.
pub(crate) fn lower_ini_set_include_path(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    emit_set_include_path_call(ctx, inst, "__elephc_ini_set_include_path", true)?;
    store_if_result(ctx, inst)
}

/// Calls `__rt_set_include_path` with the one operand of `inst`, the startup value and
/// whether a NUL byte is accepted.
fn emit_set_include_path_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    allow_nul: bool,
) -> Result<()> {
    ensure_arg_count(inst, name, 1)?;
    let pointer = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let length = abi::int_arg_reg_name(ctx.emitter.target, 1);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    load_startup_include_path(ctx, 2);
    let flag = abi::int_arg_reg_name(ctx.emitter.target, 4);
    abi::emit_load_int_immediate(ctx.emitter, flag, i64::from(allow_nul));
    abi::emit_call_label(ctx.emitter, "__rt_set_include_path");
    Ok(())
}

/// The entries the PHP CLI puts in its configuration hash before any `-d`: php_cli.c's
/// `INI_DEFAULT("display_errors", "1")` and the `HARDCODED_INI` lines it parses (8.5.10
/// answers `get_cfg_var('register_argc_argv')` with `false` despite the line).
const CLI_CONFIGURATION: [(&str, &str); 6] = [
    ("display_errors", "1"),
    ("html_errors", "0"),
    ("implicit_flush", "1"),
    ("output_buffering", "0"),
    ("max_execution_time", "0"),
    ("max_input_time", "-1"),
];

/// Emits the program's configuration table and returns its label (`None` when empty) and
/// row count.
///
/// The table holds one `[name, name_len, value, value_len]` row per directive name the
/// compilation configured, with the last value winning as in php-src's configuration hash. A
/// program that is not a `--web` server starts from the CLI's own entries, which `--ini`
/// overrides. An array entry (`name[]=value`) has no row. `get_cfg_var()` and the `${name}`
/// of `parse_ini_string()` read it.
pub(super) fn configuration_table(ctx: &mut FunctionContext<'_>) -> (Option<String>, usize) {
    let mut rows: Vec<(String, String)> = Vec::new();
    if !ctx.module.web {
        rows.extend(CLI_CONFIGURATION.iter().map(|(name, value)| (name.to_string(), value.to_string())));
    }
    for (name, value) in crate::codegen_support::ini_overrides() {
        if name.contains('[') {
            continue;
        }
        match rows.iter_mut().find(|(existing, _)| *existing == name) {
            Some(row) => row.1 = value,
            None => rows.push((name, value)),
        }
    }
    let mut words = Vec::with_capacity(rows.len() * 4);
    for (name, value) in &rows {
        let (name_label, name_len) = ctx.data.add_string(name.as_bytes());
        let (value_label, value_len) = ctx.data.add_string(value.as_bytes());
        words.extend([
            DataWord::Symbol(name_label),
            DataWord::U64(name_len as u64),
            DataWord::Symbol(value_label),
            DataWord::U64(value_len as u64),
        ]);
    }
    if words.is_empty() {
        return (None, 0);
    }
    (Some(ctx.data.add_words(words)), rows.len())
}

/// Lowers `get_cfg_var($option)` onto a lookup in the program's configuration table
/// (`configuration_table`): an unknown name, or an array entry, reads as `false`.
pub(crate) fn lower_get_cfg_var(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "get_cfg_var", 1)?;
    let (label, count) = configuration_table(ctx);
    let pointer = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let length = abi::int_arg_reg_name(ctx.emitter.target, 1);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, "get_cfg_var", pointer, length)?;
    let table = abi::int_arg_reg_name(ctx.emitter.target, 2);
    match label {
        Some(label) => abi::emit_symbol_address(ctx.emitter, table, &label),
        None => abi::emit_load_int_immediate(ctx.emitter, table, 0),
    }
    let rows = abi::int_arg_reg_name(ctx.emitter.target, 3);
    abi::emit_load_int_immediate(ctx.emitter, rows, count as i64);
    abi::emit_call_label(ctx.emitter, "__rt_get_cfg_var");
    store_if_result(ctx, inst)
}

/// Lowers `ini_parse_quantity($shorthand)`; the helper raises php-src's warnings itself, at
/// the call site published here.
pub(crate) fn lower_ini_parse_quantity(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "ini_parse_quantity", 1)?;
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let pointer = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let length = abi::int_arg_reg_name(ctx.emitter.target, 1);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, "ini_parse_quantity", pointer, length)?;
    abi::emit_call_label(ctx.emitter, "__rt_ini_parse_quantity");
    store_if_result(ctx, inst)
}

/// Stores a boxed `false`, the answer of a function about php.ini files a compiled program
/// never loads.
fn lower_no_ini_file(ctx: &mut FunctionContext<'_>, inst: &Instruction, name: &str) -> Result<()> {
    ensure_arg_count(inst, name, 0)?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    store_if_result(ctx, inst)
}

/// Lowers `php_ini_loaded_file()`: `false`, since no php.ini is loaded.
pub(crate) fn lower_php_ini_loaded_file(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_no_ini_file(ctx, inst, "php_ini_loaded_file")
}

/// Lowers `php_ini_scanned_files()`: `false`, since no additional .ini directory is scanned.
pub(crate) fn lower_php_ini_scanned_files(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_no_ini_file(ctx, inst, "php_ini_scanned_files")
}
