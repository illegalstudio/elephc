//! Purpose:
//! Lowers `parse_ini_string()` onto `__rt_parse_ini_core` and `parse_ini_file()` onto
//! `__rt_parse_ini_file`, with the lookup tables their constants and `${name}` references read.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions::group_11`.
//!
//! Key details:
//! - php-src's ini parser reads the constants the engine knows (`zend_get_constant()`) and the
//!   configuration hash (`zend_get_configuration_directive()`). A compiled program knows both at
//!   compile time, so the lowering emits them as tables (`ENV_*` in
//!   `crate::codegen_support::runtime::system::ini_parse`): every global constant whose name the
//!   ini scanner can spell, and the `get_cfg_var()` table.
//! - A constant row holds the string form php-src's `convert_to_string()` gives: integers,
//!   booleans and `null` are converted here, a float keeps its bits for the runtime's
//!   precision-14 formatter, an array reads `Array` after a warning, and `PHP_BINARY` is read
//!   at run time. A constant whose value cannot be resolved at compile time has no row, so its
//!   name stays as text.
//! - The diagnostic site is published before the operands are loaded, as for the other
//!   helpers that warn, because publishing it clobbers the integer result register; once more
//!   after `$ini_string` binds, since a `Stringable` argument's `__toString()` moves it.
//! - The three arguments bind by PHP's parameter rules, left to right and by the caller's
//!   `strict_types`, so the first one PHP refuses is the one the `TypeError` names: a value only
//!   known at run time to be an array, an object or (strictly) the wrong scalar throws instead of
//!   being cast. A `Stringable` object's text is a fresh heap string, guarded while the flags
//!   bind and handed over to the core (bit 1 of its flags word), which frees it once copied.
//! - `parse_ini_file()` binds the same way, then refuses a name with a NUL byte as soon as it is
//!   bound (php's `Z_PARAM_PATH`, before the later arguments) and an empty one after all three
//!   (php's own check). Its name stays the caller's while the file is read and parsed: the
//!   runtime names it in its warnings and syntax errors through a `[pointer, length]` record in
//!   the argument area, so the area and the cleanup record that releases an owned name stay
//!   live across the call, and the name is freed after it.

use crate::codegen::context::FunctionContext;
use crate::codegen::{abi, CodegenIrError, Result};
use crate::codegen::const_default_values::{
    resolve_const_default, resolved_literal_default, ConstDefaultContext,
};
use crate::codegen_support::data_section::DataWord;
use crate::codegen_support::runtime::ini_parse_env::{K_ARRAY, K_BINARY, K_FLOAT, K_STRING};
use crate::codegen::lower_inst::scalar_param_guard::{
    emit_builtin_bool_argument, emit_builtin_int_argument, emit_builtin_string_argument,
    BuiltinScalarParam,
};
use crate::ir::{Immediate, Instruction, Op, RuntimeCallTarget, ValueDef, ValueId};
use crate::parser::ast::{Expr, ExprKind};

use super::{expect_operand, store_if_result};

/// What a constant reads as inside an ini value.
enum IniConstant {
    /// The bytes of its string form.
    Text(Vec<u8>),
    /// A float, formatted at run time.
    Float(f64),
    /// An array: `Array`, after the "Array to string conversion" warning.
    Array,
    /// `PHP_BINARY`, read at run time.
    Binary,
}

/// The longest chain of constants naming constants the table follows.
const MAX_ALIAS_DEPTH: usize = 16;

// The temporary stack area the arguments bind into, in bytes from its base.
const ARG_TEXT: usize = 0;
const ARG_TEXT_LEN: usize = 8;
const ARG_SECTIONS: usize = 16;
const ARG_MODE: usize = 24;
/// An owned `Stringable` text, or 0.
const ARG_OWNER: usize = 32;
/// The cleanup record that releases that text if a later argument throws.
const ARG_RECORD: usize = 48;
const ARG_AREA: usize = ARG_RECORD + crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE;

/// Lowers `parse_ini_string($ini_string[, $process_sections[, $scanner_mode]])`.
pub(crate) fn lower_parse_ini_string(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "parse_ini_string";
    if inst.operands.is_empty() || inst.operands.len() > 3 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 to 3 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let env = environment_record(ctx);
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
    let param = BuiltinScalarParam { function: name, position: 1, name: "ini_string", strict };
    emit_builtin_string_argument(ctx, inst, expect_operand(inst, 0)?, &param, ARG_OWNER)?;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_store_to_sp(ctx.emitter, length, ARG_TEXT_LEN);
    // -- `__toString()` ran user code: later diagnostics name this call's line again --
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    // -- a later argument can throw: the record releases an owned text then --
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    for word in (0..crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE).step_by(8) {
        abi::emit_store_to_sp(ctx.emitter, result, ARG_RECORD + word);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    abi::emit_guard_owned_at_stack(ctx.emitter, result, "__rt_exception_release_owned", ARG_RECORD);
    match inst.operands.get(1).copied() {
        Some(sections) => {
            let param = BuiltinScalarParam { function: name, position: 2, name: "process_sections", strict };
            emit_builtin_bool_argument(ctx, sections, &param)?;
        }
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_store_to_sp(ctx.emitter, result, ARG_SECTIONS);
    match inst.operands.get(2).copied() {
        Some(mode) => {
            let param = BuiltinScalarParam { function: name, position: 3, name: "scanner_mode", strict };
            emit_builtin_int_argument(ctx, mode, &param)?;
        }
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_store_to_sp(ctx.emitter, result, ARG_MODE);
    abi::emit_unguard_owned_at_stack(ctx.emitter, ARG_RECORD);
    // -- the core takes an owned text over: bit 1 of its flags word --
    let flags = abi::int_arg_reg_name(target, 3);
    let owned = abi::int_arg_reg_name(target, 2);
    abi::emit_load_temporary_stack_slot(ctx.emitter, owned, ARG_OWNER);
    match target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {owned}, #0"));               // is the text an owned conversion?
            ctx.emitter.instruction(&format!("cset {owned}, ne"));              // 1 when the core must free it
            ctx.emitter.instruction(&format!("lsl {owned}, {owned}, #1"));      // move the flag to bit 1
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction(&format!("neg {owned}"));                   // carry set when the text is an owned conversion
            ctx.emitter.instruction(&format!("sbb {owned}, {owned}"));          // all ones when the core must free it
            ctx.emitter.instruction(&format!("and {owned}, 2"));                // keep bit 1 only
        }
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, flags, ARG_SECTIONS);
    match target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(&format!("orr {flags}, {flags}, {owned}")); // combine the sections bit and the hand-over bit
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction(&format!("or {flags}, {owned}"));           // combine the sections bit and the hand-over bit
        }
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 2), ARG_MODE);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 0), ARG_TEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), ARG_TEXT_LEN);
    abi::emit_release_temporary_stack(ctx.emitter, ARG_AREA);
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 4), &env);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 5), 0);
    abi::emit_call_label(ctx.emitter, crate::codegen_support::runtime::PARSE_INI_CORE);
    store_if_result(ctx, inst)
}

/// php-src's `ValueError` texts for `parse_ini_file()`'s `$filename`.
const FILE_NAME_NUL: &str = "parse_ini_file(): Argument #1 ($filename) must not contain any null bytes";
const FILE_NAME_EMPTY: &str = "parse_ini_file(): Argument #1 ($filename) must not be empty";

/// Lowers `parse_ini_file($filename[, $process_sections[, $scanner_mode]])`.
pub(crate) fn lower_parse_ini_file(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "parse_ini_file";
    if inst.operands.is_empty() || inst.operands.len() > 3 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 to 3 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let env = environment_record(ctx);
    // -- the decoders and the phar bridge the name can read through, include_path included --
    match literal_file_name(ctx, expect_operand(inst, 0)?)? {
        Some(literal) => super::io::publish_stream_url_needs(
            ctx,
            crate::builtins::stream_urls::literal_include_url_needs(&literal),
        ),
        None => super::io::publish_dynamic_phar_function_pointers(ctx),
    }
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let strict = matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    );
    abi::emit_reserve_temporary_stack(ctx.emitter, ARG_AREA);
    let param = BuiltinScalarParam { function: name, position: 1, name: "filename", strict };
    emit_builtin_string_argument(ctx, inst, expect_operand(inst, 0)?, &param, ARG_OWNER)?;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_store_to_sp(ctx.emitter, length, ARG_TEXT_LEN);
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    // -- from here on the record releases an owned name if anything throws --
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    for word in (0..crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE).step_by(8) {
        abi::emit_store_to_sp(ctx.emitter, result, ARG_RECORD + word);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    abi::emit_guard_owned_at_stack(ctx.emitter, result, "__rt_exception_release_owned", ARG_RECORD);
    // -- php's Z_PARAM_PATH refuses a NUL byte before the later arguments bind --
    abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, ARG_TEXT_LEN);
    let scan = ctx.next_label("parse_ini_file_nul_scan");
    let nul = ctx.next_label("parse_ini_file_nul");
    let clean = ctx.next_label("parse_ini_file_no_nul");
    crate::codegen::lower_inst::str_nul_guard::emit_nul_scan(ctx, &scan, &nul, &clean);
    ctx.emitter.label(&nul);
    super::super::exceptions::emit_value_error(ctx, FILE_NAME_NUL);
    ctx.emitter.label(&clean);
    match inst.operands.get(1).copied() {
        Some(sections) => {
            let param = BuiltinScalarParam { function: name, position: 2, name: "process_sections", strict };
            emit_builtin_bool_argument(ctx, sections, &param)?;
        }
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_store_to_sp(ctx.emitter, result, ARG_SECTIONS);
    match inst.operands.get(2).copied() {
        Some(mode) => {
            let param = BuiltinScalarParam { function: name, position: 3, name: "scanner_mode", strict };
            emit_builtin_int_argument(ctx, mode, &param)?;
        }
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_store_to_sp(ctx.emitter, result, ARG_MODE);
    // -- php's own check, once every argument bound --
    let named = ctx.next_label("parse_ini_file_named");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_TEXT_LEN);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &named);
    super::super::exceptions::emit_value_error(ctx, FILE_NAME_EMPTY);
    ctx.emitter.label(&named);
    // -- the name record is the argument area's [pointer, length] pair --
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 0), ARG_TEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), ARG_MODE);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 2), ARG_SECTIONS);
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 3), &env);
    super::ini_config::load_startup_include_path(ctx, 4);
    abi::emit_call_label(ctx.emitter, crate::codegen_support::runtime::PARSE_INI_FILE);
    // -- the name was only lent: drop the record, then an owned name --
    abi::emit_store_to_sp(ctx.emitter, result, ARG_SECTIONS);
    abi::emit_unguard_owned_at_stack(ctx.emitter, ARG_RECORD);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_SECTIONS);
    abi::emit_release_temporary_stack(ctx.emitter, ARG_AREA);
    store_if_result(ctx, inst)
}

/// Emits the lookup tables of a parse and returns the label of the record naming them:
/// `[constants, constant_count, configuration, configuration_count]`.
fn environment_record(ctx: &mut FunctionContext<'_>) -> String {
    let constants = constant_rows(ctx);
    let mut words = Vec::with_capacity(constants.len() * 5);
    for (name, value) in &constants {
        let (name_label, name_len) = ctx.data.add_string(name.as_bytes());
        words.push(DataWord::Symbol(name_label));
        words.push(DataWord::U64(name_len as u64));
        match value {
            IniConstant::Text(text) => {
                let (label, len) = ctx.data.add_string(text);
                words.push(DataWord::U64(K_STRING as u64));
                words.push(DataWord::Symbol(label));
                words.push(DataWord::U64(len as u64));
            }
            IniConstant::Float(value) => {
                words.push(DataWord::U64(K_FLOAT as u64));
                words.push(DataWord::U64(value.to_bits()));
                words.push(DataWord::U64(0));
            }
            IniConstant::Array => {
                words.extend([DataWord::U64(K_ARRAY as u64), DataWord::U64(0), DataWord::U64(0)]);
            }
            IniConstant::Binary => {
                words.extend([DataWord::U64(K_BINARY as u64), DataWord::U64(0), DataWord::U64(0)]);
            }
        }
    }
    let constant_table = if words.is_empty() {
        DataWord::U64(0)
    } else {
        DataWord::Symbol(ctx.data.add_words(words))
    };
    let (configuration, configuration_count) = super::ini_config::configuration_table(ctx);
    ctx.data.add_words(vec![
        constant_table,
        DataWord::U64(constants.len() as u64),
        configuration.map_or(DataWord::U64(0), DataWord::Symbol),
        DataWord::U64(configuration_count as u64),
    ])
}

/// Returns, sorted by name, the global constants the ini scanner can name (`[a-zA-Z_]` then
/// `[a-zA-Z0-9_]*`) whose value the compilation knows.
fn constant_rows(ctx: &FunctionContext<'_>) -> Vec<(String, IniConstant)> {
    let mut rows = ctx
        .module
        .global_constants
        .iter()
        .filter(|(name, _)| is_ini_constant_name(name))
        .filter_map(|(name, (value, _))| {
            let value = if name == "PHP_BINARY" {
                IniConstant::Binary
            } else {
                classify(ctx, value, 0)?
            };
            Some((name.clone(), value))
        })
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| left.0.cmp(&right.0));
    rows
}

/// Returns whether `name` is spelled like the ini scanner's `CONSTANT`.
fn is_ini_constant_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Returns what a constant's value reads as, or `None` when the compilation cannot tell.
fn classify(ctx: &FunctionContext<'_>, value: &ExprKind, depth: usize) -> Option<IniConstant> {
    if depth > MAX_ALIAS_DEPTH {
        return None;
    }
    match value {
        ExprKind::StringLiteral(text) => Some(IniConstant::Text(text.as_bytes().to_vec())),
        ExprKind::IntLiteral(number) => Some(IniConstant::Text(number.to_string().into_bytes())),
        ExprKind::BoolLiteral(true) => Some(IniConstant::Text(b"1".to_vec())),
        ExprKind::BoolLiteral(false) | ExprKind::Null => Some(IniConstant::Text(Vec::new())),
        ExprKind::FloatLiteral(number) => Some(IniConstant::Float(*number)),
        ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_) | ExprKind::ArrayLiteralMixed(_) => {
            Some(IniConstant::Array)
        }
        ExprKind::ConstRef(name) => {
            if elephc_builtin_contract::canonical_constant_name(name.as_str()) == "PHP_BINARY" {
                return Some(IniConstant::Binary);
            }
            let (value, _) = crate::ir::lookup_global_constant(&ctx.module.global_constants, name.as_str())?;
            classify(ctx, value, depth + 1)
        }
        other => {
            let context = ConstDefaultContext { module: ctx.module, current_class: None };
            let expression = Expr::new(other.clone(), crate::span::Span::synthetic());
            let resolved = resolved_literal_default(resolve_const_default(&expression, &context)?)?;
            if matches!(resolved, ExprKind::ConstRef(_)) {
                return None;
            }
            classify(ctx, &resolved, depth + 1)
        }
    }
}

/// Returns the name a `parse_ini_file()` call passes when it is a literal, looking through the
/// path argument's NUL guard and the acquire `PreserveValues` lowering adds, or `None` for a
/// name known only at run time.
pub(super) fn literal_file_name(ctx: &FunctionContext<'_>, value: ValueId) -> Result<Option<String>> {
    let mut value = crate::codegen::lower_inst::str_nul_guard::str_nul_guard_source(ctx, value);
    while let Some(ValueDef::Instruction { inst, .. }) = ctx.function.value(value).map(|value| &value.def) {
        match ctx.function.instruction(*inst) {
            Some(def) if matches!(def.op, Op::Acquire | Op::Move | Op::Borrow) => {
                let Some(source) = def.operands.first().copied() else { break };
                value = source;
            }
            _ => break,
        }
    }
    super::io::optional_const_string_operand(ctx, value)
}
