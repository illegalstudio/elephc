//! Purpose:
//! Lowers `highlight_string()`, `highlight_file()`, `show_source()` and
//! `php_strip_whitespace()` onto `__rt_highlight`, and the internal `highlight.*` directive
//! accessors onto `__rt_ini_highlight_get` / `_set`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions::group_11`.
//!
//! Key details:
//! - Every call site publishes the tokenizer bridge's scan and release exports into the
//!   runtime's slots, so a program that never highlights links no tokenizer.
//! - The checked result type picks the mode, as `print_r()`'s does: `Bool` echoes, `Str` returns
//!   the text (`highlight_string($s, true)`, `php_strip_whitespace()`), and `Mixed` boxes the
//!   answer, `string|false` for a literal `true` given to a file builtin and `string|bool` for a
//!   flag known only at run time; a boxed call reads its `$return` at run time either way.
//! - A file builtin hands the runtime a `[pointer, length]` record of its name in the argument
//!   area, which stays live across the call because the open's diagnostics name the file. The
//!   name holds no NUL byte: the path argument's NUL guard refused it before the call.

use crate::codegen::context::FunctionContext;
use crate::codegen::platform::Arch;
use crate::codegen::{abi, CodegenIrError, Result};
use crate::codegen_support::runtime::{FLAG_BOX, FLAG_RETURN, KIND_FILE, KIND_SHOW, KIND_SOURCE, KIND_STRIP};
use crate::ir::Instruction;
use crate::types::PhpType;

use super::{ensure_arg_count, expect_operand, store_if_result};

/// The argument area: the name or source pair, then the flags word.
const ARG_TEXT: usize = 0;
const ARG_TEXT_LEN: usize = 8;
const ARG_FLAGS: usize = 16;
const ARG_AREA: usize = 32;

/// Lowers one of the four builtins; `kind` is the runtime's `KIND_*` for it.
pub(crate) fn lower_highlight(ctx: &mut FunctionContext<'_>, inst: &Instruction, kind: i64) -> Result<()> {
    let name = match kind {
        KIND_SOURCE => "highlight_string",
        KIND_FILE => "highlight_file",
        KIND_SHOW => "show_source",
        _ => "php_strip_whitespace",
    };
    let most = if kind == KIND_STRIP { 1 } else { 2 };
    if inst.operands.is_empty() || inst.operands.len() > most {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 to {} args, got {}",
            name,
            most,
            inst.operands.len()
        )));
    }
    let subject = expect_operand(inst, 0)?;
    publish_scanner(ctx);
    if kind != KIND_SOURCE {
        // -- the decoders and the phar bridge the name can read through, include_path included --
        match super::parse_ini::literal_file_name(ctx, subject)? {
            Some(literal) => super::io::publish_stream_url_needs(
                ctx,
                crate::builtins::stream_urls::literal_include_url_needs(&literal),
            ),
            None => super::io::publish_dynamic_phar_function_pointers(ctx),
        }
    }
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_reserve_temporary_stack(ctx.emitter, ARG_AREA);
    // -- the mode: the checked result type, or the run-time $return flag --
    let runtime_flag = match inst.result_php_type.codegen_repr() {
        PhpType::Bool if kind != KIND_STRIP => {
            abi::emit_load_int_immediate(ctx.emitter, result, 0);
            None
        }
        PhpType::Str => {
            abi::emit_load_int_immediate(ctx.emitter, result, FLAG_RETURN);
            None
        }
        PhpType::Mixed if kind != KIND_STRIP => match inst.operands.get(1).copied() {
            Some(flag) => Some(flag),
            None => {
                abi::emit_load_int_immediate(ctx.emitter, result, FLAG_BOX);
                None
            }
        },
        other => {
            return Err(CodegenIrError::unsupported(format!("{name}() result of PHP type {other:?}")));
        }
    };
    if let Some(flag) = runtime_flag {
        let flag_ty = ctx.load_value_to_reg(flag, result)?;
        if !matches!(flag_ty.codegen_repr(), PhpType::Bool | PhpType::Int) {
            return Err(CodegenIrError::unsupported(format!("{name}() $return flag of PHP type {flag_ty:?}")));
        }
        emit_flags_from_bool(ctx, result);
    }
    abi::emit_store_to_sp(ctx.emitter, result, ARG_FLAGS);
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    super::strings::load_value_as_string_to_regs(ctx, subject, name, pointer, length)?;
    abi::emit_store_to_sp(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_store_to_sp(ctx.emitter, length, ARG_TEXT_LEN);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 0), kind);
    if kind == KIND_SOURCE {
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), ARG_TEXT);
        abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 2), ARG_TEXT_LEN);
    } else {
        // -- the name record is the argument area's [pointer, length] pair --
        abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 1), ARG_TEXT);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), 0);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 3), ARG_FLAGS);
    super::ini_config::load_startup_include_path(ctx, 4);
    abi::emit_call_label(ctx.emitter, crate::codegen_support::runtime::HIGHLIGHT);
    abi::emit_release_temporary_stack(ctx.emitter, ARG_AREA);
    store_if_result(ctx, inst)
}

/// Turns the boolean in `reg` into the flags word of a run-time `$return`: `FLAG_BOX`, plus
/// `FLAG_RETURN` when the flag is set.
fn emit_flags_from_bool(ctx: &mut FunctionContext<'_>, reg: &str) {
    assert_eq!((FLAG_RETURN, FLAG_BOX), (1, 2));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {reg}, #0"));                 // is $return set?
            ctx.emitter.instruction(&format!("cset {reg}, ne"));                // FLAG_RETURN when it is
            ctx.emitter.instruction(&format!("orr {reg}, {reg}, #2"));          // the answer is boxed either way
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("neg {reg}"));                     // carry set when $return is
            ctx.emitter.instruction(&format!("sbb {reg}, {reg}"));              // all ones when it is
            ctx.emitter.instruction(&format!("and {reg}, 1"));                  // FLAG_RETURN when it is
            ctx.emitter.instruction(&format!("or {reg}, 2"));                   // the answer is boxed either way
        }
    }
}

/// Publishes the tokenizer bridge's highlight scan and its release into the runtime's slots,
/// when the program links the bridge: a dynamic callable wrapper lowers the call whether or not
/// it does, and an eval host's scan comes from Magician instead.
fn publish_scanner(ctx: &mut FunctionContext<'_>) {
    use crate::codegen_support::runtime::{HIGHLIGHT_RELEASE_FN, HIGHLIGHT_SCAN_FN};
    if !crate::codegen::linked_stream_readers().tokenizer {
        return;
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_extern_symbol_address(ctx.emitter, "x9", "elephc_tokenizer_highlight_scan");
            abi::emit_symbol_address(ctx.emitter, "x10", HIGHLIGHT_SCAN_FN);
            ctx.emitter.instruction("str x9, [x10]");                           // publish the tokenizer's highlight scan
            abi::emit_extern_symbol_address(ctx.emitter, "x9", "elephc_tokenizer_highlight_release");
            abi::emit_symbol_address(ctx.emitter, "x10", HIGHLIGHT_RELEASE_FN);
            ctx.emitter.instruction("str x9, [x10]");                           // publish the scan's release
        }
        Arch::X86_64 => {
            abi::emit_extern_symbol_address(ctx.emitter, "r9", "elephc_tokenizer_highlight_scan");
            abi::emit_symbol_address(ctx.emitter, "r10", HIGHLIGHT_SCAN_FN);
            ctx.emitter.instruction("mov QWORD PTR [r10], r9");                 // publish the tokenizer's highlight scan
            abi::emit_extern_symbol_address(ctx.emitter, "r9", "elephc_tokenizer_highlight_release");
            abi::emit_symbol_address(ctx.emitter, "r10", HIGHLIGHT_RELEASE_FN);
            ctx.emitter.instruction("mov QWORD PTR [r10], r9");                 // publish the scan's release
        }
    }
}

/// Lowers the internal `__elephc_ini_highlight_get($directive)`: a copy of the live text.
pub(crate) fn lower_ini_highlight_get(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "__elephc_ini_highlight_get", 1)?;
    ctx.load_value_to_result(expect_operand(inst, 0)?)?;
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), result);
    abi::emit_call_label(ctx.emitter, "__rt_ini_highlight_get");
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_ini_highlight_set($directive, $value)`: stores the text and
/// answers the one it replaced.
pub(crate) fn lower_ini_highlight_set(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "__elephc_ini_highlight_set";
    ensure_arg_count(inst, name, 2)?;
    ctx.load_value_to_result(expect_operand(inst, 0)?)?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    let target = ctx.emitter.target;
    let (pointer, length) = (abi::int_arg_reg_name(target, 1), abi::int_arg_reg_name(target, 2));
    super::strings::load_value_as_string_to_regs(ctx, expect_operand(inst, 1)?, name, pointer, length)?;
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 0));
    abi::emit_call_label(ctx.emitter, "__rt_ini_highlight_set");
    store_if_result(ctx, inst)
}
