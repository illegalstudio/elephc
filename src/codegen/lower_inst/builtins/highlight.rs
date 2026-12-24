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
//! - The arguments bind by php's parameter rules, left to right and by the caller's
//!   `strict_types`, as `parse_ini_string()`'s do: `$string` / `$filename` as a `string` (a
//!   `Stringable` object converts, an array or another object throws `TypeError`), then a
//!   run-time `$return` as a `bool` (coercive mode converts a scalar and deprecates `null`).
//!   A callable wrapper passes both as `mixed` so the invoker casts nothing first.
//! - A file builtin refuses a name with a NUL byte as soon as it binds (php's `Z_PARAM_PATH`),
//!   then hands the runtime a `[pointer, length]` record of it in the argument area, which stays
//!   live across the call because the open's diagnostics name the file.
//! - A `Stringable` argument's text is a fresh heap string: a cleanup record releases it if
//!   `$return` or the call throws, and the lowering frees it after the call.

use crate::codegen::context::FunctionContext;
use crate::codegen::emit::Emitter;
use crate::codegen::platform::Arch;
use crate::codegen::{abi, CodegenIrError, Result};
use crate::codegen_support::runtime::{FLAG_BOX, FLAG_RETURN, KIND_FILE, KIND_SHOW, KIND_SOURCE, KIND_STRIP};
use crate::codegen::lower_inst::scalar_param_guard::{
    emit_builtin_bool_argument, emit_builtin_string_argument, BuiltinScalarParam,
};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget, ValueId};
use crate::types::PhpType;

use super::{ensure_arg_count, expect_operand, store_if_result};

// The temporary stack area the arguments bind into, in bytes from its base.
const ARG_TEXT: usize = 0;
const ARG_TEXT_LEN: usize = 8;
const ARG_FLAGS: usize = 16;
/// An owned `Stringable` text, or 0.
const ARG_OWNER: usize = 24;
/// The cleanup record that releases that text if `$return` or the call throws.
const ARG_RECORD: usize = 32;
const ARG_AREA: usize = ARG_RECORD + crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE;

/// Where the call's mode comes from.
enum Mode {
    /// The checked result type fixes it: the flags word itself.
    Fixed(i64),
    /// The `$return` operand, read at run time.
    Runtime(ValueId),
}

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
    // -- the mode: the checked result type, or the run-time $return flag --
    let mode = match inst.result_php_type.codegen_repr() {
        PhpType::Bool if kind != KIND_STRIP => Mode::Fixed(0),
        PhpType::Str => Mode::Fixed(FLAG_RETURN),
        PhpType::Mixed if kind != KIND_STRIP => match inst.operands.get(1).copied() {
            Some(flag) => Mode::Runtime(flag),
            None => Mode::Fixed(FLAG_BOX),
        },
        other => {
            return Err(CodegenIrError::unsupported(format!("{name}() result of PHP type {other:?}")));
        }
    };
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
    // A direct call carries its file's `strict_types`; a callable wrapper reads its caller's.
    let strict = matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    );
    assert!(ARG_AREA % 16 == 0 && ARG_OWNER + 8 <= ARG_RECORD);
    abi::emit_reserve_temporary_stack(ctx.emitter, ARG_AREA);
    // -- the arguments bind left to right, so the first one php refuses is the one named --
    let first = if kind == KIND_SOURCE { "string" } else { "filename" };
    let param = BuiltinScalarParam { function: name, position: 1, name: first, strict };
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
    if kind != KIND_SOURCE {
        // -- php's Z_PARAM_PATH refuses a NUL byte before `$return` binds --
        abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, ARG_TEXT);
        abi::emit_load_temporary_stack_slot(ctx.emitter, length, ARG_TEXT_LEN);
        let scan = ctx.next_label("highlight_name_nul_scan");
        let nul = ctx.next_label("highlight_name_nul");
        let clean = ctx.next_label("highlight_name_no_nul");
        crate::codegen::lower_inst::str_nul_guard::emit_nul_scan(ctx, &scan, &nul, &clean);
        ctx.emitter.label(&nul);
        let message = format!("{name}(): Argument #1 ($filename) must not contain any null bytes");
        super::super::exceptions::emit_value_error(ctx, &message);
        ctx.emitter.label(&clean);
    }
    match mode {
        Mode::Fixed(flags) => abi::emit_load_int_immediate(ctx.emitter, result, flags),
        Mode::Runtime(flag) => {
            let param = BuiltinScalarParam { function: name, position: 2, name: "return", strict };
            emit_builtin_bool_argument(ctx, flag, &param)?;
            emit_flags_from_bool(ctx, result);
        }
    }
    abi::emit_store_to_sp(ctx.emitter, result, ARG_FLAGS);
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
    // -- the text was only lent: drop the record, then an owned text, keeping the answer --
    abi::emit_store_to_sp(ctx.emitter, result, ARG_FLAGS);
    abi::emit_store_to_sp(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_store_to_sp(ctx.emitter, length, ARG_TEXT_LEN);
    abi::emit_unguard_owned_at_stack(ctx.emitter, ARG_RECORD);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_OWNER);
    elephc_memoir::buffers::owned_bytes::emit_release_safe_result(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, ARG_TEXT);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, ARG_TEXT_LEN);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ARG_FLAGS);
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
    if !crate::codegen::linked_stream_readers().tokenizer {
        return;
    }
    emit_scanner_publication(ctx.emitter);
}

/// Stores the addresses of the tokenizer bridge's `elephc_tokenizer_highlight_scan` and
/// `elephc_tokenizer_highlight_release` exports into the runtime's two slots. The exports are
/// named by their platform C symbols (`_`-prefixed on Apple targets), as the bridge archive
/// defines them.
fn emit_scanner_publication(emitter: &mut Emitter) {
    use crate::codegen_support::runtime::{HIGHLIGHT_RELEASE_FN, HIGHLIGHT_SCAN_FN};
    let scan = emitter.target.extern_symbol("elephc_tokenizer_highlight_scan");
    let release = emitter.target.extern_symbol("elephc_tokenizer_highlight_release");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_extern_symbol_address(emitter, "x9", &scan);
            abi::emit_symbol_address(emitter, "x10", HIGHLIGHT_SCAN_FN);
            emitter.instruction("str x9, [x10]");                               // publish the tokenizer's highlight scan
            abi::emit_extern_symbol_address(emitter, "x9", &release);
            abi::emit_symbol_address(emitter, "x10", HIGHLIGHT_RELEASE_FN);
            emitter.instruction("str x9, [x10]");                               // publish the scan's release
        }
        Arch::X86_64 => {
            abi::emit_extern_symbol_address(emitter, "r9", &scan);
            abi::emit_symbol_address(emitter, "r10", HIGHLIGHT_SCAN_FN);
            emitter.instruction("mov QWORD PTR [r10], r9");                     // publish the tokenizer's highlight scan
            abi::emit_extern_symbol_address(emitter, "r9", &release);
            abi::emit_symbol_address(emitter, "r10", HIGHLIGHT_RELEASE_FN);
            emitter.instruction("mov QWORD PTR [r10], r9");                     // publish the scan's release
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The publication names the tokenizer bridge's exports by their platform C symbols on every
    /// target: unprefixed names left every macOS program that lowers a highlight call through a
    /// callable wrapper with undefined `elephc_tokenizer_highlight_*` references at link time.
    #[test]
    fn scanner_publication_uses_platform_c_symbols() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = crate::codegen_support::platform::Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_scanner_publication(&mut emitter);
            let output = emitter.output();
            for export in ["elephc_tokenizer_highlight_scan", "elephc_tokenizer_highlight_release"] {
                let symbol = target.extern_symbol(export);
                let references = output
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .filter(|word| word.ends_with(export))
                    .collect::<Vec<_>>();
                assert!(!references.is_empty(), "{name}: {export} is not published");
                assert!(references.iter().all(|word| *word == symbol), "{name}: {references:?} is not {symbol}");
            }
        }
    }
}
