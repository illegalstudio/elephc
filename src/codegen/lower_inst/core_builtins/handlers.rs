//! Purpose:
//! Lowers PHP Core error and exception handler state for the AOT backend.
//!
//! Called from:
//! - `super::lower_core_builtin()` for handler and user-error operations.
//!
//! Key details:
//! - Handler registrations own retained callback cells and callable descriptors.
//! - Handler getters expose only a freshly retained callback cell, never the descriptor.
//! - Previous registrations live in heap-backed linked nodes, without a fixed nesting limit.
//! - A handler return value suppresses PHP's default diagnostic unless it is exactly `false`.

use crate::codegen::platform::Arch;
use crate::codegen::{abi, callable_descriptor};
use crate::ir::{Instruction, ValueId};
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use super::super::expect_operand;
use super::{emit_bool_result, emit_null_mixed_result};
use crate::codegen::Result;

const ERROR_HANDLER_NODE_BYTES: i64 = 48;
const EXCEPTION_HANDLER_NODE_BYTES: i64 = 40;
const E_USER_ERROR: i64 = 256;
const E_USER_WARNING: i64 = 512;
const E_USER_NOTICE: i64 = 1_024;
const E_USER_DEPRECATED: i64 = 16_384;
const INVALID_TRIGGER_LEVEL_MESSAGE: &str =
    "trigger_error(): Argument #2 ($error_level) must be one of E_USER_ERROR, E_USER_WARNING, E_USER_NOTICE, or E_USER_DEPRECATED";

/// Wipes a uniquely owned string payload through the shared runtime helper.
///
/// The operand is loaded into the target's string result pair (`x1`/`x2` or `rax`/`rdx`),
/// which is exactly the pair `__rt_str_zero` classifies and overwrites.
pub(super) fn lower_str_zero(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let actual = ctx.load_value_to_result(value)?.codegen_repr();
    if actual != PhpType::Str {
        return Err(crate::codegen::CodegenIrError::invalid_module(format!(
            "typed runtime __rt_str_zero expected Str, got {actual:?}",
        )));
    }
    abi::emit_call_label(ctx.emitter, "__rt_str_zero");
    Ok(())
}

/// Gets or replaces the process-local PHP error reporting mask.
pub(super) fn lower_error_reporting(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    abi::emit_load_symbol_to_reg(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        "_php_error_reporting",
        0,
    );
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    let source_type = ctx.raw_value_php_type(value)?.codegen_repr();
    if !matches!(source_type, PhpType::Void | PhpType::Never) {
        let query = ctx.next_label("error_reporting_null_query");
        super::super::predicates::emit_is_null_result(ctx, value)?;
        match ctx.emitter.target.arch {
            Arch::AArch64 => ctx.emitter.instruction(&format!("cbnz x0, {query}")), // runtime null leaves the reporting mask unchanged
            Arch::X86_64 => {
                ctx.emitter.instruction("test rax, rax");                       // inspect the shared nullable/Mixed predicate result
                ctx.emitter.instruction(&format!("jnz {query}"));               // runtime null is a query, not integer zero or a sentinel mask
            }
        }
        load_integer_operand(ctx, value)?;
        crate::codegen_support::runtime::replace_reporting_mask(
            ctx.emitter, abi::int_result_reg(ctx.emitter), &query,
        );
        ctx.emitter.label(&query);
    }
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    Ok(())
}

/// Installs an AOT user error handler and returns the previously active callback.
pub(super) fn lower_set_error_handler(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let callback = expect_operand(inst, 0)?;
    let descriptor = expect_operand(inst, 1)?;
    let mask = expect_operand(inst, 2)?;
    allocate_previous_handler_node(
        ctx,
        ERROR_HANDLER_NODE_BYTES,
        "_php_error_handler_stack",
        "_php_error_handler_value",
        "_php_error_handler_callable",
        Some("_php_error_handler_mask"),
        &[
            "_php_error_handler_context",
            "_php_error_handler_context_release",
        ],
    );
    preserve_previous_callback_result(ctx, "_php_error_handler_value");
    retain_and_store_mixed(ctx, callback, "_php_error_handler_value")?;
    retain_and_store_descriptor(ctx, descriptor, "_php_error_handler_callable")?;
    let mask_done = ctx.next_label("set_error_handler_null_mask");
    abi::emit_load_symbol_to_reg(ctx.emitter, abi::int_result_reg(ctx.emitter), "_php_error_handler_callable", 0);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &mask_done);
    load_integer_operand(ctx, mask)?;
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        "_php_error_handler_mask",
        0,
    );
    ctx.emitter.label(&mask_done);
    abi::emit_store_zero_to_symbol(ctx.emitter, "_php_error_handler_context", 0);
    abi::emit_store_zero_to_symbol(
        ctx.emitter,
        "_php_error_handler_context_release",
        0,
    );
    restore_previous_callback_result(ctx);
    Ok(())
}

/// Installs an AOT uncaught-exception handler and returns the previous callback.
pub(super) fn lower_set_exception_handler(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let callback = expect_operand(inst, 0)?;
    let descriptor = expect_operand(inst, 1)?;
    allocate_previous_handler_node(
        ctx,
        EXCEPTION_HANDLER_NODE_BYTES,
        "_php_exception_handler_stack",
        "_php_exception_handler_value",
        "_php_exception_handler_callable",
        None,
        &[
            "_php_exception_handler_context",
            "_php_exception_handler_context_release",
        ],
    );
    preserve_previous_callback_result(ctx, "_php_exception_handler_value");
    retain_and_store_mixed(ctx, callback, "_php_exception_handler_value")?;
    retain_and_store_descriptor(ctx, descriptor, "_php_exception_handler_callable")?;
    abi::emit_store_zero_to_symbol(ctx.emitter, "_php_exception_handler_context", 0);
    abi::emit_store_zero_to_symbol(
        ctx.emitter,
        "_php_exception_handler_context_release",
        0,
    );
    restore_previous_callback_result(ctx);
    Ok(())
}

/// Returns an independently retained copy of the active user error handler, or PHP null.
pub(super) fn lower_get_error_handler(ctx: &mut FunctionContext<'_>) {
    lower_get_handler_value(ctx, "_php_error_handler_value");
}

/// Returns an independently retained copy of the active exception handler, or PHP null.
pub(super) fn lower_get_exception_handler(ctx: &mut FunctionContext<'_>) {
    lower_get_handler_value(ctx, "_php_exception_handler_value");
}

/// Loads the PHP-visible callback cell of one handler kind and gives the caller its own owner.
///
/// Only the retained callback value is exposed; the normalized descriptor, eval context,
/// and mask stay private to the runtime. A suspended registration (the handler is
/// currently executing) reads as PHP null, matching PHP's own unset-during-call rule.
fn lower_get_handler_value(ctx: &mut FunctionContext<'_>, value_symbol: &str) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let done = ctx.next_label("handler_get_done");
    let empty = ctx.next_label("handler_get_empty");
    abi::emit_load_symbol_to_reg(ctx.emitter, result_reg, value_symbol, 0);
    emit_branch_if_zero(ctx, result_reg, &empty);
    callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
    ctx.emitter.instruction(&branch_instruction(ctx, &done));                   // the retained callback cell is the PHP-visible result
    ctx.emitter.label(&empty);
    emit_null_mixed_result(ctx);
    ctx.emitter.label(&done);
}

/// Restores the preceding AOT user error handler, if one was registered.
pub(super) fn lower_restore_error_handler(ctx: &mut FunctionContext<'_>) -> Result<()> {
    abi::emit_call_label(ctx.emitter, "__rt_core_error_handler_pop");
    emit_bool_result(ctx, true);
    Ok(())
}

/// Restores the preceding AOT uncaught-exception handler, if present.
pub(super) fn lower_restore_exception_handler(ctx: &mut FunctionContext<'_>) -> Result<()> {
    abi::emit_call_label(ctx.emitter, "__rt_core_exception_handler_pop");
    emit_bool_result(ctx, true);
    Ok(())
}

/// Dispatches a user-level diagnostic through the active handler or PHP's default path.
pub(super) fn lower_trigger_error(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    internal_category: Option<&[u8]>,
) -> Result<()> {
    let message = expect_operand(inst, 0)?;
    let level = expect_operand(inst, 1)?;
    let file = expect_operand(inst, 2)?;
    let line = expect_operand(inst, 3)?;
    // A call compiled from injected prelude code is an internal function's notice: php-src
    // reports it at the user's call site, which `prepare_call_site` published for the
    // entering call. The prelude's own synthetic span would otherwise name the injected
    // source instead.
    // Internal warning operands already carry the live caller-frame line. A callback
    // can change the published globals before that diagnostic is emitted.
    let caller_site = internal_category.is_none()
        && inst.span.is_some_and(|span| !span.is_from_source());
    if internal_category.is_none() {
        emit_validate_trigger_error_level(ctx, level)?;
        emit_user_error_level_deprecation(ctx, inst, level, file, line, caller_site)?;
    }
    emit_trigger_dispatch(ctx, message, level, file, line, caller_site, internal_category)
}

/// Raises PHP 8.4's `E_DEPRECATED` notice before a `trigger_error()` with `E_USER_ERROR`.
///
/// php-src raises it after the level check and before the user diagnostic, through the
/// ordinary handler and reporting path, so a throwing handler stops the call there. The
/// message and `E_DEPRECATED` level are the instruction's two trailing operands.
fn emit_user_error_level_deprecation(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    level: ValueId,
    file: ValueId,
    line: ValueId,
    caller_site: bool,
) -> Result<()> {
    if crate::codegen::compile_php_version().version_id() < 80400 {
        return Ok(());
    }
    let message = expect_operand(inst, 4)?;
    let deprecated_level = expect_operand(inst, 5)?;
    let skip = ctx.next_label("trigger_error_not_user_error");
    load_integer_operand(ctx, level)?;
    let level_reg = abi::int_result_reg(ctx.emitter);
    ctx.emitter.comment("-- raise the 8.4 deprecation only for E_USER_ERROR --");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {level_reg}, #{E_USER_ERROR}"));     // only E_USER_ERROR carries the 8.4 deprecation
            ctx.emitter.instruction(&format!("b.ne {skip}"));                   // other user levels report no deprecation
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {level_reg}, {E_USER_ERROR}"));      // only E_USER_ERROR carries the 8.4 deprecation
            ctx.emitter.instruction(&format!("jne {skip}"));                    // other user levels report no deprecation
        }
    }
    // A generated caller reads its line from a global that every call in the handler replaces,
    // so the user error that follows needs the value from before the deprecation. A throwing
    // handler drops the saved word with the rest of this frame's temporary stack.
    if caller_site {
        ctx.emitter.comment("-- save the caller line across the deprecation handler --");
        abi::emit_load_symbol_to_reg(ctx.emitter, level_reg, "_php_diagnostic_line", 0);
        abi::emit_push_reg(ctx.emitter, level_reg);
    }
    emit_trigger_dispatch(
        ctx, message, deprecated_level, file, line, caller_site, Some(b"Deprecated: "),
    )?;
    if caller_site {
        ctx.emitter.comment("-- restore the caller line for the user error --");
        abi::emit_pop_reg(ctx.emitter, level_reg);
        abi::emit_store_reg_to_symbol(ctx.emitter, level_reg, "_php_diagnostic_line", 0);
    }
    ctx.emitter.label(&skip);
    Ok(())
}

/// Dispatches one diagnostic to the user error handler, or reports it on PHP's default path.
fn emit_trigger_dispatch(
    ctx: &mut FunctionContext<'_>,
    message: ValueId,
    level: ValueId,
    file: ValueId,
    line: ValueId,
    caller_site: bool,
    internal_category: Option<&[u8]>,
) -> Result<()> {
    let default_label = ctx.next_label("trigger_error_default");
    let done_label = ctx.next_label("trigger_error_done");
    let descriptor_reg = abi::nested_call_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(
        ctx.emitter,
        descriptor_reg,
        "_php_error_handler_callable",
        0,
    );
    emit_branch_if_zero(ctx, descriptor_reg, &default_label);
    load_integer_operand(ctx, level)?;
    let mask_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, mask_reg, "_php_error_handler_mask", 0);
    emit_branch_if_no_mask_overlap(
        ctx,
        mask_reg,
        abi::int_result_reg(ctx.emitter),
        &default_label,
    );
    super::super::callables::emit_trigger_error_handler_args(
        ctx, level, message, file, line, caller_site,
    )?;
    // The handler can throw into this frame's catch, bypassing ordinary argument cleanup.
    // Publish the boxed argument array as an unwind owner before entering user code.
    abi::emit_reserve_temporary_stack(ctx.emitter, 64);
    abi::emit_store_to_sp(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    let owner_address = abi::tertiary_scratch_reg(ctx.emitter);
    abi::emit_temporary_stack_address(ctx.emitter, owner_address, 0);
    abi::emit_link_call_operand_owner_at_stack(ctx.emitter, owner_address, false, 16);
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_symbol_to_reg(ctx.emitter, arg0, "_php_error_handler_callable", 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg1, 0);
    abi::emit_call_label(ctx.emitter, "__rt_error_handler_invoke");
    abi::emit_unlink_call_operand_owner_at_stack(ctx.emitter, 16);
    super::super::callables::release_invoker_arg_preserving_result(ctx);
    abi::emit_release_temporary_stack(ctx.emitter, 48);
    emit_release_handler_result_and_branch_on_false(ctx, &default_label);
    emit_bool_result(ctx, true);
    ctx.emitter.instruction(&branch_instruction(ctx, &done_label));             // skip PHP's default diagnostic after handler suppression
    ctx.emitter.label(&default_label);
    emit_default_user_error(
        ctx, message, level, TriggerSite::for_call(file, line, caller_site), internal_category,
    )?;
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Where one `trigger_error` diagnostic takes its file and line from.
#[derive(Clone, Copy)]
enum TriggerSite {
    /// The operands baked from the call site, for source-written `trigger_error` calls.
    Operands { file: ValueId, line: ValueId },
    /// The caller location published by `prepare_call_site`, for injected prelude calls.
    Caller,
}

impl TriggerSite {
    /// Selects the caller location for compiler-generated calls, operands otherwise.
    fn for_call(file: ValueId, line: ValueId, caller_site: bool) -> Self {
        if caller_site {
            Self::Caller
        } else {
            Self::Operands { file, line }
        }
    }
}

/// Returns the module-private once-flag symbol for one declaration site.
///
/// The symbol encodes the source, line and column directly instead of hashing them: two
/// declarations can never share a flag, so a hash collision cannot silently drop a notice.
/// It stays module-private storage and is never a PHP-visible global.
fn deprecated_once_symbol(span: Option<crate::span::Span>) -> String {
    let Some(span) = span else {
        return "_php_deprecated_once_none".to_string();
    };
    format!(
        "_php_deprecated_once_{}_{}_{}",
        span.source_id(),
        span.line,
        span.col
    )
}

/// Reports whether a once-per-site notice has not fired, marking it as fired.
///
/// The flag is private module storage, not a PHP global: an interpreted `eval` context cannot
/// observe or overwrite it, and there is no boxed cell to leak. The instruction's span names
/// the declaration, so every access site shares one flag.
pub(super) fn lower_deprecated_once_begin(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let result = inst.result.ok_or_else(|| {
        crate::codegen::CodegenIrError::invalid_module(
            "deprecated_once_begin missing result value",
        )
    })?;
    let label = deprecated_once_symbol(inst.span);
    ctx.data.add_private_identity(&label);
    let loaded = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, loaded, &label, 0);
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, scratch, 1);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, &label, 0);
    let first = ctx.next_label("deprecated_once_first");
    let done = ctx.next_label("deprecated_once_done");
    emit_branch_if_zero(ctx, loaded, &first);
    emit_bool_result(ctx, false);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&first);
    emit_bool_result(ctx, true);
    ctx.emitter.label(&done);
    ctx.store_result_value(result)
}

/// Stores one call site's `strict_types` state in the runtime slot preludes read.
pub(super) fn lower_publish_call_strictness(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let strict = expect_operand(inst, 0)?;
    load_integer_operand(ctx, strict)?;
    ctx.data
        .add_comm(CALL_STRICT_TYPES_SYMBOL.to_string(), 8);
    abi::emit_store_result_to_symbol(
        ctx.emitter,
        CALL_STRICT_TYPES_SYMBOL,
        &PhpType::Bool,
        false,
    );
    Ok(())
}

/// Reads the `strict_types` state published by the nearest constructor call site.
pub(super) fn lower_call_strict_types(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let result = inst
        .result
        .ok_or_else(|| crate::codegen::CodegenIrError::invalid_module("call_strict_types missing result value"))?;
    let ty = ctx.value_php_type(result)?;
    ctx.data
        .add_comm(CALL_STRICT_TYPES_SYMBOL.to_string(), 8);
    abi::emit_load_symbol_to_result(ctx.emitter, CALL_STRICT_TYPES_SYMBOL, &ty);
    ctx.store_result_value(result)
}

/// Runtime slot carrying the nearest call site's `strict_types` state (1 = strict).
const CALL_STRICT_TYPES_SYMBOL: &str = "_php_call_strict_types";

/// Rejects every error level outside PHP's four user-generated categories.
fn emit_validate_trigger_error_level(
    ctx: &mut FunctionContext<'_>,
    level: ValueId,
) -> Result<()> {
    load_integer_operand(ctx, level)?;
    let level_reg = abi::int_result_reg(ctx.emitter);
    let valid = ctx.next_label("trigger_error_level_valid");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            for accepted in [
                E_USER_ERROR,
                E_USER_WARNING,
                E_USER_NOTICE,
                E_USER_DEPRECATED,
            ] {
                ctx.emitter
                    .instruction(&format!("cmp {level_reg}, #{accepted}"));     // compare against one PHP user-error category
                ctx.emitter.instruction(&format!("b.eq {valid}"));              // any recognized user category is valid
            }
        }
        Arch::X86_64 => {
            for accepted in [
                E_USER_ERROR,
                E_USER_WARNING,
                E_USER_NOTICE,
                E_USER_DEPRECATED,
            ] {
                ctx.emitter
                    .instruction(&format!("cmp {level_reg}, {accepted}"));      // compare against one PHP user-error category
                ctx.emitter.instruction(&format!("je {valid}"));                // any recognized user category is valid
            }
        }
    }
    super::super::exceptions::emit_value_error(ctx, INVALID_TRIGGER_LEVEL_MESSAGE);
    ctx.emitter.label(&valid);
    Ok(())
}

/// Allocates a linked node and transfers the current handler state into it.
fn allocate_previous_handler_node(
    ctx: &mut FunctionContext<'_>,
    node_bytes: i64,
    stack_symbol: &str,
    value_symbol: &str,
    callable_symbol: &str,
    mask_symbol: Option<&str>,
    extra_symbols: &[&str],
) {
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        node_bytes,
    );
    abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
    let node_reg = abi::nested_call_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, node_reg, abi::int_result_reg(ctx.emitter));
    for (offset, symbol) in [
        (0, stack_symbol),
        (8, value_symbol),
        (16, callable_symbol),
    ] {
        let scratch = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_load_symbol_to_reg(ctx.emitter, scratch, symbol, 0);
        abi::emit_store_to_address(ctx.emitter, scratch, node_reg, offset);
    }
    if let Some(mask_symbol) = mask_symbol {
        let scratch = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_load_symbol_to_reg(ctx.emitter, scratch, mask_symbol, 0);
        abi::emit_store_to_address(ctx.emitter, scratch, node_reg, 24);
    }
    let extra_base = if mask_symbol.is_some() { 32 } else { 24 };
    for (index, symbol) in extra_symbols.iter().enumerate() {
        let scratch = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_load_symbol_to_reg(ctx.emitter, scratch, symbol, 0);
        abi::emit_store_to_address(ctx.emitter, scratch, node_reg, extra_base + index * 8);
    }
    abi::emit_store_reg_to_symbol(ctx.emitter, node_reg, stack_symbol, 0);
}

/// Retains the old callback for the return value while its original owner moves to the stack.
fn preserve_previous_callback_result(ctx: &mut FunctionContext<'_>, value_symbol: &str) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result_reg, value_symbol, 0);
    let no_retain = ctx.next_label("handler_previous_null");
    emit_branch_if_zero(ctx, result_reg, &no_retain);
    callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
    ctx.emitter.label(&no_retain);
    abi::emit_push_reg(ctx.emitter, result_reg);
}

/// Restores the staged previous callback, boxing PHP null for an empty initial state.
fn restore_previous_callback_result(ctx: &mut FunctionContext<'_>) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, result_reg);
    let done = ctx.next_label("handler_previous_result_done");
    emit_branch_if_nonzero(ctx, result_reg, &done);
    emit_null_mixed_result(ctx);
    ctx.emitter.label(&done);
}

/// Retains one boxed Mixed callback and installs it in the selected global slot.
fn retain_and_store_mixed(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    symbol: &str,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        symbol,
        0,
    );
    Ok(())
}

/// Retains one normalized callable descriptor and installs it in a global slot.
fn retain_and_store_descriptor(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    symbol: &str,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        symbol,
        0,
    );
    Ok(())
}

/// Loads an integer operand, casting boxed Mixed values with PHP semantics.
fn load_integer_operand(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let ty = ctx.raw_value_php_type(value)?.codegen_repr();
    ctx.load_value_to_result(value)?;
    if matches!(ty, PhpType::Mixed | PhpType::Union(_)) {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
    }
    Ok(())
}

/// Releases a callback result and falls through to the default path only for exact false.
fn emit_release_handler_result_and_branch_on_false(
    ctx: &mut FunctionContext<'_>,
    default_label: &str,
) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let exact_false = ctx.next_label("trigger_handler_exact_false");
    let classified = ctx.next_label("trigger_handler_result_classified");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #3");                              // only the bool runtime tag can request default handling
            ctx.emitter.instruction(&format!("b.ne {classified}"));             // every non-bool return suppresses the default handler
            ctx.emitter
                .instruction(&format!("cbz x1, {exact_false}"));                // boolean false requests the built-in diagnostic path
            ctx.emitter.instruction(&format!("b {classified}"));                // boolean true suppresses the built-in diagnostic
            ctx.emitter.label(&exact_false);
            ctx.emitter.instruction("mov x0, #1");                              // stage the exact-false classification
            let staged = ctx.next_label("trigger_handler_flag_staged");
            ctx.emitter.instruction(&format!("b {staged}"));                    // preserve the exact-false classification
            ctx.emitter.label(&classified);
            ctx.emitter.instruction("mov x0, #0");                              // stage the suppress-default classification
            ctx.emitter.label(&staged);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 3");                              // only the bool runtime tag can request default handling
            ctx.emitter.instruction(&format!("jne {classified}"));              // every non-bool return suppresses the default handler
            ctx.emitter.instruction("test rdi, rdi");                           // inspect the unboxed boolean payload
            ctx.emitter.instruction(&format!("jz {exact_false}"));              // boolean false requests the built-in diagnostic path
            ctx.emitter.instruction(&format!("jmp {classified}"));              // boolean true suppresses the built-in diagnostic
            ctx.emitter.label(&exact_false);
            ctx.emitter.instruction("mov rax, 1");                              // stage the exact-false classification
            let staged = ctx.next_label("trigger_handler_flag_staged");
            ctx.emitter.instruction(&format!("jmp {staged}"));                  // preserve the exact-false classification
            ctx.emitter.label(&classified);
            ctx.emitter.instruction("xor eax, eax");                            // stage the suppress-default classification
            ctx.emitter.label(&staged);
        }
    }
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 16);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    let flag_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, flag_reg);
    abi::emit_pop_reg(ctx.emitter, result_reg);
    emit_branch_if_nonzero(ctx, flag_reg, default_label);
}

/// Emits PHP's default user-error path and terminates for an unhandled E_USER_ERROR.
fn emit_default_user_error(
    ctx: &mut FunctionContext<'_>,
    message: ValueId,
    level: ValueId,
    site: TriggerSite,
    internal_category: Option<&[u8]>,
) -> Result<()> {
    let skip_output = ctx.next_label("trigger_error_skip_output");
    let html = crate::codegen_support::html_errors_enabled();
    emit_record_last_error(ctx, message, level, site)?;
    load_integer_operand(ctx, level)?;
    let level_reg = abi::nested_call_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, level_reg, abi::int_result_reg(ctx.emitter));
    let mask_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, mask_reg, "_php_error_reporting", 0);
    emit_branch_if_no_mask_overlap(ctx, mask_reg, level_reg, &skip_output);
    // php-src prefixes every plain diagnostic with one newline, even when the previous
    // output already ended its line. The HTML category wrapper starts with its own
    // `<br />` line break, so a second newline would open a blank line. The shared
    // `_rt_diag_leading_newline` byte lets `__rt_diag_write` drop it for display_errors=stderr,
    // where php-src writes the diagnostic without the leading newline.
    if !html {
        emit_user_error_leading_newline(ctx);
    }
    if let Some(category) = internal_category {
        emit_user_error_category_bytes(ctx, category, html);
    } else { emit_user_error_category(ctx, level_reg, html); }
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.load_string_value_to_regs(message, "x1", "x2")?,
        Arch::X86_64 => ctx.load_string_value_to_regs(message, "rdi", "rsi")?,
    }
    abi::emit_call_label(ctx.emitter, "__rt_diag_write");
    emit_user_error_fragment(ctx, if html { b" in <b>" as &[u8] } else { b" in " });
    match site {
        TriggerSite::Operands { file, .. } => match ctx.emitter.target.arch {
            Arch::AArch64 => ctx.load_string_value_to_regs(file, "x1", "x2")?,
            Arch::X86_64 => ctx.load_string_value_to_regs(file, "rdi", "rsi")?,
        },
        TriggerSite::Caller => {
            // `__rt_diag_write` takes (pointer, length) in the target's diagnostic ABI
            // registers: x1/x2 on AArch64, rdi/rsi on x86_64. Do not use the string-result
            // pair here: rax/rdx on x86_64 would hand the writer the caller's stale
            // registers and print an empty diagnostic filename.
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    abi::emit_load_symbol_to_reg(ctx.emitter, "x1", "_php_diagnostic_file", 0);
                    abi::emit_load_symbol_to_reg(ctx.emitter, "x2", "_php_diagnostic_file_len", 0);
                }
                Arch::X86_64 => {
                    abi::emit_load_symbol_to_reg(ctx.emitter, "rdi", "_php_diagnostic_file", 0);
                    abi::emit_load_symbol_to_reg(ctx.emitter, "rsi", "_php_diagnostic_file_len", 0);
                }
            }
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_diag_write");
    emit_user_error_fragment(ctx, if html { b"</b> on line <b>" as &[u8] } else { b" on line " });
    match site {
        TriggerSite::Operands { line, .. } => load_integer_operand(ctx, line)?,
        TriggerSite::Caller => {
            abi::emit_load_symbol_to_reg(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                "_php_diagnostic_line",
                0,
            );
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_itoa");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {}
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the formatted line-number pointer to the diagnostic helper
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the formatted line-number length to the diagnostic helper
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_diag_write");
    emit_user_error_fragment(ctx, if html { b"</b><br />\n" as &[u8] } else { b"\n" });
    ctx.emitter.label(&skip_output);
    load_integer_operand(ctx, level)?;
    let level_reg = abi::int_result_reg(ctx.emitter);
    emit_exit_if_user_error(ctx, level_reg);
    emit_bool_result(ctx, true);
    Ok(())
}

/// Records one default-path user error for `error_get_last()`.
///
/// php-src's `php_error_cb` stores the last error before it consults `error_reporting` or
/// `@`, so this runs ahead of the reporting mask. The six values travel through the
/// temporary stack because loading a later operand may reuse an earlier argument register.
fn emit_record_last_error(
    ctx: &mut FunctionContext<'_>,
    message: ValueId,
    level: ValueId,
    site: TriggerSite,
) -> Result<()> {
    let (ptr, len) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    let result = abi::int_result_reg(ctx.emitter);
    load_integer_operand(ctx, level)?;
    abi::emit_push_reg(ctx.emitter, result);
    ctx.load_string_value_to_regs(message, ptr, len)?;
    abi::emit_push_reg(ctx.emitter, ptr);
    abi::emit_push_reg(ctx.emitter, len);
    match site {
        TriggerSite::Operands { file, .. } => ctx.load_string_value_to_regs(file, ptr, len)?,
        TriggerSite::Caller => {
            abi::emit_load_symbol_to_reg(ctx.emitter, ptr, "_php_diagnostic_file", 0);
            abi::emit_load_symbol_to_reg(ctx.emitter, len, "_php_diagnostic_file_len", 0);
        }
    }
    abi::emit_push_reg(ctx.emitter, ptr);
    abi::emit_push_reg(ctx.emitter, len);
    match site {
        TriggerSite::Operands { line, .. } => load_integer_operand(ctx, line)?,
        TriggerSite::Caller => {
            abi::emit_load_symbol_to_reg(ctx.emitter, result, "_php_diagnostic_line", 0);
        }
    }
    let target = ctx.emitter.target;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 5), result);
    for index in (0..5).rev() {
        abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, index));
    }
    abi::emit_call_label(ctx.emitter, "__rt_last_error_record");
    Ok(())
}

/// Writes one diagnostic category, using PHP's HTML markup when `html_errors` is on.
fn emit_user_error_category_bytes(ctx: &mut FunctionContext<'_>, category: &[u8], html: bool) {
    let bytes = if html {
        match category {
            b"\nFatal error: " | b"Fatal error: " => b"<br />\n<b>Fatal error</b>:  " as &[u8],
            b"\nWarning: " | b"Warning: " => b"<br />\n<b>Warning</b>:  " as &[u8],
            b"\nDeprecated: " | b"Deprecated: " => b"<br />\n<b>Deprecated</b>:  " as &[u8],
            b"\nNotice: " | b"Notice: " => b"<br />\n<b>Notice</b>:  " as &[u8],
            _ => category,
        }
    } else {
        category
    };
    emit_user_error_fragment(ctx, bytes);
}

/// Writes the PHP diagnostic category selected by one validated user-error level.
fn emit_user_error_category(ctx: &mut FunctionContext<'_>, level_reg: &str, html: bool) {
    let warning = ctx.next_label("trigger_error_category_warning");
    let deprecated = ctx.next_label("trigger_error_category_deprecated");
    let notice = ctx.next_label("trigger_error_category_notice");
    let done = ctx.next_label("trigger_error_category_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {level_reg}, #{E_USER_ERROR}"));     // select Fatal error for E_USER_ERROR
            ctx.emitter.instruction(&format!("b.ne {warning}"));                // inspect the remaining nonfatal categories
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {level_reg}, {E_USER_ERROR}"));      // select Fatal error for E_USER_ERROR
            ctx.emitter.instruction(&format!("jne {warning}"));                 // inspect the remaining nonfatal categories
        }
    }
    emit_user_error_category_bytes(ctx, b"Fatal error: ", html);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&warning);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {level_reg}, #{E_USER_WARNING}"));   // select Warning for E_USER_WARNING
            ctx.emitter.instruction(&format!("b.ne {deprecated}"));             // inspect deprecation and notice categories next
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {level_reg}, {E_USER_WARNING}"));    // select Warning for E_USER_WARNING
            ctx.emitter.instruction(&format!("jne {deprecated}"));              // inspect deprecation and notice categories next
        }
    }
    emit_user_error_category_bytes(ctx, b"Warning: ", html);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&deprecated);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {level_reg}, #{E_USER_DEPRECATED}")); // select Deprecated for E_USER_DEPRECATED
            ctx.emitter.instruction(&format!("b.ne {notice}"));                 // the only remaining validated level is E_USER_NOTICE
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {level_reg}, {E_USER_DEPRECATED}")); // select Deprecated for E_USER_DEPRECATED
            ctx.emitter.instruction(&format!("jne {notice}"));                  // the only remaining validated level is E_USER_NOTICE
        }
    }
    emit_user_error_category_bytes(ctx, b"Deprecated: ", html);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&notice);
    emit_user_error_category_bytes(ctx, b"Notice: ", html);
    ctx.emitter.label(&done);
}

/// Writes one static fragment through the suppressible PHP diagnostic channel.
fn emit_user_error_fragment(ctx: &mut FunctionContext<'_>, bytes: &[u8]) {
    let (label, len) = ctx.data.add_string(bytes);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rdi", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", len as i64);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_diag_write");
}

/// Writes the shared diagnostic leading newline that `__rt_diag_write` omits on stderr.
fn emit_user_error_leading_newline(ctx: &mut FunctionContext<'_>) {
    let (ptr, len) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    abi::emit_symbol_address(ctx.emitter, ptr, "_rt_diag_leading_newline");
    abi::emit_load_int_immediate(ctx.emitter, len, 1);
    abi::emit_call_label(ctx.emitter, "__rt_diag_write");
}

/// Exits with PHP's fatal status when the unhandled level is E_USER_ERROR.
fn emit_exit_if_user_error(ctx: &mut FunctionContext<'_>, level_reg: &str) {
    let done = ctx.next_label("trigger_error_nonfatal");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {level_reg}, #{E_USER_ERROR}"));     // distinguish the fatal user-error category
            ctx.emitter.instruction(&format!("b.ne {done}"));                   // notices, warnings, and deprecations remain nonfatal
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {level_reg}, {E_USER_ERROR}"));      // distinguish the fatal user-error category
            ctx.emitter.instruction(&format!("jne {done}"));                    // notices, warnings, and deprecations remain nonfatal
        }
    }
    abi::emit_exit(ctx.emitter, 255);
    ctx.emitter.label(&done);
}

/// Branches when a register is zero on the active target.
fn emit_branch_if_zero(ctx: &mut FunctionContext<'_>, reg: &str, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("cbz {reg}, {label}")), // branch when the selected handler pointer is null
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {reg}, {reg}"));             // set flags from the selected handler pointer
            ctx.emitter.instruction(&format!("jz {label}"));                    // branch when the selected handler pointer is null
        }
    }
}

/// Branches when a register is nonzero on the active target.
fn emit_branch_if_nonzero(ctx: &mut FunctionContext<'_>, reg: &str, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("cbnz {reg}, {label}")), // branch when the selected handler pointer is present
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {reg}, {reg}"));             // set flags from the selected handler pointer
            ctx.emitter.instruction(&format!("jnz {label}"));                   // branch when the selected handler pointer is present
        }
    }
}

/// Branches when two integer masks have no common enabled bit.
fn emit_branch_if_no_mask_overlap(
    ctx: &mut FunctionContext<'_>,
    lhs_reg: &str,
    rhs_reg: &str,
    label: &str,
) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx
            .emitter
            .instruction(&format!("tst {lhs_reg}, {rhs_reg}")),
        Arch::X86_64 => ctx
            .emitter
            .instruction(&format!("test {lhs_reg}, {rhs_reg}")),
    }
    ctx.emitter.instruction(&format!(                                           // branch when the two error masks do not overlap
        "{} {label}", match ctx.emitter.target.arch {
        Arch::AArch64 => "b.eq",
        Arch::X86_64 => "jz",
    }));
}

/// Returns the unconditional branch mnemonic for the active target.
fn branch_instruction(ctx: &FunctionContext<'_>, label: &str) -> String {
    match ctx.emitter.target.arch {
        Arch::AArch64 => format!("b {label}"),
        Arch::X86_64 => format!("jmp {label}"),
    }
}

#[cfg(test)]
mod tests {
    use super::deprecated_once_symbol;
    use crate::span::Span;

    /// Distinct declaration sites always produce distinct once-flag symbols.
    #[test]
    fn deprecated_once_symbols_are_structurally_unique() {
        let first = Span::new_in_source(4, 9, 1);
        let second = Span::new_in_source(4, 9, 2);
        let third = Span::new_in_source(5, 9, 1);
        let fourth = Span::new_in_source(4, 10, 1);
        let symbols = [
            deprecated_once_symbol(Some(first)),
            deprecated_once_symbol(Some(second)),
            deprecated_once_symbol(Some(third)),
            deprecated_once_symbol(Some(fourth)),
        ];
        let unique: std::collections::HashSet<&String> = symbols.iter().collect();
        assert_eq!(unique.len(), symbols.len());
        assert_eq!(
            deprecated_once_symbol(Some(first)),
            deprecated_once_symbol(Some(first))
        );
    }
}
