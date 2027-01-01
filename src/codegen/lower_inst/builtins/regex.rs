//! Purpose:
//! Lowers simple PCRE-style regex builtins for the EIR backend.
//! Bridges already-evaluated EIR operands to the shared target-aware regex runtime helpers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::lower_language_construct_call()`.
//!
//! Key details:
//! - `preg_match()` and `preg_match_all()` captures support raw locals and local
//!   reference cells. `preg_match_all()` also accepts `PREG_PATTERN_ORDER`,
//!   `PREG_SET_ORDER`, `PREG_OFFSET_CAPTURE`, and `PREG_UNMATCHED_AS_NULL`.
//! - `preg_match()` with `$flags` / `$offset`, and `preg_match_all()` with `$offset`,
//!   lower through `regex_match_window`.
//! - `preg_match()` returns PHP `int|false`. The runtime uses `-1` for an invalid
//!   pattern or the removed `/e` modifier; that path leaves `$matches` untouched.
//! - Every `preg_replace_callback()` callback uses the descriptor ABI adapter, including
//!   literal names whose PHP array parameter has boxed storage.
//! - `preg_split()` forces boxed Mixed element slots so dynamic flags cannot mismatch layout.
//! - Every call clears and then updates the `preg_last_error()` state (`regex_errors`).

use crate::codegen::platform::Arch;
use crate::codegen::{abi, callable_descriptor};
use crate::codegen::{CodegenIrError, Result};
use crate::codegen_support::DeferredCallbackWrapper;
use crate::ir::{Immediate, Instruction, LocalSlotId, Op, ValueDef, ValueId};
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use super::super::callables;

const PREG_SPLIT_FORCE_MIXED_RESULT: i64 = 1 << 30;
const PREG_MATCH_ALL_SUPPORTED_FLAGS: i64 = 1 | 2 | 256 | 512;

/// Lowers `preg_match(pattern, subject, &$matches?, flags?, offset?)` through the regex helpers.
pub(crate) fn lower_preg_match(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_match", 2, 5)?;
    super::regex_errors::emit_clear_error(ctx);
    if inst.operands.len() > 3 {
        return super::regex_match_window::lower_preg_match_extended(ctx, inst);
    }
    let pattern = super::expect_operand(inst, 0)?;
    let subject = super::expect_operand(inst, 1)?;
    let matches_slot = inst
        .operands
        .get(2)
        .copied()
        .map(|value| matches_local_slot(ctx, value))
        .transpose()?;
    load_pattern_and_subject(ctx, pattern, subject)?;
    if let Some(slot) = matches_slot {
        abi::emit_call_label(ctx.emitter, "__rt_preg_match_capture");
        super::regex_errors::emit_fold_exec_error_into_count(ctx);
        super::regex_errors::emit_push_last_error(ctx);
        store_matches_array_on_success(ctx, slot, &PhpType::Array(Box::new(PhpType::Str)))?;
        super::regex_errors::emit_pop_last_error(ctx);
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_preg_match");
        super::regex_errors::emit_fold_exec_error_into_count(ctx);
    }
    box_count_or_false(ctx)?;
    super::store_if_result(ctx, inst)
}

/// Lowers `preg_match_all(pattern, subject, &$matches?, flags?, offset?)` through the regex helpers.
pub(crate) fn lower_preg_match_all(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_match_all", 2, 5)?;
    super::regex_errors::emit_clear_error(ctx);
    let pattern = super::expect_operand(inst, 0)?;
    let subject = super::expect_operand(inst, 1)?;
    let matches_slot = inst
        .operands
        .get(2)
        .copied()
        .map(|value| optional_matches_local_slot(ctx, value))
        .transpose()?
        .flatten();
    let flags = inst.operands.get(3).copied();
    let offset = inst.operands.get(4).copied();
    let casts = super::regex_match_window::precast_int_args(ctx, flags, offset)?;
    load_pattern_and_subject(ctx, pattern, subject)?;
    super::regex_match_window::load_flags(ctx, flags, &casts)?;
    emit_preg_match_all_flag_guard(ctx);
    if let Some(slot) = matches_slot {
        super::regex_match_window::load_offset_arg(ctx, offset, &casts)?;
        abi::emit_call_label(ctx.emitter, "__rt_preg_match_all_capture");
        super::regex_errors::emit_fold_exec_error_into_count(ctx);
        super::regex_errors::emit_push_last_error(ctx);
        let boxed = PhpType::Array(Box::new(PhpType::Mixed));
        if flags.is_none() && offset.is_none() && !destination_holds_boxed_cells(ctx, slot, &boxed)? {
            // The three-operand form is `crate::builtins::preg_capture_output_type()`'s typed
            // PATTERN_ORDER matrix: every row is a list of strings.
            let rows = PhpType::Array(Box::new(PhpType::Str));
            emit_unbox_capture_matrix(ctx, &rows);
            store_matches_array_on_success(ctx, slot, &PhpType::Array(Box::new(rows)))?;
        } else {
            store_matches_array_on_success(ctx, slot, &boxed)?;
        }
        super::regex_errors::emit_pop_last_error(ctx);
    } else if offset.is_some() {
        // The count-only helper has no start offset: count through the capture helper.
        super::regex_match_window::load_offset_arg(ctx, offset, &casts)?;
        abi::emit_call_label(ctx.emitter, "__rt_preg_match_all_capture");
        super::regex_errors::emit_fold_exec_error_into_count(ctx);
        super::regex_match_window::discard_matches_array(ctx);
    } else {
        lower_preg_match_all_count(ctx);
        super::regex_errors::emit_fold_exec_error_into_count(ctx);
    }
    box_count_or_false(ctx)?;
    super::store_if_result(ctx, inst)
}

/// Raises PHP's `ValueError` when `preg_match_all()` receives a non-`PREG_*` flag set.
///
/// php-src rejects unknown bits and the conflicting `PREG_PATTERN_ORDER | PREG_SET_ORDER`
/// pair before running the regex. The lowering checks the materialized flags register
/// in place so both the count-only and capture paths share one rule.
fn emit_preg_match_all_flag_guard(ctx: &mut FunctionContext<'_>) {
    let invalid = ctx.next_label("preg_match_all_flags_invalid");
    let done = ctx.next_label("preg_match_all_flags_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x10", PREG_MATCH_ALL_SUPPORTED_FLAGS);
            ctx.emitter.instruction("bic x9, x5, x10");                         // isolate bits outside the PREG_* set
            ctx.emitter.instruction(&format!("cbnz x9, {}", invalid));          // unknown bits are a ValueError
            ctx.emitter.instruction("and x9, x5, #3");                          // isolate the two order-mode bits
            ctx.emitter.instruction("cmp x9, #3");                              // both order modes together are invalid
            ctx.emitter.instruction(&format!("b.eq {}", invalid));              // raise the same ValueError
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "r10", PREG_MATCH_ALL_SUPPORTED_FLAGS);
            ctx.emitter.instruction("not r10");                                 // invert the allowed mask
            ctx.emitter.instruction("mov r9, r8");                              // copy the flags before masking
            ctx.emitter.instruction("and r9, r10");                             // isolate bits outside the PREG_* set
            ctx.emitter.instruction(&format!("jnz {}", invalid));               // unknown bits are a ValueError
            ctx.emitter.instruction("mov r9, r8");                              // copy the flags before inspecting the order bits
            ctx.emitter.instruction("and r9, 3");                               // isolate the two order-mode bits
            ctx.emitter.instruction("cmp r9, 3");                               // both order modes together are invalid
            ctx.emitter.instruction(&format!("je {}", invalid));                // raise the same ValueError
        }
    }
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&invalid);
    crate::codegen::lower_inst::exceptions::emit_value_error(
        ctx,
        "preg_match_all(): Argument #4 ($flags) must be a PREG_* constant",
    );
    ctx.emitter.label(&done);
}

/// Validates count-only flags without changing the count helper's existing ABI.
fn lower_preg_match_all_count(ctx: &mut FunctionContext<'_>) {
    let invalid = ctx.next_label("preg_match_all_count_invalid");
    let done = ctx.next_label("preg_match_all_count_done");
    let unsupported = !PREG_MATCH_ALL_SUPPORTED_FLAGS;
    // -- reject unsupported flags and conflicting order modes --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x9", PREG_MATCH_ALL_SUPPORTED_FLAGS);
            ctx.emitter.instruction("bic x9, x5, x9");                          // isolate unsupported bits without changing string arguments
            ctx.emitter.instruction(&format!("cbnz x9, {}", invalid));          // unsupported bits return zero without executing the regex
            ctx.emitter.instruction("and x9, x5, #3");                          // isolate the mutually exclusive order modes
            ctx.emitter.instruction("cmp x9, #3");                              // both order bits together are invalid
            ctx.emitter.instruction(&format!("b.eq {}", invalid));              // conflicting order modes return zero
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r9, r8");                              // copy flags without changing string arguments
            ctx.emitter.instruction(&format!("and r9, {}", unsupported));       // isolate unsupported flag bits
            ctx.emitter.instruction(&format!("jnz {}", invalid));               // unsupported bits return zero without executing the regex
            ctx.emitter.instruction("mov r9, r8");                              // copy flags before inspecting their order mode
            ctx.emitter.instruction("and r9, 3");                               // isolate the mutually exclusive order modes
            ctx.emitter.instruction("cmp r9, 3");                               // both order bits together are invalid
            ctx.emitter.instruction(&format!("je {}", invalid));                // conflicting order modes return zero
        }
    }
    // -- count only after validation, otherwise return the shared fail-closed result --
    abi::emit_call_label(ctx.emitter, "__rt_preg_match_all");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("b {}", done));                    // keep the valid regex count
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("jmp {}", done));                  // keep the valid regex count
        }
    }
    ctx.emitter.label(&invalid);
    let result = match ctx.emitter.target.arch {
        Arch::AArch64 => "x0",
        Arch::X86_64 => "rax",
    };
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    ctx.emitter.label(&done);
}

/// Lowers `preg_replace(pattern, replacement, subject)` through the regex replacement helper.
pub(crate) fn lower_preg_replace(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count(inst, "preg_replace", 3)?;
    super::regex_errors::emit_clear_error(ctx);
    let pattern = super::expect_operand(inst, 0)?;
    let replacement = super::expect_operand(inst, 1)?;
    let subject = super::expect_operand(inst, 2)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_args(ctx, &[
                (pattern, "x1", "x2", "preg_replace pattern"),
                (replacement, "x3", "x4", "preg_replace replacement"),
                (subject, "x5", "x6", "preg_replace subject"),
            ])?;
        }
        Arch::X86_64 => {
            load_string_args(ctx, &[
                (pattern, "rdi", "rsi", "preg_replace pattern"),
                (replacement, "rdx", "rcx", "preg_replace replacement"),
                (subject, "r8", "r9", "preg_replace subject"),
            ])?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_replace");
    super::regex_errors::finish_replacement_result(ctx);
    super::store_if_result(ctx, inst)
}

/// Lowers `preg_replace_callback(pattern, callback, subject)` through the descriptor callback adapter.
pub(crate) fn lower_preg_replace_callback(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "preg_replace_callback", 3)?;
    super::regex_errors::emit_clear_error(ctx);
    let pattern = super::expect_operand(inst, 0)?;
    let callback = super::expect_operand(inst, 1)?;
    let subject = super::expect_operand(inst, 2)?;
    let callback_target = preg_replace_callback_target(ctx, callback)?;
    let env_bytes = callback_target.reserve_env(
        ctx,
        super::super::instruction_strict_php_profile(inst),
    )?;
    // `[$obj, 'method']` and a runtime string name allocate a descriptor this
    // call owns. The helper's setjmp records the cleanup chain as it stands on
    // entry, so the record has to be published first: the helper's own rethrow
    // stops at that record, and the caller's handler then releases it.
    let owned_descriptor = env_bytes != 0 && callback_target.env.releases_descriptor();
    if owned_descriptor {
        let owner = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_temporary_stack_address(ctx.emitter, owner, 0);
        abi::emit_push_call_operand_owner(ctx.emitter, owner, true);
    }
    let env_offset = if owned_descriptor {
        abi::CALL_OPERAND_OWNER_RECORD_BYTES
    } else {
        0
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // Materialize a boxed/union subject first: scalar coercion uses scratch
            // registers that would otherwise clobber the already-loaded pattern.
            load_string_args(ctx, &[
                (subject, "x5", "x6", "preg_replace_callback subject"),
                (pattern, "x1", "x2", "preg_replace_callback pattern"),
            ])?;
            abi::emit_symbol_address(ctx.emitter, "x3", &callback_target.entry_label);
            load_static_callback_env_arg(ctx, "x4", env_bytes, env_offset);
        }
        Arch::X86_64 => {
            load_string_args(ctx, &[
                (subject, "r8", "r9", "preg_replace_callback subject"),
                (pattern, "rdi", "rsi", "preg_replace_callback pattern"),
            ])?;
            abi::emit_symbol_address(ctx.emitter, "rdx", &callback_target.entry_label);
            load_static_callback_env_arg(ctx, "rcx", env_bytes, env_offset);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_replace_callback");
    if owned_descriptor {
        abi::emit_pop_call_operand_owner(ctx.emitter);
    }
    callback_target.release_env(ctx, env_bytes);
    super::regex_errors::finish_replacement_result(ctx);
    super::store_if_result(ctx, inst)
}

/// Runtime callback target passed to `__rt_preg_replace_callback`.
struct PregReplaceCallbackTarget {
    entry_label: String,
    env: PregReplaceCallbackEnv,
}

impl PregReplaceCallbackTarget {
    /// Reserves any callback environment required by the regex callback runtime.
    fn reserve_env(
        &self,
        ctx: &mut FunctionContext<'_>,
        strict_php: bool,
    ) -> Result<usize> {
        self.env.reserve(ctx, strict_php)
    }

    /// Releases any reserved callback environment while preserving the regex result.
    fn release_env(&self, ctx: &mut FunctionContext<'_>, env_bytes: usize) {
        self.env.release(ctx, env_bytes);
    }
}

/// Descriptor environment source used by the regex callback wrapper.
enum PregReplaceCallbackEnv {
    Descriptor(ValueId),
    RuntimeString(ValueId),
    CallableArray {
        callable: ValueId,
        instance_only: bool,
    },
}

impl PregReplaceCallbackEnv {
    /// Reserves the stack environment expected by the deferred regex callback wrapper.
    fn reserve(&self, ctx: &mut FunctionContext<'_>, strict_php: bool) -> Result<usize> {
        match self {
            Self::Descriptor(callback) => reserve_descriptor_callback_env(ctx, *callback),
            Self::RuntimeString(callback) => {
                reserve_runtime_string_descriptor_callback_env(ctx, *callback, strict_php)
            }
            Self::CallableArray {
                callable,
                instance_only,
                ..
            } => reserve_callable_array_descriptor_callback_env(ctx, *callable, *instance_only),
        }
    }

    /// Releases a descriptor environment only when this target owns the descriptor.
    fn release(&self, ctx: &mut FunctionContext<'_>, env_bytes: usize) {
        if env_bytes == 0 {
            return;
        }
        if self.releases_descriptor() {
            release_descriptor_callback_env_preserving_result(ctx, env_bytes);
        } else {
            abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
        }
    }

    /// Returns true when the environment owns a descriptor pointer that must be released.
    fn releases_descriptor(&self) -> bool {
        matches!(self, Self::RuntimeString(_) | Self::CallableArray { .. })
    }
}

/// Resolves a regex replacement callback to a runtime callback entry and optional environment.
fn preg_replace_callback_target(
    ctx: &mut FunctionContext<'_>,
    callback: ValueId,
) -> Result<PregReplaceCallbackTarget> {
    let callback_ty = ctx.raw_value_php_type(callback)?;
    let callback_codegen_ty = callback_ty.codegen_repr();
    match callback_codegen_ty {
        PhpType::Str => {
            return Ok(PregReplaceCallbackTarget {
                entry_label: emit_descriptor_callback_wrapper(ctx),
                env: PregReplaceCallbackEnv::RuntimeString(callback),
            });
        }
        PhpType::Callable => {
            return Ok(PregReplaceCallbackTarget {
                entry_label: emit_descriptor_callback_wrapper(ctx),
                env: PregReplaceCallbackEnv::Descriptor(callback),
            });
        }
        PhpType::Array(elem) if elem.codegen_repr() == PhpType::Mixed => {
            return Ok(PregReplaceCallbackTarget {
                entry_label: emit_descriptor_callback_wrapper(ctx),
                env: PregReplaceCallbackEnv::CallableArray {
                    callable: callback,
                    instance_only: true,
                },
            });
        }
        PhpType::Array(elem) if elem.codegen_repr() == PhpType::Str => {
            return Ok(PregReplaceCallbackTarget {
                entry_label: emit_descriptor_callback_wrapper(ctx),
                env: PregReplaceCallbackEnv::CallableArray {
                    callable: callback,
                    instance_only: false,
                },
            });
        }
        _ => {}
    }
    let value_ref = ctx
        .function
        .value(callback)
        .ok_or_else(|| CodegenIrError::missing_entry("value", callback.as_raw()))?;
    let source_op = value_source_instruction(ctx, callback)?
        .map(|inst| format!("{:?}", inst.op))
        .unwrap_or_else(|| "non-instruction".to_string());
    Err(CodegenIrError::unsupported(format!(
        "preg_replace_callback callback with unsupported EIR type {:?} (raw {:?}, ir {:?}, source {})",
        ctx.value_php_type(callback)?,
        callback_ty,
        value_ref.ir_type,
        source_op
    )))
}

/// Emits a descriptor callback wrapper that adapts regex matches to callable descriptors.
///
/// The wrapper is emitted out of line, after all other text, so the caller stays contiguous
/// in its own section instead of continuing inside the wrapper's.
fn emit_descriptor_callback_wrapper(ctx: &mut FunctionContext<'_>) -> String {
    let wrapper_label = ctx.next_global_label("preg_replace_descriptor_callback_wrapper");
    let wrapper = DeferredCallbackWrapper {
        label: wrapper_label.clone(),
        visible_arg_types: vec![preg_matches_type()],
        target_visible_arg_types: None,
        capture_types: Vec::new(),
        descriptor_prefix_types: Vec::new(),
        descriptor_return_type: Some(PhpType::Str),
        invocation_scope_class_id: ctx.callable_callback_scope(),
    };
    // Out of line: spliced here, the wrapper's `label_global` opened its own ELF section in the
    // middle of the caller, and `--debug-info` then failed to assemble any function using
    // `preg_replace_callback` on Linux. See `Emitter::begin_out_of_line`.
    let scope = ctx.emitter.begin_out_of_line();
    crate::codegen::emit_callback_wrapper(ctx.emitter, &wrapper);
    ctx.emitter.end_out_of_line(scope);
    wrapper_label
}

/// Reserves a one-slot callback environment containing the callable descriptor.
fn reserve_descriptor_callback_env(
    ctx: &mut FunctionContext<'_>,
    callback: ValueId,
) -> Result<usize> {
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    let callback_ty = ctx.load_value_to_result(callback)?;
    if callback_ty.codegen_repr() != PhpType::Callable {
        return Err(CodegenIrError::invalid_module(format!(
            "preg_replace_callback descriptor operand has PHP type {:?}",
            callback_ty
        )));
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("str x0, [sp]");                            // store the runtime callable descriptor for the regex callback wrapper
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                // store the runtime callable descriptor for the regex callback wrapper
        }
    }
    Ok(16)
}

/// Reserves a one-slot callback environment containing a runtime string descriptor.
fn reserve_runtime_string_descriptor_callback_env(
    ctx: &mut FunctionContext<'_>,
    callable: ValueId,
    strict_php: bool,
) -> Result<usize> {
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    let descriptor_reg = abi::int_result_reg(ctx.emitter).to_string();
    callables::emit_runtime_string_descriptor_value(
        ctx,
        callable,
        &descriptor_reg,
        "preg_replace_callback",
        strict_php,
    )?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("str {descriptor_reg}, [sp]"));           // store the runtime string descriptor for the regex callback wrapper
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("mov QWORD PTR [rsp], {descriptor_reg}"));
            // store the runtime string descriptor for the regex callback wrapper
        }
    }
    Ok(16)
}

/// Reserves a one-slot callback environment containing a callable-array descriptor.
fn reserve_callable_array_descriptor_callback_env(
    ctx: &mut FunctionContext<'_>,
    callable: ValueId,
    instance_only: bool,
) -> Result<usize> {
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    if instance_only {
        callables::emit_runtime_mixed_instance_callable_array_descriptor_value(
            ctx,
            callable,
            "preg_replace_callback",
        )?;
    } else {
        callables::emit_runtime_callable_array_descriptor_value(
            ctx,
            callable,
            "preg_replace_callback",
        )?;
    }
    let descriptor_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("str {descriptor_reg}, [sp]"));           // store the callable-array descriptor for the regex callback wrapper
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("mov QWORD PTR [rsp], {descriptor_reg}"));
            // store the callable-array descriptor for the regex callback wrapper
        }
    }
    Ok(16)
}

/// Releases an owned descriptor env while preserving the boxed Mixed result.
fn release_descriptor_callback_env_preserving_result(
    ctx: &mut FunctionContext<'_>,
    env_bytes: usize,
) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 16);
    callable_descriptor::emit_release_current_descriptor(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
}

/// Loads the callback environment pointer expected by the regex runtime.
///
/// `slot_offset` is the descriptor slot's distance from the stack pointer after
/// an owner record has been pushed above it. A zero `env_bytes` passes null.
fn load_static_callback_env_arg(
    ctx: &mut FunctionContext<'_>,
    env_reg: &str,
    env_bytes: usize,
    slot_offset: usize,
) {
    if env_bytes == 0 {
        abi::emit_load_int_immediate(ctx.emitter, env_reg, 0);
    } else {
        abi::emit_temporary_stack_address(ctx.emitter, env_reg, slot_offset);
    }
}

/// Returns the matches array type passed to preg replacement callbacks.
fn preg_matches_type() -> PhpType {
    PhpType::Array(Box::new(PhpType::Str))
}

/// Lowers `preg_split(pattern, subject, limit?, flags?)` through the regex split helper.
pub(crate) fn lower_preg_split(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_split", 2, 4)?;
    super::regex_errors::emit_clear_error(ctx);
    let pattern = super::expect_operand(inst, 0)?;
    let subject = super::expect_operand(inst, 1)?;
    let limit = inst.operands.get(2).copied();
    let flags = inst.operands.get(3).copied();
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // Materialize a boxed/union subject first: scalar coercion uses scratch
            // registers that would otherwise clobber the already-loaded pattern.
            load_string_args(ctx, &[
                (subject, "x3", "x4", "preg_split subject"),
                (pattern, "x1", "x2", "preg_split pattern"),
            ])?;
            load_limit_arg(ctx, limit, "x5")?;
            load_flags_arg(ctx, flags, "x6")?;
            ctx.emitter
                .instruction(&format!("orr x6, x6, #{}", PREG_SPLIT_FORCE_MIXED_RESULT));
            // force boxed-Mixed split slots for EIR result layout
        }
        Arch::X86_64 => {
            load_string_args(ctx, &[
                (subject, "rdx", "rcx", "preg_split subject"),
                (pattern, "rdi", "rsi", "preg_split pattern"),
            ])?;
            load_limit_arg(ctx, limit, "r8")?;
            load_flags_arg(ctx, flags, "r9")?;
            ctx.emitter
                .instruction(&format!("or r9, {}", PREG_SPLIT_FORCE_MIXED_RESULT));
            // force boxed-Mixed split slots for EIR result layout
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_split");
    box_split_or_false(ctx)?;
    super::store_if_result(ctx, inst)
}

/// Loads pattern and subject string operands into the regex runtime ABI registers.
pub(super) fn load_pattern_and_subject(
    ctx: &mut FunctionContext<'_>,
    pattern: ValueId,
    subject: ValueId,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // Materialize a boxed/union subject first: scalar coercion uses scratch
            // registers that would otherwise clobber the already-loaded pattern.
            load_string_args(ctx, &[
                (subject, "x3", "x4", "preg subject"),
                (pattern, "x1", "x2", "preg pattern"),
            ])
        }
        Arch::X86_64 => {
            load_string_args(ctx, &[
                (subject, "rdx", "rcx", "preg subject"),
                (pattern, "rdi", "rsi", "preg pattern"),
            ])
        }
    }
}

/// Returns the local slot represented by a `preg_match_all()` `$matches` operand.
///
/// Named-argument lowering may materialize the default empty array when `$matches`
/// was omitted. Only that empty allocation is count-only; unsupported global,
/// static or other non-local storage must never silently discard capture output.
pub(super) fn optional_matches_local_slot(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<LocalSlotId>> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Err(CodegenIrError::unsupported(
            "preg_match_all(): non-local $matches destinations are not supported",
        ));
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    if !matches!(inst_ref.op, Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue) {
        if inst_ref.op == Op::ConstNull
            || (inst_ref.op == Op::ArrayNew
                && inst_ref.immediate == Some(Immediate::Capacity(0)))
        {
            return Ok(None);
        }
        return Err(CodegenIrError::unsupported(
            "preg_match_all(): non-local $matches destinations are not supported",
        ));
    }
    let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate else {
        return Err(CodegenIrError::invalid_module(
            "preg_match_all matches load missing local slot",
        ));
    };
    Ok(Some(slot))
}
/// Returns the local slot represented by a `preg_match()` `$matches` operand.
fn matches_local_slot(ctx: &FunctionContext<'_>, value: ValueId) -> Result<LocalSlotId> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Err(CodegenIrError::unsupported(
            "preg_match matches argument that is not a local load",
        ));
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    if !matches!(inst_ref.op, Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue) {
        return Err(CodegenIrError::unsupported(
            "preg_match matches argument that is not a local variable",
        ));
    }
    let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate else {
        return Err(CodegenIrError::invalid_module(
            "preg_match matches load missing local slot",
        ));
    };
    Ok(slot)
}

/// Boxes the count returned by `preg_match`/`preg_match_all` as PHP `int|false`.
///
/// The runtime returns `-1` when compilation or flag validation fails, and when
/// `preg_match()` sees the removed `/e` modifier; that records `PREG_INTERNAL_ERROR`.
/// The call's own match error (backtrack limit, malformed UTF-8), folded into the count as
/// `MATCH_ERROR_COUNT` before `$matches` was written, also yields `false`; so does the
/// capture helper's out-of-range `$offset`, which returns that same `-2` after recording
/// `PREG_INTERNAL_ERROR` itself.
/// The EIR result is a union, so its representation is a Mixed cell and the raw
/// count must be boxed before storage.
pub(super) fn box_count_or_false(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let invalid_label = ctx.next_label("preg_count_invalid");
    let false_label = ctx.next_label("preg_count_false");
    let done_label = ctx.next_label("preg_count_done");
    let error_count = super::regex_errors::MATCH_ERROR_COUNT;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmn x0, #1");                              // compare the count against the failure sentinel
            ctx.emitter.instruction(&format!("b.eq {invalid_label}"));          // -1 is an invalid pattern
            ctx.emitter.instruction(&format!("cmn x0, #{}", -error_count));     // did the call's own match fail?
            ctx.emitter.instruction(&format!("b.eq {false_label}"));            // a match error boxes PHP false
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, -1");                             // compare the count against the failure sentinel
            ctx.emitter.instruction(&format!("je {invalid_label}"));            // -1 is an invalid pattern
            ctx.emitter.instruction(&format!("cmp rax, {error_count}"));        // did the call's own match fail?
            ctx.emitter.instruction(&format!("je {false_label}"));              // a match error boxes PHP false
        }
    }
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&invalid_label);
    super::regex_errors::emit_record_internal_error(ctx);
    ctx.emitter.label(&false_label);
    emit_box_false(ctx);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Boxes PHP `false` as the call's Mixed result.
fn emit_box_false(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #3");                              // runtime tag 3 = boolean
            ctx.emitter.instruction("mov x1, #0");                              // bool(false) payload
            ctx.emitter.instruction("mov x2, #0");                              // bool has no high payload word
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, 3");                              // runtime tag 3 = boolean
            ctx.emitter.instruction("xor edi, edi");                            // bool(false) payload
            ctx.emitter.instruction("xor esi, esi");                            // bool has no high payload word
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
}

/// Boxes the `preg_split` array result as PHP `array|false`.
///
/// The runtime returns `-1` when compilation or flag validation fails, which records
/// `PREG_INTERNAL_ERROR`; a recorded match error releases the pieces and also yields
/// `false`. A real array pointer is boxed through the dynamic container path so its
/// indexed or hash storage keeps the matching Mixed tag.
fn box_split_or_false(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let invalid_label = ctx.next_label("preg_split_invalid");
    let error_label = ctx.next_label("preg_split_match_error");
    let false_label = ctx.next_label("preg_split_false");
    let done_label = ctx.next_label("preg_split_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmn x0, #1");                              // compare the array pointer against the failure sentinel
            ctx.emitter.instruction(&format!("b.eq {invalid_label}"));          // -1 is an invalid pattern
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, -1");                             // compare the array pointer against the failure sentinel
            ctx.emitter.instruction(&format!("je {invalid_label}"));            // -1 is an invalid pattern
        }
    }
    super::regex_errors::emit_branch_if_error(ctx, &error_label);
    crate::codegen::emit_box_current_owned_value_as_mixed(
        ctx.emitter,
        &PhpType::Array(Box::new(PhpType::Mixed)),
    );
    abi::emit_jump(ctx.emitter, &done_label);
    // -- a match error drops the partial pieces and returns false --
    ctx.emitter.label(&error_label);
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_jump(ctx.emitter, &false_label);
    ctx.emitter.label(&invalid_label);
    super::regex_errors::emit_record_internal_error(ctx);
    ctx.emitter.label(&false_label);
    emit_box_false(ctx);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Returns whether the capture destination is native `array<mixed>` storage, which must keep
/// the runtime's boxed matrix.
///
/// A reference cell shared with an `array<mixed>` alias, and the raw side of a slot that only
/// becomes such a cell on some paths, hold boxed cells for every other reader of that storage.
/// The boxed matrix is a valid `array<mixed>`; typed rows written there would be read as boxes.
/// Every other destination is either typed like the capture or boxed as a whole `Mixed` value.
fn destination_holds_boxed_cells(
    ctx: &FunctionContext<'_>, slot: LocalSlotId, boxed: &PhpType,
) -> Result<bool> {
    if ctx.local_stores_ref_cell_pointer(slot)
        && ctx.ref_cell_payload_type(slot)?.codegen_repr() == *boxed
    {
        return Ok(true);
    }
    Ok(!ctx.local_ref_cell_representation_is_definite(slot)
        && ctx.local_php_type(slot)?.codegen_repr() == *boxed)
}

/// Replaces the boxed capture matrix in the array result register with an owned `array<rows>`.
///
/// `__rt_preg_match_all_capture` boxes every row and every cell as Mixed, because its flags
/// choose the shape at run time. A call that passes no flags can only return PATTERN_ORDER
/// rows of strings, so the layout the checker types is rebuilt from the boxed matrix with the
/// by-reference writeback conversion, and the boxed matrix is released. The failure array of
/// an invalid pattern is empty and converts to an empty typed array. The count in the integer
/// result register is preserved.
fn emit_unbox_capture_matrix(ctx: &mut FunctionContext<'_>, rows: &PhpType) {
    let result = abi::int_result_reg(ctx.emitter);
    let array = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdx",
    };
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_push_reg(ctx.emitter, array);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // pass the boxed capture matrix to the conversion
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdx");                            // pass the boxed capture matrix to the conversion
        }
    }
    super::super::reference_arguments::emit_owned_typed_array_from_borrowed(ctx, rows);
    // -- swap the typed matrix with the boxed one, which the helper no longer needs --
    abi::emit_pop_reg(ctx.emitter, array);
    abi::emit_push_reg(ctx.emitter, result);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // pass the boxed capture matrix to the release helper
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdx");                            // pass the boxed capture matrix to the release helper
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_pop_reg(ctx.emitter, array);
    abi::emit_pop_reg(ctx.emitter, result);
}

/// Stores the capture array only when the regex call succeeded, releasing the failure array otherwise.
///
/// PHP leaves a caller-supplied `$matches` variable untouched when pattern compilation fails
/// or `preg_match()` sees the removed `/e` modifier. The runtime reports that path with a `-1`
/// count and a fresh empty array, so the lowering drops the array instead of writing it.
pub(super) fn store_matches_array_on_success(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    raw_capture_type: &PhpType,
) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    let failed = ctx.next_label("preg_matches_failed");
    let done = ctx.next_label("preg_matches_store_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmn x0, #1");                              // did pattern compilation return the -1 failure sentinel?
            ctx.emitter.instruction(&format!("b.eq {}", failed));               // leave the caller's matches variable untouched
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, -1");                             // did pattern compilation return the -1 failure sentinel?
            ctx.emitter.instruction(&format!("je {}", failed));                 // leave the caller's matches variable untouched
        }
    }
    store_matches_array(ctx, slot, raw_capture_type)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&failed);
    abi::emit_push_reg(ctx.emitter, result);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // pass the unused failure array to the release helper
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdx");                            // pass the unused failure array to the release helper
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_pop_reg(ctx.emitter, result);
    ctx.emitter.label(&done);
    Ok(())
}

/// Stores the runtime-built matches array into a local slot without clobbering the match flag.
fn store_matches_array(ctx: &mut FunctionContext<'_>, slot: LocalSlotId, raw_capture_type: &PhpType) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    let array = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdx",
    };
    // Both return values must survive retirement and optional Mixed boxing.
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_push_reg(ctx.emitter, array);
    let dynamic = ctx.local_ref_cell_representation_is_dynamic(slot);
    let raw = dynamic.then(|| ctx.next_label("preg_matches_raw_slot"));
    let stored = dynamic.then(|| ctx.next_label("preg_matches_published"));
    if let Some(raw) = &raw {
        let state = ctx.ref_cell_state_offset(slot).ok_or_else(||
            CodegenIrError::invalid_module("dynamic regex capture slot has no representation flag"))?;
        let scratch = abi::secondary_scratch_reg(ctx.emitter);
        abi::load_at_offset(ctx.emitter, scratch, state);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbz {scratch}, {raw}"));      // only raw storage uses ordinary local writeback
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("test {scratch}, {scratch}")); // inspect the slot's current representation
                ctx.emitter.instruction(&format!("jz {raw}"));                  // only raw storage uses ordinary local writeback
            }
        }
    }
    if ctx.local_stores_ref_cell_pointer(slot) {
        let payload = ctx.ref_cell_payload_type(slot)?.codegen_repr();
        if payload != PhpType::Mixed && payload != *raw_capture_type {
            return Err(CodegenIrError::unsupported(format!(
                "regex capture output cannot retype a native reference with {:?} payload", payload,
            )));
        }
        abi::emit_pop_reg(ctx.emitter, result);
        if payload == PhpType::Mixed {
            crate::codegen::emit_box_current_owned_value_as_mixed(
                ctx.emitter, &PhpType::Array(Box::new(PhpType::Mixed)),
            );
        }
        super::super::local_stores::publish_current_ref_cell_value(
            ctx, slot, &payload, super::super::local_stores::RefCellStorePrevious::RetireAcquired,
        )?;
        if let Some(stored) = &stored { abi::emit_jump(ctx.emitter, stored); }
    }
    if let Some(raw) = &raw { ctx.emitter.label(raw); }
    if !ctx.local_ref_cell_representation_is_definite(slot) {
        ctx.release_local_before_refcounted_writeback(slot)?;
        abi::emit_pop_reg(ctx.emitter, result);
        if matches!(ctx.local_php_type(slot)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
            crate::codegen::emit_box_current_owned_value_as_mixed(
                ctx.emitter, &PhpType::Array(Box::new(PhpType::Mixed)),
            );
        }
        ctx.store_current_result_to_local(slot)?;
    }
    if let Some(stored) = &stored { ctx.emitter.label(stored); }
    abi::emit_pop_reg(ctx.emitter, result);
    Ok(())
}

/// Returns the instruction that defines an SSA value, when it has one.
fn value_source_instruction<'a>(
    ctx: &'a FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<&'a Instruction>> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(None);
    };
    ctx.function
        .instruction(inst)
        .map(Some)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))
}

/// Loads a string operand into an explicit pointer/length register pair.
fn load_string_arg(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    ptr_reg: &str,
    len_reg: &str,
    context: &str,
) -> Result<()> {
    super::strings::load_value_as_string_to_regs(ctx, value, context, ptr_reg, len_reg)
}

/// Loads several string operands into their argument registers, in the order given.
///
/// Converting a boxed operand calls a runtime helper that clobbers argument registers, so each
/// earlier pair waits on the stack until the last one is materialized.
fn load_string_args(
    ctx: &mut FunctionContext<'_>,
    operands: &[(ValueId, &str, &str, &str)],
) -> Result<()> {
    for (index, (value, ptr_reg, len_reg, context)) in operands.iter().enumerate() {
        load_string_arg(ctx, *value, ptr_reg, len_reg, context)?;
        if index + 1 < operands.len() {
            abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
        }
    }
    for (_, ptr_reg, len_reg, _) in operands.iter().rev().skip(1) {
        abi::emit_pop_reg_pair(ctx.emitter, ptr_reg, len_reg);
    }
    Ok(())
}

/// Loads the optional `preg_split()` limit, using PHP's default `-1`.
fn load_limit_arg(ctx: &mut FunctionContext<'_>, limit: Option<ValueId>, reg: &str) -> Result<()> {
    let Some(limit) = limit else {
        abi::emit_load_int_immediate(ctx.emitter, reg, -1);
        return Ok(());
    };
    require_integer_like(ctx.load_value_to_reg(limit, reg)?, "preg_split limit")
}

/// Loads an optional preg flags integer, using PHP's default `0`.
pub(super) fn load_flags_arg(ctx: &mut FunctionContext<'_>, flags: Option<ValueId>, reg: &str) -> Result<()> {
    let Some(flags) = flags else {
        abi::emit_load_int_immediate(ctx.emitter, reg, 0);
        return Ok(());
    };
    require_integer_like(ctx.load_value_to_reg(flags, reg)?, "preg flags")
}

/// Verifies that a regex integer option is statically integer-like.
pub(super) fn require_integer_like(ty: PhpType, context: &str) -> Result<()> {
    if matches!(ty, PhpType::Int | PhpType::Bool) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} for PHP type {:?}",
        context, ty
    )))
}
