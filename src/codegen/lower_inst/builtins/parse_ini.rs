//! Purpose:
//! Lowers `parse_ini_string()` onto `__rt_parse_ini_core`, with the lookup tables its
//! constants and `${name}` references read.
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
//!   helpers that warn, because publishing it clobbers the integer result register.
//! - `$process_sections` and `$scanner_mode` bind by PHP's parameter rules, in argument order
//!   and by the caller's `strict_types`: a value only known at run time to be an array, an
//!   object or (strictly) the wrong scalar throws `TypeError` instead of being cast.

use crate::codegen::context::FunctionContext;
use crate::codegen::{abi, CodegenIrError, Result};
use crate::codegen::const_default_values::{
    resolve_const_default, resolved_literal_default, ConstDefaultContext,
};
use crate::codegen_support::data_section::DataWord;
use crate::codegen_support::runtime::ini_parse_env::{K_ARRAY, K_BINARY, K_FLOAT, K_STRING};
use crate::codegen::lower_inst::scalar_param_guard::{
    emit_builtin_bool_argument, emit_builtin_int_argument, BuiltinScalarParam,
};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget};
use crate::parser::ast::{Expr, ExprKind};

use super::strings::load_value_as_string_to_regs;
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
    match inst.operands.get(1).copied() {
        Some(sections) => {
            let param = BuiltinScalarParam { function: name, position: 2, name: "process_sections", strict };
            emit_builtin_bool_argument(ctx, sections, &param)?;
        }
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_push_reg(ctx.emitter, result);
    match inst.operands.get(2).copied() {
        Some(mode) => {
            let param = BuiltinScalarParam { function: name, position: 3, name: "scanner_mode", strict };
            emit_builtin_int_argument(ctx, mode, &param)?;
        }
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_push_reg(ctx.emitter, result);
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), pointer);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 1), length);
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 2));
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 3));
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 4), &env);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 5), 0);
    abi::emit_call_label(ctx.emitter, crate::codegen_support::runtime::PARSE_INI_CORE);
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
            let (value, _) = ctx.module.global_constants.get(name.as_str())?;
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
