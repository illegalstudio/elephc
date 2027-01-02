//! Purpose:
//! Lowers `mail()` onto the `__rt_mail_*` helpers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions::group_11`.
//!
//! Key details:
//! - The order of the steps is php-src's (`PHP_FUNCTION(mail)`, `ext/standard/mail.c`): the
//!   arguments bind left to right, each `string` refusing a NUL byte as `Z_PARAM_PATH` does;
//!   then a header string refuses its own NUL byte and loses its trailing white space, or a
//!   header array is checked and joined; then the recipient and the subject are cleaned, the
//!   extra parameters escaped, the call logged and the message sent.
//! - The arguments bind by PHP's parameter rules through the caller's `strict_types`. The
//!   contract declares no `path_arguments`, whose guard would run before the earlier arguments
//!   bind.
//! - Every string this call owns has a word in one block. A single cleanup record frees the
//!   block (`__rt_mail_release`) when a conversion, a refusal or an error handler throws, and
//!   the lowering frees it with the same helper after the message is sent.
//! - An escape error (a command longer than the system accepts) is thrown after the log entry,
//!   as in php-src, which checks the pending exception once it has logged.
//! - `mail.force_extra_parameters` is known at compile time, so it is a literal here.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::scalar_param_guard::{
    emit_typed_string_argument, emit_unboxed_type_name, BuiltinScalarParam,
};
use crate::codegen::platform::Arch;
use crate::codegen::{abi, CodegenIrError, Result};
use crate::codegen_support::runtime::mail::{
    HEADERS_BAD_ITEM, HEADERS_BAD_VALUE, HEADERS_OK, HEADERS_RECORD_WORDS, HEADERS_TYPE_ERROR, HEADERS_VALUE_ERROR,
    MAIL_EXTRA, MAIL_HEADERS, MAIL_MESSAGE, MAIL_OWNED_STRINGS, MAIL_REQUEST_BYTES, MAIL_SUBJECT, MAIL_TO,
};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget, ValueId};
use crate::types::PhpType;

use super::{expect_operand, store_if_result};

// The temporary stack area, in bytes from its base. The first words are the owned strings: the
// `Stringable` conversions of the five arguments, then what the call builds.
const OWNERS: usize = 0;
const OWNED_TO: usize = 40;
const OWNED_SUBJECT: usize = 48;
/// The header text built from an array, or the message of its refusal.
const OWNED_HEADERS: usize = 56;
const OWNED_EXTRA: usize = 64;
/// The `EscapeStatus` of the extra parameters.
const ESCAPE_STATUS: usize = 72;
/// The request block of `__rt_mail_log` and `__rt_mail_send`.
const REQUEST: usize = 80;
/// The record `__rt_mail_headers` answers in.
const RECORD: usize = REQUEST + MAIL_REQUEST_BYTES;
/// The header array: its runtime tag (0 for a header string), its pointer, and a spare word.
const TABLE: usize = RECORD + HEADERS_RECORD_WORDS * 8;
/// The cleanup record.
const GUARD: usize = TABLE + 32;
const AREA: usize = GUARD + abi::CALL_OPERAND_OWNER_RECORD_BYTES;

const NAME: &str = "mail";
const HEADERS_TYPE: &str = "array|string";

/// Returns the call's parameter `index`, named `name`; a direct call carries its file's
/// `strict_types`, and a callable wrapper reads its caller's.
fn parameter(inst: &Instruction, index: usize, name: &'static str) -> BuiltinScalarParam<'static> {
    let strict = matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    );
    BuiltinScalarParam { function: NAME, position: index + 1, name, strict }
}

/// Stores the string result registers as the request's string at `field`.
fn store_field(ctx: &mut FunctionContext<'_>, field: usize) {
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, pointer, REQUEST + field);
    abi::emit_store_to_sp(ctx.emitter, length, REQUEST + field + 8);
}

/// Loads the request's string at `field` into two registers.
fn load_field(ctx: &mut FunctionContext<'_>, field: usize, pointer: &str, length: &str) {
    abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, REQUEST + field);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, REQUEST + field + 8);
}

/// Throws php's `ValueError` when the request's string at `field` holds a NUL byte.
fn refuse_nul(ctx: &mut FunctionContext<'_>, field: usize, position: usize, name: &str) {
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    load_field(ctx, field, pointer, length);
    let scan = ctx.next_label("mail_nul_scan");
    let nul = ctx.next_label("mail_nul");
    let clean = ctx.next_label("mail_no_nul");
    crate::codegen::lower_inst::str_nul_guard::emit_nul_scan(ctx, &scan, &nul, &clean);
    abi::emit_jump(ctx.emitter, &clean);
    ctx.emitter.label(&nul);
    crate::codegen::lower_inst::exceptions::emit_value_error(
        ctx,
        &format!("{NAME}(): Argument #{position} (${name}) must not contain any null bytes"),
    );
    ctx.emitter.label(&clean);
}

/// Binds the operand `index` as a string of the parameter type `ty`, into the request's `field`.
fn bind_string(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    index: usize,
    name: &'static str,
    ty: &str,
    field: usize,
) -> Result<()> {
    let param = parameter(inst, index, name);
    emit_typed_string_argument(ctx, inst, expect_operand(inst, index)?, &param, OWNERS + index * 8, ty)?;
    store_field(ctx, field);
    // -- `__toString()` ran user code: later diagnostics name this call's line again --
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    Ok(())
}

/// Binds `$additional_headers`: an array goes to `TABLE`, anything else binds as a string.
fn bind_headers(ctx: &mut FunctionContext<'_>, inst: &Instruction, value: ValueId) -> Result<()> {
    let name = "additional_headers";
    let ty = ctx.value_php_type(value)?.codegen_repr();
    let tag = abi::int_result_reg(ctx.emitter);
    match ty {
        PhpType::Array(_) | PhpType::AssocArray { .. } => {
            super::arrays::store_borrowed_cell(ctx, value, TABLE)
        }
        PhpType::Iterable => {
            // -- an iterable is an array or an object, which `mail()` refuses --
            super::arrays::store_borrowed_cell(ctx, value, TABLE)?;
            let array = ctx.next_label("mail_headers_array");
            abi::emit_load_temporary_stack_slot(ctx.emitter, tag, TABLE);
            for kind in [4, 5] {
                crate::codegen::lower_inst::enums::emit_mixed_tag_branch(ctx, tag, kind, &array);
            }
            load_unboxed(ctx, TABLE);
            let null = ctx.next_label("mail_headers_null");
            emit_unboxed_type_name(ctx, &null);
            crate::codegen::lower_inst::scalar_param_guard::emit_throw_with_name(
                ctx,
                &format!("{NAME}(): Argument #4 (${name}) must be of type {HEADERS_TYPE}, "),
                " given",
                &[],
                false,
            )?;
            ctx.emitter.label(&array);
            Ok(())
        }
        PhpType::Mixed | PhpType::Union(_) => {
            let string = ctx.next_label("mail_headers_string");
            let array = ctx.next_label("mail_headers_array");
            let done = ctx.next_label("mail_headers_bound");
            ctx.load_value_to_result(value)?;
            // -- the shared string binding handles a null cell --
            abi::emit_branch_if_int_result_zero(ctx.emitter, &string);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            for kind in [4, 5] {
                crate::codegen::lower_inst::enums::emit_mixed_tag_branch(ctx, tag, kind, &array);
            }
            abi::emit_jump(ctx.emitter, &string);
            ctx.emitter.label(&array);
            let payload = if ctx.emitter.target.arch == Arch::AArch64 { "x1" } else { "rdi" };
            abi::emit_store_to_sp(ctx.emitter, tag, TABLE);
            abi::emit_store_to_sp(ctx.emitter, payload, TABLE + 8);
            abi::emit_jump(ctx.emitter, &done);
            ctx.emitter.label(&string);
            bind_string(ctx, inst, 3, name, HEADERS_TYPE, MAIL_HEADERS)?;
            ctx.emitter.label(&done);
            Ok(())
        }
        _ => bind_string(ctx, inst, 3, name, HEADERS_TYPE, MAIL_HEADERS),
    }
}

/// Loads a tag and payload from the area into the registers `__rt_mixed_unbox` answers in.
fn load_unboxed(ctx: &mut FunctionContext<'_>, slot: usize) {
    let (tag, low, high) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x0", "x1", "x2"),
        Arch::X86_64 => ("rax", "rdi", "rdx"),
    };
    abi::emit_load_temporary_stack_slot(ctx.emitter, tag, slot);
    abi::emit_load_temporary_stack_slot(ctx.emitter, low, slot + 8);
    abi::emit_load_temporary_stack_slot(ctx.emitter, high, slot + 16);
}

/// Jumps to `label` when the word at `slot` equals `value`.
fn branch_if_word(ctx: &mut FunctionContext<'_>, slot: usize, value: i64, label: &str) {
    let word = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, word, slot);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {word}, #{value}"));          // compare the recorded word
            ctx.emitter.instruction(&format!("b.eq {label}"));                  // the branch this value selects
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {word}, {value}"));           // compare the recorded word
            ctx.emitter.instruction(&format!("je {label}"));                    // the branch this value selects
        }
    }
}

/// Moves the refusal's text to the string result registers, giving up its ownership word: the
/// throwable takes the string over.
fn take_refusal(ctx: &mut FunctionContext<'_>) {
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let scratch = abi::temp_int_reg(ctx.emitter.target);
    abi::emit_load_int_immediate(ctx.emitter, scratch, 0);
    abi::emit_store_to_sp(ctx.emitter, scratch, OWNED_HEADERS);
    abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, RECORD + 8);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, RECORD + 16);
}

/// Throws the `TypeError` whose message is the refusal's text, the name of the refused value's
/// type and `suffix`. The text stays owned by the block, which the unwinding frees.
fn throw_named_refusal(ctx: &mut FunctionContext<'_>, suffix: &str) {
    let null = ctx.next_label("mail_refused_null");
    load_unboxed(ctx, RECORD + 24);
    emit_unboxed_type_name(ctx, &null);
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let (second, second_length) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x3", "x4"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    abi::emit_load_temporary_stack_slot(ctx.emitter, second, 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, second_length, 8);
    abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, 16 + RECORD + 8);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, 16 + RECORD + 16);
    abi::emit_call_label(ctx.emitter, "__rt_concat");
    crate::codegen::lower_inst::enums::emit_concat_current_string_with_static_suffix(ctx, suffix);
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    // -- the message no longer needs the name: free an eval bridge copy of it --
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), 16);
    abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
    abi::emit_pop_reg_pair(ctx.emitter, pointer, length);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    crate::codegen::lower_inst::exceptions::emit_type_error_from_string_result(ctx);
}

/// Turns the bound headers into the request's header text: a string loses its trailing white
/// space, and an array is checked and joined.
fn resolve_headers(ctx: &mut FunctionContext<'_>) {
    let array = ctx.next_label("mail_headers_join");
    let done = ctx.next_label("mail_headers_ready");
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    for kind in [4, 5] {
        branch_if_word(ctx, TABLE, kind, &array);
    }
    refuse_nul(ctx, MAIL_HEADERS, 4, "additional_headers");
    load_field(ctx, MAIL_HEADERS, pointer, length);
    abi::emit_call_label(ctx.emitter, "__rt_rtrim");
    store_field(ctx, MAIL_HEADERS);
    abi::emit_jump(ctx.emitter, &done);

    ctx.emitter.label(&array);
    let target = ctx.emitter.target;
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 2), RECORD);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 0), TABLE);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_arg_reg_name(target, 1), TABLE + 8);
    abi::emit_call_label(ctx.emitter, "__rt_mail_headers");
    abi::emit_load_temporary_stack_slot(ctx.emitter, pointer, RECORD + 8);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, RECORD + 16);
    store_field(ctx, MAIL_HEADERS);
    abi::emit_store_to_sp(ctx.emitter, pointer, OWNED_HEADERS);
    let labels = [HEADERS_TYPE_ERROR, HEADERS_VALUE_ERROR, HEADERS_BAD_VALUE, HEADERS_BAD_ITEM]
        .map(|status| (status, ctx.next_label("mail_headers_refused")));
    branch_if_word(ctx, RECORD, HEADERS_OK, &done);
    for (status, label) in &labels {
        branch_if_word(ctx, RECORD, *status, label);
    }
    for (status, label) in &labels {
        ctx.emitter.label(label);
        match *status {
            HEADERS_TYPE_ERROR => {
                take_refusal(ctx);
                crate::codegen::lower_inst::exceptions::emit_type_error_from_string_result(ctx);
            }
            HEADERS_VALUE_ERROR => {
                take_refusal(ctx);
                crate::codegen::lower_inst::exceptions::emit_value_error_from_string_result(ctx);
            }
            HEADERS_BAD_VALUE => throw_named_refusal(ctx, " given"),
            _ => throw_named_refusal(ctx, " found"),
        }
    }
    ctx.emitter.label(&done);
}

/// Replaces the request's string at `field` with its cleaned copy, owned at `owner`.
fn clean_field(ctx: &mut FunctionContext<'_>, field: usize, owner: usize) {
    let target = ctx.emitter.target;
    load_field(ctx, field, abi::int_arg_reg_name(target, 0), abi::int_arg_reg_name(target, 1));
    abi::emit_call_label(ctx.emitter, "__rt_mail_clean");
    store_field(ctx, field);
    let (pointer, _) = abi::string_result_regs(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, pointer, owner);
}

/// Escapes the extra parameters: `mail.force_extra_parameters` when the program sets it, or the
/// call's own. The status is kept for `throw_escape_error`.
fn escape_extra(ctx: &mut FunctionContext<'_>) {
    let config = crate::codegen_support::mail_config::mail_config(
        &crate::codegen_support::ini_overrides(),
        crate::codegen_support::compile_php_version(),
    );
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    match config.force_extra_parameters {
        Some(forced) => {
            let (label, count) = ctx.data.add_string(forced.as_bytes());
            abi::emit_symbol_address(ctx.emitter, pointer, &label);
            abi::emit_load_int_immediate(ctx.emitter, length, count as i64);
        }
        None => load_field(ctx, MAIL_EXTRA, pointer, length),
    }
    let failed = ctx.next_label("mail_escape_failed");
    let done = ctx.next_label("mail_escaped");
    abi::emit_call_label(ctx.emitter, "__rt_escapeshellcmd");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_store_to_sp(ctx.emitter, "x0", ESCAPE_STATUS);
            ctx.emitter.instruction(&format!("cbnz x0, {failed}"));             // a refused command leaves no parameters
        }
        Arch::X86_64 => {
            abi::emit_store_to_sp(ctx.emitter, "rcx", ESCAPE_STATUS);
            ctx.emitter.instruction("test rcx, rcx");                           // did the escaper refuse the command?
            ctx.emitter.instruction(&format!("jnz {failed}"));                  // a refused command leaves no parameters
        }
    }
    // -- keep a copy, because an error handler may reuse the scratch the text can sit in --
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, pointer, OWNED_EXTRA);
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    store_field(ctx, MAIL_EXTRA);
    // -- a text too long for the scratch came in an owned heap block: free it --
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, OWNED_EXTRA);
    abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, REQUEST + MAIL_EXTRA);
    abi::emit_store_to_sp(ctx.emitter, result, OWNED_EXTRA);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&failed);
    abi::emit_load_int_immediate(ctx.emitter, length, 0);
    abi::emit_store_to_sp(ctx.emitter, length, REQUEST + MAIL_EXTRA + 8);
    ctx.emitter.label(&done);
}

/// Throws the `ValueError` of an escape that failed, once the call is logged.
fn throw_escape_error(ctx: &mut FunctionContext<'_>) {
    let status = if ctx.emitter.target.arch == Arch::AArch64 { "x0" } else { "rcx" };
    abi::emit_load_temporary_stack_slot(ctx.emitter, status, ESCAPE_STATUS);
    super::strings::emit_escapeshell_errors(ctx, NAME, "additional_params", "command");
}

/// Calls a helper that takes the request block.
fn call_with_request(ctx: &mut FunctionContext<'_>, symbol: &str) {
    let argument = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_temporary_stack_address(ctx.emitter, argument, REQUEST);
    abi::emit_call_label(ctx.emitter, symbol);
}

/// Lowers `mail($to, $subject, $message[, $additional_headers[, $additional_params]])`.
pub(crate) fn lower_mail(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if !(3..=5).contains(&inst.operands.len()) {
        return Err(CodegenIrError::invalid_module(format!(
            "{NAME} expected 3 to 5 args, got {}",
            inst.operands.len()
        )));
    }
    assert!(AREA % 16 == 0 && MAIL_OWNED_STRINGS * 8 == ESCAPE_STATUS);
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_reserve_temporary_stack(ctx.emitter, AREA);
    // -- nothing is owned yet, and the optional arguments start out empty --
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    for word in (0..GUARD).step_by(8) {
        abi::emit_store_to_sp(ctx.emitter, result, word);
    }
    let owners = abi::tertiary_scratch_reg(ctx.emitter);
    abi::emit_temporary_stack_address(ctx.emitter, owners, OWNERS);
    abi::emit_link_call_operand_custom_cleanup_at_stack(
        ctx.emitter,
        owners,
        "__rt_mail_release",
        "__rt_gc_operand_frame_owners",
        GUARD,
    );

    // -- the arguments bind left to right, so the first one php refuses is the one named --
    for (index, name, field) in [(0, "to", MAIL_TO), (1, "subject", MAIL_SUBJECT), (2, "message", MAIL_MESSAGE)] {
        bind_string(ctx, inst, index, name, "string", field)?;
        refuse_nul(ctx, field, index + 1, name);
    }
    if let Some(headers) = inst.operands.get(3).copied() {
        bind_headers(ctx, inst, headers)?;
    }
    if inst.operands.len() == 5 {
        bind_string(ctx, inst, 4, "additional_params", "string", MAIL_EXTRA)?;
        refuse_nul(ctx, MAIL_EXTRA, 5, "additional_params");
    }

    resolve_headers(ctx);
    clean_field(ctx, MAIL_TO, OWNED_TO);
    clean_field(ctx, MAIL_SUBJECT, OWNED_SUBJECT);
    escape_extra(ctx);
    call_with_request(ctx, "__rt_mail_log");
    throw_escape_error(ctx);
    // -- the log's warning may have run an error handler: name this call's line again --
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    call_with_request(ctx, "__rt_mail_send");

    // -- the answer waits in the status word while the record goes and the strings are freed --
    abi::emit_store_to_sp(ctx.emitter, result, ESCAPE_STATUS);
    abi::emit_unlink_call_operand_owner_at_stack(ctx.emitter, GUARD);
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 0), OWNERS);
    abi::emit_call_label(ctx.emitter, "__rt_mail_release");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, ESCAPE_STATUS);
    abi::emit_release_temporary_stack(ctx.emitter, AREA);
    store_if_result(ctx, inst)
}
