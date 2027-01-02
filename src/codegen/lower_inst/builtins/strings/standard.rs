//! Purpose:
//! Lowers ext/standard string builtins whose work lives in one dedicated runtime helper:
//! `str_increment`, `str_decrement`, `str_shuffle`, `strnatcmp`, `strnatcasecmp`,
//! `levenshtein`, `convert_uudecode`, `htmlspecialchars_decode`, `version_compare` and
//! `similar_text`, `strtok`, `hebrev`, `metaphone`, `escapeshellarg`, `escapeshellcmd`.
//!
//! Called from:
//! - The string builtin lowering facade.
//!
//! Key details:
//! - Helpers that can fail return a status next to their result; the `ValueError`s are raised
//!   here, where a throw can leave a PHP frame.
//! - `str_shuffle()` publishes the random bridge entry at its call site, like `shuffle()`.
//! - `convert_uudecode()` raises its warning here too, after publishing the call site, so a
//!   user error handler never runs inside a runtime helper.

use super::*;
use crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL;

/// Lowers `str_increment()` (`decrement` false) and `str_decrement()` (`decrement` true).
///
/// The runtime helper leaves its status in `x0` / `rcx`: 0 success, 1 empty string, 2 a
/// non-alphanumeric byte, 3 out of decrement range. PHP quotes the offending string in the
/// last message, so that one is concatenated at run time and persisted before the throw.
pub(crate) fn lower_str_step(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    decrement: bool,
) -> Result<()> {
    let name = if decrement { "str_decrement" } else { "str_increment" };
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 arg, got {}",
            name,
            inst.operands.len()
        )));
    }
    let subject = expect_operand(inst, 0)?;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    load_value_as_string_to_regs(ctx, subject, name, pointer, length)?;
    abi::emit_call_label(ctx.emitter, &format!("__rt_{name}"));
    let done = ctx.next_label("str_step_done");
    let invalid = ctx.next_label("str_step_invalid");
    let range = ctx.next_label("str_step_range");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {}", done));              // status 0: the stepped string is valid
            ctx.emitter.instruction("cmp x0, #2");                              // classify the failure status
            ctx.emitter.instruction(&format!("b.eq {}", invalid));              // status 2: a non-alphanumeric byte
            if decrement {
                ctx.emitter.instruction(&format!("b.hi {}", range));            // status 3: out of decrement range
            }
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rcx, rcx");                           // status 0: the stepped string is valid
            ctx.emitter.instruction(&format!("jz {}", done));                   // skip every ValueError on success
            ctx.emitter.instruction("cmp rcx, 2");                              // classify the failure status
            ctx.emitter.instruction(&format!("je {}", invalid));                // status 2: a non-alphanumeric byte
            if decrement {
                ctx.emitter.instruction(&format!("ja {}", range));              // status 3: out of decrement range
            }
        }
    }
    super::super::exceptions::emit_value_error(
        ctx,
        &format!("{name}(): Argument #1 ($string) must not be empty"),
    );
    ctx.emitter.label(&invalid);
    super::super::exceptions::emit_value_error(
        ctx,
        &format!("{name}(): Argument #1 ($string) must be composed only of alphanumeric ASCII characters"),
    );
    if decrement {
        ctx.emitter.label(&range);
        emit_out_of_decrement_range(ctx, subject)?;
    }
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Throws `str_decrement(): Argument #1 ($string) "VALUE" is out of decrement range`.
///
/// The subject is materialized again: the helper call clobbered its registers, and the
/// operand is still live because the call instruction has not finished.
fn emit_out_of_decrement_range(ctx: &mut FunctionContext<'_>, subject: ValueId) -> Result<()> {
    let (prefix, prefix_len) = ctx
        .data
        .add_string(b"str_decrement(): Argument #1 ($string) \"");
    let (suffix, suffix_len) = ctx.data.add_string(b"\" is out of decrement range");
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    load_value_as_string_to_regs(ctx, subject, "str_decrement", pointer, length)?;
    let (right_pointer, right_length) = match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x3, x1");                              // the subject is the right operand of the first concat
            ctx.emitter.instruction("mov x4, x2");                              // pass its length with it
            ("x3", "x4")
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // the subject is the right operand of the first concat
            ctx.emitter.instruction("mov rsi, rdx");                            // pass its length with it
            ("rdi", "rsi")
        }
    };
    abi::emit_symbol_address(ctx.emitter, pointer, &prefix);
    abi::emit_load_int_immediate(ctx.emitter, length, prefix_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_concat");
    abi::emit_symbol_address(ctx.emitter, right_pointer, &suffix);
    abi::emit_load_int_immediate(ctx.emitter, right_length, suffix_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_concat");
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    super::super::exceptions::emit_value_error_from_string_result(ctx);
    Ok(())
}

/// Lowers `str_shuffle()` onto the seeded runtime Fisher-Yates walk.
///
/// The random bridge entry is published first, so `__rt_mt_uniform` can reach the global
/// Mt19937 state; publication uses only scratch registers.
pub(crate) fn lower_str_shuffle(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "str_shuffle expected 1 arg, got {}",
            inst.operands.len()
        )));
    }
    let subject = expect_operand(inst, 0)?;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    load_value_as_string_to_regs(ctx, subject, "str_shuffle", pointer, length)?;
    crate::codegen::random::publish_elephc_random_function_pointers(ctx.emitter);
    abi::emit_call_label(ctx.emitter, "__rt_str_shuffle");
    store_if_result(ctx, inst)
}

/// Lowers `strnatcmp()` (`fold` false) and `strnatcasecmp()` (`fold` true).
///
/// `__rt_strnatcmp` only guarantees the sign of its result, while PHP returns exactly -1, 0
/// or 1, so the result is normalized after the call.
pub(crate) fn lower_strnatcmp(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    fold: bool,
) -> Result<()> {
    let name = if fold { "strnatcasecmp" } else { "strnatcmp" };
    if inst.operands.len() != 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 2 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 1)?, name, pointer, length)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x3, x1");                              // pass the right operand pointer
            ctx.emitter.instruction("mov x4, x2");                              // pass the right operand length
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            abi::emit_load_int_immediate(ctx.emitter, "x0", i64::from(fold));
            abi::emit_call_label(ctx.emitter, "__rt_strnatcmp");
            ctx.emitter.instruction("cmp x0, #0");                              // classify the natural-order result
            ctx.emitter.instruction("cset x9, gt");                             // a positive result becomes 1
            ctx.emitter.instruction("csinv x0, x9, xzr, ge");                   // a negative result becomes -1
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rcx, rax");                            // pass the right operand pointer
            ctx.emitter.instruction("mov r8, rdx");                             // pass the right operand length
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
            abi::emit_load_int_immediate(ctx.emitter, "rdi", i64::from(fold));
            abi::emit_call_label(ctx.emitter, "__rt_strnatcmp");
            ctx.emitter.instruction("xor ecx, ecx");                            // clear the positive flag
            ctx.emitter.instruction("test rax, rax");                           // classify the natural-order result
            ctx.emitter.instruction("setg cl");                                 // a positive result sets the flag
            ctx.emitter.instruction("sar rax, 63");                             // a negative result becomes -1, anything else 0
            ctx.emitter.instruction("or rax, rcx");                             // merge the positive flag into the result
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `get_html_translation_table()`.
///
/// The helper raises PHP's warning for an unsupported charset itself, so the call site is
/// published first. An omitted `$encoding` is the empty name, which selects UTF-8. The
/// result is the helper's hash of strings, boxed when the call site reads a plain `array`.
pub(crate) fn lower_get_html_translation_table(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let name = "get_html_translation_table";
    if inst.operands.len() > 3 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected at most 3 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    for (operand, default) in [(0, 0), (1, 11)] {
        match inst.operands.get(operand).copied() {
            Some(value) => load_as_int(ctx, value, name)?,
            None => abi::emit_load_int_immediate(ctx.emitter, result, default),
        }
        abi::emit_push_reg_pair(ctx.emitter, result, result);
    }
    match inst.operands.get(2).copied() {
        Some(encoding) => load_value_as_string_to_regs(ctx, encoding, name, pointer, length)?,
        None => {
            abi::emit_load_int_immediate(ctx.emitter, pointer, 0);
            abi::emit_load_int_immediate(ctx.emitter, length, 0);
        }
    }
    // The length first: on x86_64 it sits in the register the pointer moves to.
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 3), length);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 2), pointer);
    let spare = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_pop_reg_pair(ctx.emitter, abi::int_arg_reg_name(target, 1), spare);
    abi::emit_pop_reg_pair(ctx.emitter, abi::int_arg_reg_name(target, 0), spare);
    abi::emit_call_label(ctx.emitter, "__rt_get_html_translation_table");
    if inst.result.is_some() && inst.result_php_type.codegen_repr() == PhpType::Mixed {
        crate::codegen::emit_box_current_owned_value_as_mixed(
            ctx.emitter,
            &PhpType::AssocArray { key: Box::new(PhpType::Str), value: Box::new(PhpType::Str) },
        );
    }
    store_if_result(ctx, inst)
}

/// Bytes of the status record `__rt_unpack` fills: the status and a message pointer/length.
const UNPACK_RECORD_BYTES: usize = 32;

/// Lowers `unpack()` and boxes its `array|false` result as `Mixed`.
///
/// `__rt_unpack` raises its own warnings, because the walk continues after most of them, so
/// the call site is published before the call. Its status record says whether the result
/// register holds the array, whether PHP returns `false`, or which `ValueError` to throw;
/// the helper cannot throw itself, and the record is released before either throw.
pub(crate) fn lower_unpack(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    use crate::codegen_support::runtime::{UNPACK_BAD_FORMAT, UNPACK_BAD_OFFSET, UNPACK_OK};
    let name = "unpack";
    if inst.operands.len() < 2 || inst.operands.len() > 3 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 2 or 3 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    if inst.result.is_some() && inst.result_php_type.codegen_repr() != PhpType::Mixed {
        return Err(CodegenIrError::invalid_module(format!(
            "{} result must be Mixed (array|false), got {:?}",
            name, inst.result_php_type
        )));
    }
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    abi::emit_reserve_temporary_stack(ctx.emitter, UNPACK_RECORD_BYTES);
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let result = abi::int_result_reg(ctx.emitter);
    let target = ctx.emitter.target;
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 1)?, name, pointer, length)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    match inst.operands.get(2).copied() {
        Some(offset) => load_as_int(ctx, offset, name)?,
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 4), result);
    abi::emit_pop_reg_pair(
        ctx.emitter,
        abi::int_arg_reg_name(target, 2),
        abi::int_arg_reg_name(target, 3),
    );
    abi::emit_pop_reg_pair(
        ctx.emitter,
        abi::int_arg_reg_name(target, 0),
        abi::int_arg_reg_name(target, 1),
    );
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 5), 0);
    abi::emit_call_label(ctx.emitter, "__rt_unpack");
    let unpacked = ctx.next_label("unpack_ok");
    let bad_offset = ctx.next_label("unpack_bad_offset");
    let bad_format = ctx.next_label("unpack_bad_format");
    let done = ctx.next_label("unpack_done");
    let status = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, status, 0);
    for (code, label) in [
        (UNPACK_OK, &unpacked),
        (UNPACK_BAD_OFFSET, &bad_offset),
        (UNPACK_BAD_FORMAT, &bad_format),
    ] {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {status}, #{code}"));     // which outcome did the helper report?
                ctx.emitter.instruction(&format!("b.eq {label}"));              // take its arm
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {status}, {code}"));      // which outcome did the helper report?
                ctx.emitter.instruction(&format!("je {label}"));                // take its arm
            }
        }
    }
    abi::emit_release_temporary_stack(ctx.emitter, UNPACK_RECORD_BYTES);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    emit_jump(ctx, &done);
    ctx.emitter.label(&bad_offset);
    abi::emit_release_temporary_stack(ctx.emitter, UNPACK_RECORD_BYTES);
    super::super::exceptions::emit_value_error(
        ctx,
        "unpack(): Argument #3 ($offset) must be contained in argument #2 ($data)",
    );
    ctx.emitter.label(&bad_format);
    abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, 8);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, 16);
    abi::emit_release_temporary_stack(ctx.emitter, UNPACK_RECORD_BYTES);
    super::super::exceptions::emit_value_error_from_string_result(ctx);
    ctx.emitter.label(&unpacked);
    abi::emit_release_temporary_stack(ctx.emitter, UNPACK_RECORD_BYTES);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers `strcoll()`: both strings reach `__rt_strcoll`, which returns libc's raw result.
pub(crate) fn lower_strcoll(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "strcoll";
    if inst.operands.len() != 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 2 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 1)?, name, pointer, length)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x3, x1");                              // pass the second string pointer
            ctx.emitter.instruction("mov x4, x2");                              // pass the second string length
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rcx, rdx");                            // pass the second string length
            ctx.emitter.instruction("mov rdx, rax");                            // pass the second string pointer
            abi::emit_pop_reg_pair(ctx.emitter, "rdi", "rsi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_strcoll");
    store_if_result(ctx, inst)
}

/// Lowers `escapeshellarg()` (`command` false) and `escapeshellcmd()` (`command` true).
///
/// The helper leaves an `EscapeStatus` in `x0` / `rcx`. A NUL byte is PHP's parameter
/// error. The two length errors quote `sysconf(_SC_ARG_MAX)`, which the helper cached in
/// `_rt_cmd_max_len` before failing, so their messages are concatenated at run time.
pub(crate) fn lower_escapeshell(ctx: &mut FunctionContext<'_>, inst: &Instruction, command: bool) -> Result<()> {
    let (name, parameter, subject) =
        if command { ("escapeshellcmd", "command", "command") } else { ("escapeshellarg", "arg", "argument") };
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 arg, got {}",
            name,
            inst.operands.len()
        )));
    }
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_call_label(ctx.emitter, &format!("__rt_{name}"));
    emit_escapeshell_errors(ctx, name, parameter, subject);
    store_if_result(ctx, inst)
}

/// Throws the `ValueError` of the `EscapeStatus` in `x0` / `rcx`; status 0 falls through with the
/// string result registers unchanged. `mail()` shares the length errors, which quote the command.
pub(crate) fn emit_escapeshell_errors(ctx: &mut FunctionContext<'_>, name: &str, parameter: &str, subject: &str) {
    use crate::codegen_support::runtime::EscapeStatus;
    let done = ctx.next_label("escapeshell_done");
    let nul = ctx.next_label("escapeshell_nul");
    let result_too_long = ctx.next_label("escapeshell_result_too_long");
    let (nul_status, result_status) = (EscapeStatus::NulByte as u8, EscapeStatus::ResultTooLong as u8);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {}", done));              // status 0: the escaped string is valid
            ctx.emitter.instruction(&format!("cmp x0, #{nul_status}"));         // classify the failure status
            ctx.emitter.instruction(&format!("b.eq {}", nul));                  // a NUL byte in the source
            ctx.emitter.instruction(&format!("cmp x0, #{result_status}"));      // an oversized result?
            ctx.emitter.instruction(&format!("b.eq {}", result_too_long));      // quote the limit for the result
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rcx, rcx");                           // status 0: the escaped string is valid
            ctx.emitter.instruction(&format!("jz {}", done));                   // skip every ValueError on success
            ctx.emitter.instruction(&format!("cmp rcx, {nul_status}"));         // classify the failure status
            ctx.emitter.instruction(&format!("je {}", nul));                    // a NUL byte in the source
            ctx.emitter.instruction(&format!("cmp rcx, {result_status}"));      // an oversized result?
            ctx.emitter.instruction(&format!("je {}", result_too_long));        // quote the limit for the result
        }
    }
    let capitalized = format!("{}{}", subject[..1].to_uppercase(), &subject[1..]);
    emit_cmd_max_len_value_error(ctx, &format!("{capitalized} exceeds the allowed length of "));
    ctx.emitter.label(&result_too_long);
    emit_cmd_max_len_value_error(ctx, &format!("Escaped {subject} exceeds the allowed length of "));
    ctx.emitter.label(&nul);
    super::super::exceptions::emit_value_error(
        ctx,
        &format!("{name}(): Argument #1 (${parameter}) must not contain any null bytes"),
    );
    ctx.emitter.label(&done);
}

/// Throws `ValueError("<prefix><cmd_max_len> bytes")`, php-src's wording for the escapers'
/// length limits, with the limit the escape helper cached in `_rt_cmd_max_len`.
fn emit_cmd_max_len_value_error(ctx: &mut FunctionContext<'_>, prefix: &str) {
    let (prefix_label, prefix_len) = ctx.data.add_string(prefix.as_bytes());
    let (suffix_label, suffix_len) = ctx.data.add_string(b" bytes");
    let limit = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, limit, crate::codegen_support::runtime::CMD_MAX_LEN_SYMBOL, 0);
    abi::emit_call_label(ctx.emitter, "__rt_itoa");
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let (right_pointer, right_length) = match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x3, x1");                              // the digits are the right operand of the first concat
            ctx.emitter.instruction("mov x4, x2");                              // pass their length with them
            ("x3", "x4")
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // the digits are the right operand of the first concat
            ctx.emitter.instruction("mov rsi, rdx");                            // pass their length with them
            ("rdi", "rsi")
        }
    };
    abi::emit_symbol_address(ctx.emitter, pointer, &prefix_label);
    abi::emit_load_int_immediate(ctx.emitter, length, prefix_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_concat");
    abi::emit_symbol_address(ctx.emitter, right_pointer, &suffix_label);
    abi::emit_load_int_immediate(ctx.emitter, right_length, suffix_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_concat");
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    super::super::exceptions::emit_value_error_from_string_result(ctx);
}

/// PHP's default `$flags` for the HTML entity functions: `ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401`.
const HTML_DECODE_DEFAULT_FLAGS: i64 = 3 | 8;

/// Lowers `htmlspecialchars_decode()`.
///
/// `$flags` (operand 1, PHP's default when omitted) reaches the helper in the third argument
/// register. It is loaded first and parked: materializing the subject can call helpers that
/// clobber the argument registers.
pub(crate) fn lower_htmlspecialchars_decode(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let name = "htmlspecialchars_decode";
    if inst.operands.is_empty() || inst.operands.len() > 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 or 2 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let int_result = abi::int_result_reg(ctx.emitter);
    if let Some(flags) = inst.operands.get(1).copied() {
        load_as_int(ctx, flags, name)?;
    } else {
        abi::emit_load_int_immediate(ctx.emitter, int_result, HTML_DECODE_DEFAULT_FLAGS);
    }
    abi::emit_push_reg(ctx.emitter, int_result);
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    let flags_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x3",
        Arch::X86_64 => "rdi",
    };
    abi::emit_pop_reg(ctx.emitter, flags_reg);
    abi::emit_call_label(ctx.emitter, "__rt_htmlspecialchars_decode");
    store_if_result(ctx, inst)
}

/// Lowers `levenshtein()`; each omitted cost is PHP's default of 1.
pub(crate) fn lower_levenshtein(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "levenshtein";
    if inst.operands.len() < 2 || inst.operands.len() > 5 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 2 to 5 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let int_result = abi::int_result_reg(ctx.emitter);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 1)?, name, pointer, length)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    for index in 2..5 {
        if let Some(cost) = inst.operands.get(index).copied() {
            load_as_int(ctx, cost, name)?;
        } else {
            abi::emit_load_int_immediate(ctx.emitter, int_result, 1);
        }
        if index < 4 {
            abi::emit_push_reg(ctx.emitter, int_result);
        }
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x7, x0");                              // pass the deletion cost
            abi::emit_pop_reg(ctx.emitter, "x6");
            abi::emit_pop_reg(ctx.emitter, "x5");
            abi::emit_pop_reg_pair(ctx.emitter, "x3", "x4");
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, rax");                            // pass the deletion cost
            abi::emit_pop_reg(ctx.emitter, "r9");
            abi::emit_pop_reg(ctx.emitter, "r8");
            abi::emit_pop_reg_pair(ctx.emitter, "rdx", "rcx");
            abi::emit_pop_reg_pair(ctx.emitter, "rdi", "rsi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_levenshtein");
    store_if_result(ctx, inst)
}

/// Lowers `convert_uudecode()` and boxes its `string|false` result as `Mixed`.
///
/// The helper reports invalid data through its status register (`x0` / `rcx`); PHP's warning
/// is raised here with the call site published, then `false` is boxed.
pub(crate) fn lower_convert_uudecode(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let name = "convert_uudecode";
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 arg, got {}",
            name,
            inst.operands.len()
        )));
    }
    if inst.result.is_some() && inst.result_php_type.codegen_repr() != PhpType::Mixed {
        return Err(CodegenIrError::invalid_module(format!(
            "{} result must be Mixed (string|false), got {:?}",
            name, inst.result_php_type
        )));
    }
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_call_label(ctx.emitter, "__rt_convert_uudecode");
    let invalid = ctx.next_label("uudecode_invalid");
    let done = ctx.next_label("uudecode_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbnz x0, {}", invalid));          // a non-zero status reports invalid data
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rcx, rcx");                           // a non-zero status reports invalid data
            ctx.emitter.instruction(&format!("jnz {}", invalid));               // warn and return false
        }
    }
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the invalid-data arm
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the invalid-data arm
        }
    }
    ctx.emitter.label(&invalid);
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let (message, message_len) = ctx.data.add_string(
        b"Warning: convert_uudecode(): Argument #1 ($data) is not a valid uuencoded string\n",
    );
    let (message_pointer, message_length) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    abi::emit_symbol_address(ctx.emitter, message_pointer, &message);
    abi::emit_load_int_immediate(ctx.emitter, message_length, message_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning");
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// How a `?string` operand whose null changes the call's meaning (`version_compare()`'s
/// `$operator`, `strtok()`'s `$token`) reaches the backend.
#[derive(Clone, Copy, PartialEq, Eq)]
enum VersionOperator {
    /// Omitted or statically null.
    Absent,
    /// Statically a non-null value.
    Present,
    /// An inline `int|null` tagged scalar whose null is only known at run time.
    TaggedScalar,
    /// A boxed `Mixed`/union value whose null is only known at run time.
    Boxed,
}

/// Lowers `version_compare()` and boxes its `int|bool` result as `Mixed`.
///
/// `__rt_version_compare` yields -1, 0 or 1. Without an operator that integer is the result.
/// With one, `__rt_version_compare_op` turns it into a boolean, or reports an unknown
/// operator, which is PHP's `ValueError`. A runtime-nullable operator is tested for null
/// first, because null means "no operator" and would otherwise be read as the empty string,
/// which is not a valid operator.
pub(crate) fn lower_version_compare(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let name = "version_compare";
    if inst.operands.len() < 2 || inst.operands.len() > 3 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 2 or 3 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    if inst.result.is_some() && inst.result_php_type.codegen_repr() != PhpType::Mixed {
        return Err(CodegenIrError::invalid_module(format!(
            "{} result must be Mixed (int|bool), got {:?}",
            name, inst.result_php_type
        )));
    }
    let operator = match inst.operands.get(2) {
        None => VersionOperator::Absent,
        Some(value) => match ctx.value_php_type(*value)?.codegen_repr() {
            PhpType::Void | PhpType::Never => VersionOperator::Absent,
            PhpType::TaggedScalar => VersionOperator::TaggedScalar,
            PhpType::Mixed | PhpType::Union(_) => VersionOperator::Boxed,
            _ => VersionOperator::Present,
        },
    };
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let int_result = abi::int_result_reg(ctx.emitter);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 1)?, name, pointer, length)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x3, x1");                              // pass the second version pointer
            ctx.emitter.instruction("mov x4, x2");                              // pass the second version length
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rcx, rdx");                            // pass the second version length
            ctx.emitter.instruction("mov rdx, rax");                            // pass the second version pointer
            abi::emit_pop_reg_pair(ctx.emitter, "rdi", "rsi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_version_compare");
    if operator == VersionOperator::Absent {
        crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
        return store_if_result(ctx, inst);
    }
    let operator_value = expect_operand(inst, 2)?;
    let no_operator = ctx.next_label("version_compare_no_operator");
    let invalid = ctx.next_label("version_compare_invalid_operator");
    let done = ctx.next_label("version_compare_done");
    abi::emit_push_reg(ctx.emitter, int_result);
    match operator {
        VersionOperator::Boxed => {
            crate::codegen::lower_inst::call_operands::load_value_to_first_int_arg(
                ctx,
                operator_value,
            )?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cmp x0, #{}", TAGGED_SCALAR_TAG_NULL)); // is the boxed operator null?
                    ctx.emitter.instruction(&format!("b.eq {}", no_operator));  // null means no operator
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!("cmp rax, {}", TAGGED_SCALAR_TAG_NULL)); // is the boxed operator null?
                    ctx.emitter.instruction(&format!("je {}", no_operator));    // null means no operator
                }
            }
        }
        VersionOperator::TaggedScalar => {
            ctx.load_value_to_result(operator_value)?;
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cmp x1, #{}", TAGGED_SCALAR_TAG_NULL)); // is the tagged operator null?
                    ctx.emitter.instruction(&format!("b.eq {}", no_operator));  // null means no operator
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!("cmp rdx, {}", TAGGED_SCALAR_TAG_NULL)); // is the tagged operator null?
                    ctx.emitter.instruction(&format!("je {}", no_operator));    // null means no operator
                }
            }
        }
        VersionOperator::Present | VersionOperator::Absent => {}
    }
    load_value_as_string_to_regs(ctx, operator_value, name, pointer, length)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_version_compare_op");
            ctx.emitter.instruction("cmp x0, #2");                              // did the operator match no spelling?
            ctx.emitter.instruction(&format!("b.eq {}", invalid));              // raise the ValueError
        }
        Arch::X86_64 => {
            abi::emit_pop_reg(ctx.emitter, "rdi");
            abi::emit_call_label(ctx.emitter, "__rt_version_compare_op");
            ctx.emitter.instruction("cmp rax, 2");                              // did the operator match no spelling?
            ctx.emitter.instruction(&format!("je {}", invalid));                // raise the ValueError
        }
    }
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    emit_jump(ctx, &done);
    if matches!(operator, VersionOperator::Boxed | VersionOperator::TaggedScalar) {
        ctx.emitter.label(&no_operator);
        abi::emit_pop_reg(ctx.emitter, int_result);
        crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
        emit_jump(ctx, &done);
    }
    ctx.emitter.label(&invalid);
    super::super::exceptions::emit_value_error(
        ctx,
        "version_compare(): Argument #3 ($operator) must be a valid comparison operator",
    );
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Emits an unconditional branch to `label` for the active architecture.
fn emit_jump(ctx: &mut FunctionContext<'_>, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("b {}", label));                   // continue at the shared exit
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("jmp {}", label));                 // continue at the shared exit
        }
    }
}

/// Lowers the two forms of the `similar_text` runtime function.
///
/// Two operands count the matching bytes with `__rt_similar_text`. Three operands, the third
/// being that count, produce the percentage PHP stores in `$percent`:
/// `count * 2.0 * 100.0 / (strlen($string1) + strlen($string2))`, or `0.0` when both strings
/// are empty. The builtin's home emits the second form only when the caller passed `$percent`.
pub(crate) fn lower_similar_text(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "similar_text";
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let int_result = abi::int_result_reg(ctx.emitter);
    match inst.operands.len() {
        2 => {
            load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
            abi::emit_push_reg_pair(ctx.emitter, pointer, length);
            load_value_as_string_to_regs(ctx, expect_operand(inst, 1)?, name, pointer, length)?;
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("mov x3, x1");                      // pass the second string pointer
                    ctx.emitter.instruction("mov x4, x2");                      // pass the second string length
                    abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("mov rcx, rdx");                    // pass the second string length
                    ctx.emitter.instruction("mov rdx, rax");                    // pass the second string pointer
                    abi::emit_pop_reg_pair(ctx.emitter, "rdi", "rsi");
                }
            }
            abi::emit_call_label(ctx.emitter, "__rt_similar_text");
        }
        3 => {
            let empty = ctx.next_label("similar_text_percent_empty");
            let done = ctx.next_label("similar_text_percent_done");
            load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
            abi::emit_push_reg(ctx.emitter, length);
            load_value_as_string_to_regs(ctx, expect_operand(inst, 1)?, name, pointer, length)?;
            abi::emit_push_reg(ctx.emitter, length);
            load_as_int(ctx, expect_operand(inst, 2)?, name)?;
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    abi::emit_pop_reg(ctx.emitter, "x9");
                    abi::emit_pop_reg(ctx.emitter, "x10");
                    ctx.emitter.instruction("add x9, x9, x10");                 // strlen($string1) + strlen($string2)
                    ctx.emitter.instruction(&format!("cbz x9, {}", empty));     // two empty strings are 0 percent similar
                    ctx.emitter.instruction("scvtf d0, x0");                    // the matching byte count as a float
                    ctx.emitter.instruction("fadd d0, d0, d0");                 // count * 2.0
                    ctx.emitter.instruction("mov x10, #100");                   // the percentage scale
                    ctx.emitter.instruction("scvtf d1, x10");                   // 100.0
                    ctx.emitter.instruction("fmul d0, d0, d1");                 // count * 2.0 * 100.0
                    ctx.emitter.instruction("scvtf d1, x9");                    // the summed length as a float
                    ctx.emitter.instruction("fdiv d0, d0, d1");                 // the percentage
                    ctx.emitter.instruction(&format!("b {}", done));            // the result is ready
                    ctx.emitter.label(&empty);
                    ctx.emitter.instruction("fmov d0, xzr");                    // 0.0
                }
                Arch::X86_64 => {
                    abi::emit_pop_reg(ctx.emitter, "r9");
                    abi::emit_pop_reg(ctx.emitter, "r10");
                    ctx.emitter.instruction("add r9, r10");                     // strlen($string1) + strlen($string2)
                    ctx.emitter.instruction("pxor xmm0, xmm0");                 // 0.0, the result for two empty strings
                    ctx.emitter.instruction("test r9, r9");                     // are both strings empty?
                    ctx.emitter.instruction(&format!("jz {}", done));           // then 0 percent
                    ctx.emitter.instruction("cvtsi2sd xmm0, rax");              // the matching byte count as a float
                    ctx.emitter.instruction("addsd xmm0, xmm0");                // count * 2.0
                    ctx.emitter.instruction("mov r10d, 100");                   // the percentage scale
                    ctx.emitter.instruction("cvtsi2sd xmm1, r10");              // 100.0
                    ctx.emitter.instruction("mulsd xmm0, xmm1");                // count * 2.0 * 100.0
                    ctx.emitter.instruction("cvtsi2sd xmm1, r9");               // the summed length as a float
                    ctx.emitter.instruction("divsd xmm0, xmm1");                // the percentage
                }
            }
            ctx.emitter.label(&done);
        }
        count => {
            return Err(CodegenIrError::invalid_module(format!(
                "{} expected 2 or 3 runtime operands, got {}",
                name, count
            )));
        }
    }
    let _ = int_result;
    store_if_result(ctx, inst)
}

/// Lowers `strtok()` and boxes its `string|false` result as `Mixed`.
///
/// `strtok($string, $token)` hands `__rt_strtok` a new string; `strtok($token)` continues the
/// held one, and PHP spells that as a null `$token` with the delimiters in `$string`. A
/// `$token` whose null is only known at run time is therefore tested here. The helper's
/// status 2 is the continuation with no string ever supplied, which PHP warns about; the
/// warning is raised here with the call site published.
pub(crate) fn lower_strtok(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "strtok";
    if inst.operands.is_empty() || inst.operands.len() > 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 or 2 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    if inst.result.is_some() && inst.result_php_type.codegen_repr() != PhpType::Mixed {
        return Err(CodegenIrError::invalid_module(format!(
            "{} result must be Mixed (string|false), got {:?}",
            name, inst.result_php_type
        )));
    }
    let token = match inst.operands.get(1) {
        None => VersionOperator::Absent,
        Some(value) => match ctx.value_php_type(*value)?.codegen_repr() {
            PhpType::Void | PhpType::Never => VersionOperator::Absent,
            PhpType::TaggedScalar => VersionOperator::TaggedScalar,
            PhpType::Mixed | PhpType::Union(_) => VersionOperator::Boxed,
            _ => VersionOperator::Present,
        },
    };
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let continue_held = ctx.next_label("strtok_continue");
    let call = ctx.next_label("strtok_call");
    let has_token = ctx.next_label("strtok_token");
    let no_token = ctx.next_label("strtok_false");
    let done = ctx.next_label("strtok_done");
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    if token != VersionOperator::Absent {
        let token_value = expect_operand(inst, 1)?;
        match token {
            VersionOperator::Boxed => {
                crate::codegen::lower_inst::call_operands::load_value_to_first_int_arg(
                    ctx,
                    token_value,
                )?;
                abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
                match ctx.emitter.target.arch {
                    Arch::AArch64 => {
                        ctx.emitter.instruction(&format!("cmp x0, #{}", TAGGED_SCALAR_TAG_NULL)); // is the boxed token null?
                        ctx.emitter.instruction(&format!("b.eq {}", continue_held)); // null continues the held string
                    }
                    Arch::X86_64 => {
                        ctx.emitter.instruction(&format!("cmp rax, {}", TAGGED_SCALAR_TAG_NULL)); // is the boxed token null?
                        ctx.emitter.instruction(&format!("je {}", continue_held)); // null continues the held string
                    }
                }
            }
            VersionOperator::TaggedScalar => {
                ctx.load_value_to_result(token_value)?;
                match ctx.emitter.target.arch {
                    Arch::AArch64 => {
                        ctx.emitter.instruction(&format!("cmp x1, #{}", TAGGED_SCALAR_TAG_NULL)); // is the tagged token null?
                        ctx.emitter.instruction(&format!("b.eq {}", continue_held)); // null continues the held string
                    }
                    Arch::X86_64 => {
                        ctx.emitter.instruction(&format!("cmp rdx, {}", TAGGED_SCALAR_TAG_NULL)); // is the tagged token null?
                        ctx.emitter.instruction(&format!("je {}", continue_held)); // null continues the held string
                    }
                }
            }
            VersionOperator::Present | VersionOperator::Absent => {}
        }
        load_value_as_string_to_regs(ctx, token_value, name, pointer, length)?;
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x3, x1");                          // pass the delimiter list pointer
                ctx.emitter.instruction("mov x4, x2");                          // pass the delimiter list length
                abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
                ctx.emitter.instruction("mov x0, #1");                          // the call supplies a new string
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("mov rcx, rdx");                        // pass the delimiter list length
                ctx.emitter.instruction("mov rdx, rax");                        // pass the delimiter list pointer
                abi::emit_pop_reg_pair(ctx.emitter, "rdi", "rsi");
                ctx.emitter.instruction("mov r8d, 1");                          // the call supplies a new string
            }
        }
        emit_jump(ctx, &call);
    }
    ctx.emitter.label(&continue_held);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg_pair(ctx.emitter, "x3", "x4");
            ctx.emitter.instruction("mov x0, #0");                              // continue the held string
        }
        Arch::X86_64 => {
            abi::emit_pop_reg_pair(ctx.emitter, "rdx", "rcx");
            ctx.emitter.instruction("xor r8d, r8d");                            // continue the held string
        }
    }
    ctx.emitter.label(&call);
    abi::emit_call_label(ctx.emitter, "__rt_strtok");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #1");                              // was a token returned?
            ctx.emitter.instruction(&format!("b.eq {}", has_token));            // box it
            ctx.emitter.instruction(&format!("cbz x0, {}", no_token));          // status 0 is a silent false
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rcx, 1");                              // was a token returned?
            ctx.emitter.instruction(&format!("je {}", has_token));              // box it
            ctx.emitter.instruction("test rcx, rcx");                           // status 0 is a silent false
            ctx.emitter.instruction(&format!("jz {}", no_token));               // skip the warning
        }
    }
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let (message, message_len) = ctx.data.add_string(
        b"Warning: strtok(): Both arguments must be provided when starting tokenization\n",
    );
    let (message_pointer, message_length) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    abi::emit_symbol_address(ctx.emitter, message_pointer, &message);
    abi::emit_load_int_immediate(ctx.emitter, message_length, message_len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning");
    ctx.emitter.label(&no_token);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    emit_jump(ctx, &done);
    ctx.emitter.label(&has_token);
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers a `(string, int = 0): string` builtin whose helper takes the string in the string
/// result registers and the integer in `x3` / `rdi`: `hebrev()` and `metaphone()`.
///
/// `negative_error` is the `ValueError` message for a negative integer, raised before the
/// string is loaded so that nothing is left on the temporary stack when it throws.
pub(crate) fn lower_string_with_limit(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    helper: &str,
    negative_error: Option<&str>,
) -> Result<()> {
    if inst.operands.is_empty() || inst.operands.len() > 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expected 1 or 2 args, got {}",
            name,
            inst.operands.len()
        )));
    }
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let int_result = abi::int_result_reg(ctx.emitter);
    if let Some(limit) = inst.operands.get(1).copied() {
        load_as_int(ctx, limit, name)?;
    } else {
        abi::emit_load_int_immediate(ctx.emitter, int_result, 0);
    }
    if let Some(message) = negative_error {
        let accepted = ctx.next_label("limit_accepted");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("tbz x0, #63, {}", accepted)); // a non-negative limit is accepted
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("test rax, rax");                       // is the limit negative?
                ctx.emitter.instruction(&format!("jns {}", accepted));          // no: it is accepted
            }
        }
        super::super::exceptions::emit_value_error(ctx, message);
        ctx.emitter.label(&accepted);
    }
    abi::emit_push_reg(ctx.emitter, int_result);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => abi::emit_pop_reg(ctx.emitter, "x3"),
        Arch::X86_64 => abi::emit_pop_reg(ctx.emitter, "rdi"),
    }
    abi::emit_call_label(ctx.emitter, helper);
    store_if_result(ctx, inst)
}
