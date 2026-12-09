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
//! - Regex output variables are written through the local's active raw/ref-cell representation.
//!   `preg_match_all()` also accepts a defaulted (omitted) `$matches`, which makes it count-only.
//! - `preg_match_all()` rejects unknown or conflicting `PREG_*` flag bits with a `ValueError`
//!   before running the regex.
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
use super::super::load_value_to_first_int_arg;

const PREG_SPLIT_FORCE_MIXED_RESULT: i64 = 1 << 30;
const PREG_MATCH_ALL_SUPPORTED_FLAGS: i64 = 1 | 2 | 256 | 512;

/// Lowers `preg_match(pattern, subject, &$matches?, flags?, offset?)` through the regex helpers.
pub(crate) fn lower_preg_match(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_match", 2, 5)?;
    super::regex_errors::emit_clear_error(ctx);
    // `$flags` / `$offset` forms run through the capture window helper (EIR lowering gives them
    // exactly five operands, the plain form at most three).
    if inst.operands.len() > 3 {
        return super::regex_match_window::lower_preg_match_extended(ctx, inst);
    }
    let pattern = super::expect_operand(inst, 0)?;
    let subject = super::expect_operand(inst, 1)?;
    let matches_slot = inst
        .operands
        .get(2)
        .copied()
        .map(|value| optional_local_slot_operand(ctx, value, "preg_match matches"))
        .transpose()?
        .flatten();
    load_match_args(
        ctx,
        pattern,
        subject,
        inst.operands.get(3).copied(),
        inst.operands.get(4).copied(),
    )?;
    if let Some(slot) = matches_slot {
        abi::emit_call_label(ctx.emitter, "__rt_preg_match_capture");
        emit_preg_compile_warning(ctx, "preg_match");
        super::regex_errors::emit_fold_exec_error_into_count(ctx);
        super::regex_errors::emit_push_last_error(ctx);
        store_matches_array_on_success(ctx, slot, &PhpType::Array(Box::new(PhpType::Str)))?;
        super::regex_errors::emit_pop_last_error(ctx);
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_preg_match");
        emit_preg_compile_warning(ctx, "preg_match");
        super::regex_errors::emit_fold_exec_error_into_count(ctx);
    }
    if result_is_boxed(ctx, inst)? {
        box_count_or_false(ctx)?;
    }
    super::store_if_result(ctx, inst)
}

/// Reports php's `Compilation failed` warning for `function` when the regex helper just called
/// could not compile its pattern (`__rt_preg_compile_warning`); every result register survives.
fn emit_preg_compile_warning(ctx: &mut FunctionContext<'_>, function: &str) {
    let (label, len) = ctx.data.add_string(function.as_bytes());
    let (pointer, length) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x9", "x10"),
        Arch::X86_64 => ("r10", "r11"),
    };
    abi::emit_symbol_address(ctx.emitter, pointer, &label);
    abi::emit_load_int_immediate(ctx.emitter, length, len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_preg_compile_warning");
}

/// Returns whether the checker typed this preg call's result for its failure value.
fn result_is_boxed(ctx: &FunctionContext<'_>, inst: &Instruction) -> Result<bool> {
    match inst.result {
        Some(result) => Ok(matches!(ctx.value_php_type(result)?.codegen_repr(), PhpType::Mixed)),
        None => Ok(false),
    }
}

/// Boxes a `preg_replace` / `preg_replace_callback` string result as the call's `string|null` cell.
///
/// The helper returns the string in the result registers, or the null sentinel pointer for a
/// pattern php rejects. The boxed cell then goes through `finish_replacement_result`, which
/// turns it into `null` when the call's own match failed (`_preg_exec_error`) and records
/// `PREG_INTERNAL_ERROR` for the rejected pattern.
fn emit_box_preg_replace_result(ctx: &mut FunctionContext<'_>) {
    let null_label = ctx.next_label("preg_replace_null");
    let done_label = ctx.next_label("preg_replace_boxed");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x9", crate::codegen::NULL_SENTINEL);
            ctx.emitter.instruction("cmp x1, x9");                              // did the helper return the null sentinel?
            ctx.emitter.instruction(&format!("b.eq {null_label}"));             // a rejected pattern boxes null
            ctx.emitter.instruction("mov x0, #1");                              // runtime tag 1 is string; the pair is already the payload
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.instruction(&format!("b {done_label}"));
            ctx.emitter.label(&null_label);
            ctx.emitter.instruction("mov x0, #8");                              // runtime tag 8 is null
            ctx.emitter.instruction("mov x1, #0");                              // null carries no payload
            ctx.emitter.instruction("mov x2, #0");
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.label(&done_label);
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "r10", crate::codegen::NULL_SENTINEL);
            ctx.emitter.instruction("cmp rax, r10");                            // did the helper return the null sentinel?
            ctx.emitter.instruction(&format!("je {null_label}"));               // a rejected pattern boxes null
            ctx.emitter.instruction("mov rdi, rax");                            // the result pointer becomes the low payload
            ctx.emitter.instruction("mov rsi, rdx");                            // the result length becomes the high payload
            ctx.emitter.instruction("mov eax, 1");                              // runtime tag 1 is string
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.instruction(&format!("jmp {done_label}"));
            ctx.emitter.label(&null_label);
            ctx.emitter.instruction("mov eax, 8");                              // runtime tag 8 is null
            ctx.emitter.instruction("xor edi, edi");                            // null carries no payload
            ctx.emitter.instruction("xor esi, esi");
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            ctx.emitter.label(&done_label);
        }
    }
    super::regex_errors::finish_replacement_result(ctx);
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
        emit_preg_compile_warning(ctx, "preg_match_all");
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
        emit_preg_compile_warning(ctx, "preg_match_all");
        super::regex_errors::emit_fold_exec_error_into_count(ctx);
        super::regex_match_window::discard_matches_array(ctx);
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_preg_match_all");
        emit_preg_compile_warning(ctx, "preg_match_all");
        super::regex_errors::emit_fold_exec_error_into_count(ctx);
    }
    if result_is_boxed(ctx, inst)? {
        box_count_or_false(ctx)?;
    }
    super::store_if_result(ctx, inst)
}

/// Raises PHP's `ValueError` when `preg_match_all()` receives a non-`PREG_*` flag set.
///
/// php-src rejects unknown bits and the conflicting `PREG_PATTERN_ORDER | PREG_SET_ORDER`
/// pair before running the regex. The lowering checks the materialized flags register
/// (`x5` / `r8`) in place, with scratch registers that leave the offset argument (`x6` / `r9`)
/// and the string operands untouched.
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
            ctx.emitter.instruction("mov r11, r8");                             // copy the flags before masking
            ctx.emitter.instruction("and r11, r10");                            // isolate bits outside the PREG_* set
            ctx.emitter.instruction(&format!("jnz {}", invalid));               // unknown bits are a ValueError
            ctx.emitter.instruction("mov r11, r8");                             // copy the flags before inspecting the order bits
            ctx.emitter.instruction("and r11, 3");                              // isolate the two order-mode bits
            ctx.emitter.instruction("cmp r11, 3");                              // both order modes together are invalid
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

/// Lowers `preg_replace(pattern, replacement, subject, limit, count)` through the regex helper.
pub(crate) fn lower_preg_replace(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count_between(inst, "preg_replace", 3, 5)?;
    super::regex_errors::emit_clear_error(ctx);
    let pattern = super::expect_operand(inst, 0)?;
    let replacement = super::expect_operand(inst, 1)?;
    let subject = super::expect_operand(inst, 2)?;
    let limit = inst.operands.get(3).copied();
    let count_slot = inst
        .operands
        .get(4)
        .copied()
        .map(|value| optional_local_slot_operand(ctx, value, "preg_replace count"))
        .transpose()?
        .flatten();
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_args(
                ctx,
                &[
                    (pattern, "preg_replace pattern"),
                    (replacement, "preg_replace replacement"),
                    (subject, "preg_replace subject"),
                ],
                &[("x1", "x2"), ("x3", "x4"), ("x5", "x6")],
            )?;
            load_integer_args(
                ctx,
                &[(limit, -1, "preg_replace limit")],
                &["x7"],
                &[("x1", "x2"), ("x3", "x4"), ("x5", "x6")],
                &[],
            )?;
        }
        Arch::X86_64 => {
            load_string_args(
                ctx,
                &[
                    (pattern, "preg_replace pattern"),
                    (replacement, "preg_replace replacement"),
                    (subject, "preg_replace subject"),
                ],
                &[("rdi", "rsi"), ("rdx", "rcx"), ("r8", "r9")],
            )?;
            load_integer_args(
                ctx,
                &[(limit, -1, "preg_replace limit")],
                &["r10"],
                &[("rdi", "rsi"), ("rdx", "rcx"), ("r8", "r9")],
                &[],
            )?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_replace");
    emit_preg_compile_warning(ctx, "preg_replace");
    if let Some(slot) = count_slot {
        store_preg_replace_count(ctx, slot)?;
    }
    if result_is_boxed(ctx, inst)? {
        emit_box_preg_replace_result(ctx);
    }
    super::store_if_result(ctx, inst)
}

/// Lowers callback replacement with its optional limit and by-reference counter.
pub(crate) fn lower_preg_replace_callback(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    // A sixth operand is `$flags` at its default: a call that passes flags is redirected to
    // `crate::preg_array_prelude` before it is lowered here.
    super::ensure_arg_count_between(inst, "preg_replace_callback", 3, 6)?;
    super::regex_errors::emit_clear_error(ctx);
    let pattern = super::expect_operand(inst, 0)?;
    let callback = super::expect_operand(inst, 1)?;
    let subject = super::expect_operand(inst, 2)?;
    let limit = inst.operands.get(3).copied();
    let count_slot = inst
        .operands
        .get(4)
        .copied()
        .map(|value| optional_local_slot_operand(ctx, value, "preg_replace_callback count"))
        .transpose()?
        .flatten();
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
            load_string_args(
                ctx,
                &[
                    (pattern, "preg_replace_callback pattern"),
                    (subject, "preg_replace_callback subject"),
                ],
                &[("x1", "x2"), ("x5", "x6")],
            )?;
            abi::emit_symbol_address(ctx.emitter, "x3", &callback_target.entry_label);
            load_static_callback_env_arg(ctx, "x4", env_bytes, env_offset);
            load_integer_args(
                ctx,
                &[(limit, -1, "preg_replace_callback limit")],
                &["x7"],
                &[("x1", "x2"), ("x5", "x6")],
                &["x3", "x4"],
            )?;
        }
        Arch::X86_64 => {
            load_string_args(
                ctx,
                &[
                    (pattern, "preg_replace_callback pattern"),
                    (subject, "preg_replace_callback subject"),
                ],
                &[("rdi", "rsi"), ("r8", "r9")],
            )?;
            abi::emit_symbol_address(ctx.emitter, "rdx", &callback_target.entry_label);
            load_static_callback_env_arg(ctx, "rcx", env_bytes, env_offset);
            load_integer_args(
                ctx,
                &[(limit, -1, "preg_replace_callback limit")],
                &["r10"],
                &[("rdi", "rsi"), ("r8", "r9")],
                &["rdx", "rcx"],
            )?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_replace_callback");
    if owned_descriptor {
        abi::emit_pop_call_operand_owner(ctx.emitter);
    }
    emit_preg_compile_warning(ctx, "preg_replace_callback");
    if let Some(slot) = count_slot {
        store_preg_replace_count(ctx, slot)?;
    }
    let boxed = result_is_boxed(ctx, inst)?;
    if boxed {
        emit_box_preg_replace_result(ctx);
    }
    callback_target.release_env(ctx, env_bytes, boxed);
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

    /// Releases any reserved callback environment while preserving the regex result, which is a
    /// boxed `string|null` in the integer result register when `boxed` and a string pair otherwise.
    fn release_env(&self, ctx: &mut FunctionContext<'_>, env_bytes: usize, boxed: bool) {
        self.env.release(ctx, env_bytes, boxed);
    }
}

/// Descriptor environment source used by the regex callback wrapper.
enum PregReplaceCallbackEnv {
    Descriptor(ValueId),
    RuntimeString(ValueId),
    /// A BOXED callback whose shape is only known at run time — a closure read out of an untyped
    /// property, the commonest way real code passes one. The tag dispatch that turns it into a
    /// descriptor is the same one `__elephc_normalize_callable` performs at a `callable`
    /// parameter boundary.
    RuntimeMixed(ValueId),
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
            Self::RuntimeMixed(callback) => {
                reserve_runtime_mixed_descriptor_callback_env(ctx, *callback, strict_php)
            }
            Self::CallableArray {
                callable,
                instance_only,
                ..
            } => reserve_callable_array_descriptor_callback_env(ctx, *callable, *instance_only),
        }
    }

    /// Releases a descriptor environment only when this target owns the descriptor.
    fn release(&self, ctx: &mut FunctionContext<'_>, env_bytes: usize, boxed: bool) {
        if env_bytes == 0 {
            return;
        }
        if self.releases_descriptor() {
            release_descriptor_callback_env_preserving_result(ctx, env_bytes, boxed);
        } else {
            abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
        }
    }

    /// Returns true when the environment owns a descriptor pointer that must be released.
    fn releases_descriptor(&self) -> bool {
        matches!(
            self,
            Self::RuntimeString(_) | Self::RuntimeMixed(_) | Self::CallableArray { .. }
        )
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
        // A boxed callback: its runtime tag decides whether it is a closure, a function name, or
        // a `[$object, 'method']` array, and the same dispatch a `callable` parameter boundary
        // uses answers that here. Symfony's `CompiledUrlMatcherDumper::compileDynamicRoutes`
        // passes `$state->getVars` — a closure held in an untyped property — and refusing it made
        // the whole route dumper uncompilable.
        PhpType::Mixed | PhpType::Union(_) => {
            return Ok(PregReplaceCallbackTarget {
                entry_label: emit_descriptor_callback_wrapper(ctx),
                env: PregReplaceCallbackEnv::RuntimeMixed(callback),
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
    // Not shared by ABI shape; see the array_map twin for the two ways that broke.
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

/// Reserves a one-slot callback environment containing a descriptor built from a BOXED callback.
///
/// The mirror of [`reserve_runtime_string_descriptor_callback_env`] for a callback whose static
/// type says only `mixed`: the descriptor emitter dispatches on the value's runtime tag, so a
/// closure, a function-name string and a `[$object, 'method']` array all land on the same
/// descriptor the wrapper already knows how to invoke.
fn reserve_runtime_mixed_descriptor_callback_env(
    ctx: &mut FunctionContext<'_>,
    callable: ValueId,
    strict_php: bool,
) -> Result<usize> {
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    // `retain_existing_descriptor` keeps a boxed value that ALREADY holds a descriptor alive for
    // this environment, which owns its slot and releases it (see `releases_descriptor`).
    callables::emit_runtime_mixed_callable_descriptor_value(
        ctx,
        callable,
        "preg_replace_callback",
        true,
        strict_php,
    )?;
    let descriptor_reg = abi::int_result_reg(ctx.emitter).to_string();
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("str {descriptor_reg}, [sp]")); // store the boxed-callback descriptor for the regex callback wrapper
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("mov QWORD PTR [rsp], {descriptor_reg}"));
            // store the boxed-callback descriptor for the regex callback wrapper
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

/// Releases an owned descriptor env while preserving the regex replacement result.
///
/// The descriptor is reloaded into the integer result register to be released, so a result
/// already boxed there must be saved instead of the string pair: saving only the pair returned
/// the descriptor's address as the result, which `var_dump` printed as an `int`.
fn release_descriptor_callback_env_preserving_result(
    ctx: &mut FunctionContext<'_>,
    env_bytes: usize,
    boxed: bool,
) {
    let (ptr_reg, len_reg) = if boxed {
        // A distinct second register: reloading one register twice from a pair is unpredictable
        // on AArch64.
        match ctx.emitter.target.arch {
            Arch::AArch64 => ("x0", "x1"),
            Arch::X86_64 => ("rax", "rdx"),
        }
    } else {
        abi::string_result_regs(ctx.emitter)
    };
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), 16);
    callable_descriptor::emit_release_current_descriptor(ctx.emitter);
    abi::emit_pop_reg_pair(ctx.emitter, ptr_reg, len_reg);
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
            load_string_args(
                ctx,
                &[
                    (pattern, "preg_split pattern"),
                    (subject, "preg_split subject"),
                ],
                &[("x1", "x2"), ("x3", "x4")],
            )?;
            load_integer_args(
                ctx,
                &[
                    (limit, -1, "preg_split limit"),
                    (flags, 0, "preg_split flags"),
                ],
                &["x5", "x6"],
                &[("x1", "x2"), ("x3", "x4")],
                &[],
            )?;
            ctx.emitter
                .instruction(&format!("orr x6, x6, #{}", PREG_SPLIT_FORCE_MIXED_RESULT));
            // force boxed-Mixed split slots for EIR result layout
        }
        Arch::X86_64 => {
            load_string_args(
                ctx,
                &[
                    (pattern, "preg_split pattern"),
                    (subject, "preg_split subject"),
                ],
                &[("rdi", "rsi"), ("rdx", "rcx")],
            )?;
            load_integer_args(
                ctx,
                &[
                    (limit, -1, "preg_split limit"),
                    (flags, 0, "preg_split flags"),
                ],
                &["r8", "r9"],
                &[("rdi", "rsi"), ("rdx", "rcx")],
                &[],
            )?;
            ctx.emitter
                .instruction(&format!("or r9, {}", PREG_SPLIT_FORCE_MIXED_RESULT));
            // force boxed-Mixed split slots for EIR result layout
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_preg_split");
    emit_preg_compile_warning(ctx, "preg_split");
    if result_is_boxed(ctx, inst)? {
        box_split_or_false(ctx)?;
    }
    super::store_if_result(ctx, inst)
}

/// Loads pattern and subject string operands into the regex runtime ABI registers.
pub(super) fn load_pattern_and_subject(
    ctx: &mut FunctionContext<'_>,
    pattern: ValueId,
    subject: ValueId,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => load_string_args(
            ctx,
            &[(pattern, "preg pattern"), (subject, "preg subject")],
            &[("x1", "x2"), ("x3", "x4")],
        ),
        Arch::X86_64 => load_string_args(
            ctx,
            &[(pattern, "preg pattern"), (subject, "preg subject")],
            &[("rdi", "rsi"), ("rdx", "rcx")],
        ),
    }
}

/// Loads the common regex inputs plus PHP flags and starting offset.
fn load_match_args(
    ctx: &mut FunctionContext<'_>,
    pattern: ValueId,
    subject: ValueId,
    flags: Option<ValueId>,
    offset: Option<ValueId>,
) -> Result<()> {
    load_pattern_and_subject(ctx, pattern, subject)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => load_integer_args(
            ctx,
            &[(flags, 0, "preg flags"), (offset, 0, "preg offset")],
            &["x5", "x6"],
            &[("x1", "x2"), ("x3", "x4")],
            &[],
        ),
        Arch::X86_64 => load_integer_args(
            ctx,
            &[(flags, 0, "preg flags"), (offset, 0, "preg offset")],
            &["r8", "r9"],
            &[("rdi", "rsi"), ("rdx", "rcx")],
            &[],
        ),
    }
}

/// Returns an optional writable local slot, treating an omitted nullable default as no destination.
fn optional_local_slot_operand(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    context: &str,
) -> Result<Option<LocalSlotId>> {
    if matches!(ctx.value_php_type(value)?, PhpType::Void | PhpType::Never) {
        return Ok(None);
    }
    let Some(inst_ref) = value_source_instruction(ctx, value)? else {
        return Err(CodegenIrError::unsupported(format!(
            "{} argument that is not a local load",
            context
        )));
    };
    if !matches!(inst_ref.op, Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue) {
        return Err(CodegenIrError::unsupported(format!(
            "{} argument that is not a local variable",
            context
        )));
    }
    let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate else {
        return Err(CodegenIrError::invalid_module(format!(
            "{} load missing local slot",
            context
        )));
    };
    Ok(Some(slot))
}

/// Returns the local slot of a `preg_match_all()` `$matches` operand.
///
/// Named-argument lowering may materialize the default empty array (or null) when `$matches`
/// was omitted. Only that empty allocation is count-only; any other non-local storage still
/// goes through [`optional_local_slot_operand`], which refuses it instead of silently
/// discarding capture output.
pub(super) fn optional_matches_local_slot(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<LocalSlotId>> {
    if let Some(inst_ref) = value_source_instruction(ctx, value)? {
        if inst_ref.op == Op::ConstNull
            || (inst_ref.op == Op::ArrayNew && inst_ref.immediate == Some(Immediate::Capacity(0)))
        {
            return Ok(None);
        }
    }
    optional_local_slot_operand(ctx, value, "preg_match_all matches")
}

/// Returns whether a destination typed `array<mixed>` receives the runtime's string-slot list.
fn matches_need_mixed_slots(target_ty: &PhpType, raw_capture_type: &PhpType) -> bool {
    let raw_is_string_list = matches!(
        raw_capture_type, PhpType::Array(element) if element.codegen_repr() == PhpType::Str
    );
    raw_is_string_list
        && matches!(target_ty, PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed)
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

/// Widens the runtime-built matches list in the result register to boxed Mixed slots.
///
/// The runtime builds a list of strings: 16-byte `(ptr, len)` slots stamped with value_type 1.
/// A destination the checker typed `array<mixed>` -- because the program also writes into
/// `$matches`, as Symfony's `Request::getLanguageComponents()` does with
/// `$matches[1] = substr($matches[1], 2)` -- is read with 8-byte boxed slots, so storing the
/// list as it was made `isset($matches[3])` load half of a string slot as a box pointer and the
/// worker died on every request without an `Accept-Language` header. Hash storage (a pattern
/// with a capture NAME) and a list that already carries Mixed slots pass through unchanged.
fn emit_widen_matches_to_mixed_slots(ctx: &mut FunctionContext<'_>) {
    let done = ctx.next_label("preg_matches_mixed_done");
    let mixed_tag = crate::codegen_support::runtime_value_tag(&PhpType::Mixed);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {done}"));                // no matches array to widen
            ctx.emitter.instruction("ldr x9, [x0, #-8]");                       // load the matches array's packed kind word
            ctx.emitter.instruction("and x10, x9, #0xff");                      // isolate the storage kind
            ctx.emitter.instruction("cmp x10, #2");                             // only an indexed list has typed slots to widen
            ctx.emitter.instruction(&format!("b.ne {done}"));                   // hash storage keeps its own per-entry tags
            ctx.emitter.instruction("ubfx x1, x9, #8, #7");                     // isolate the runtime slot value_type
            ctx.emitter.instruction(&format!("cmp x1, #{mixed_tag}"));          // are the slots already boxed Mixed cells?
            ctx.emitter.instruction(&format!("b.eq {done}"));                   // nothing to widen
            abi::emit_call_label(ctx.emitter, "__rt_array_to_mixed");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // no matches array to widen
            ctx.emitter.instruction(&format!("jz {done}"));
            ctx.emitter.instruction("mov r10, QWORD PTR [rax - 8]");            // load the matches array's packed kind word
            ctx.emitter.instruction("mov r11, r10");                            // keep the kind word for the value_type
            ctx.emitter.instruction("and r11, 0xff");                           // isolate the storage kind
            ctx.emitter.instruction("cmp r11, 2");                              // only an indexed list has typed slots to widen
            ctx.emitter.instruction(&format!("jne {done}"));                    // hash storage keeps its own per-entry tags
            ctx.emitter.instruction("shr r10, 8");                              // move the slot value_type into the low bits
            ctx.emitter.instruction("and r10, 0x7f");                           // isolate the runtime slot value_type
            ctx.emitter.instruction(&format!("cmp r10, {mixed_tag}"));          // are the slots already boxed Mixed cells?
            ctx.emitter.instruction(&format!("je {done}"));                     // nothing to widen
            ctx.emitter.instruction("mov rdi, rax");                            // the list to convert
            ctx.emitter.instruction("mov rsi, r10");                            // its slot value_type
            abi::emit_call_label(ctx.emitter, "__rt_array_to_mixed");
        }
    }
    ctx.emitter.label(&done);
}

/// Stores the replacement count returned beside a string result into its caller local.
fn store_preg_replace_count(ctx: &mut FunctionContext<'_>, slot: LocalSlotId) -> Result<()> {
    let target_ty = ctx.local_php_type(slot)?.codegen_repr();
    let (result_ptr_reg, result_len_reg) = abi::string_result_regs(ctx.emitter);
    let int_result_reg = abi::int_result_reg(ctx.emitter);
    let count_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x3",
        Arch::X86_64 => "rcx",
    };

    abi::emit_reserve_temporary_stack(ctx.emitter, 32);
    abi::emit_store_to_sp(ctx.emitter, result_ptr_reg, 0);
    abi::emit_store_to_sp(ctx.emitter, result_len_reg, 8);
    abi::emit_store_to_sp(ctx.emitter, count_reg, 16);
    abi::emit_load_temporary_stack_slot(ctx.emitter, int_result_reg, 16);

    match target_ty {
        PhpType::Mixed => {
            abi::emit_push_reg(ctx.emitter, int_result_reg);
            ctx.release_local_before_refcounted_writeback(slot)?;
            abi::emit_pop_reg(ctx.emitter, int_result_reg);
            crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
        }
        PhpType::TaggedScalar => {
            crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
        }
        PhpType::Int => {}
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "regex replacement count destination with PHP type {:?}",
                other
            )));
        }
    }
    ctx.store_current_result_to_local(slot)?;

    abi::emit_load_temporary_stack_slot(ctx.emitter, result_ptr_reg, 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_len_reg, 8);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    Ok(())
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
        let widen = matches_need_mixed_slots(&payload, raw_capture_type);
        if payload != PhpType::Mixed && payload != *raw_capture_type && !widen
            && !matches!(payload, PhpType::AssocArray { .. })
        {
            return Err(CodegenIrError::unsupported(format!(
                "regex capture output cannot retype a native reference with {:?} payload", payload,
            )));
        }
        abi::emit_pop_reg(ctx.emitter, result);
        if widen {
            emit_widen_matches_to_mixed_slots(ctx);
        }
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
        let storage_ty = ctx.local_php_type(slot)?.codegen_repr();
        if matches_need_mixed_slots(&storage_ty, raw_capture_type) {
            emit_widen_matches_to_mixed_slots(ctx);
        }
        if matches!(storage_ty, PhpType::Mixed | PhpType::Union(_)) {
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

/// Materializes string-coercible operands without allowing later conversions to clobber earlier pairs.
fn load_string_args(
    ctx: &mut FunctionContext<'_>,
    args: &[(ValueId, &str)],
    destination_regs: &[(&str, &str)],
) -> Result<()> {
    if args.len() != destination_regs.len() {
        return Err(CodegenIrError::invalid_module(format!(
            "regex string argument count {} does not match destination count {}",
            args.len(),
            destination_regs.len()
        )));
    }
    let spill_bytes = args.len() * 16;
    abi::emit_reserve_temporary_stack(ctx.emitter, spill_bytes);
    let (result_ptr, result_len) = abi::string_result_regs(ctx.emitter);
    for (index, (value, context)) in args.iter().enumerate() {
        super::strings::load_value_as_string_to_regs(
            ctx,
            *value,
            context,
            result_ptr,
            result_len,
        )?;
        abi::emit_store_to_sp(ctx.emitter, result_ptr, index * 16);
        abi::emit_store_to_sp(ctx.emitter, result_len, index * 16 + 8);
    }
    for (index, (ptr_reg, len_reg)) in destination_regs.iter().enumerate() {
        abi::emit_load_temporary_stack_slot(ctx.emitter, ptr_reg, index * 16);
        abi::emit_load_temporary_stack_slot(ctx.emitter, len_reg, index * 16 + 8);
    }
    abi::emit_release_temporary_stack(ctx.emitter, spill_bytes);
    Ok(())
}

/// Materializes integer-coercible operands while preserving previously staged string arguments.
fn load_integer_args(
    ctx: &mut FunctionContext<'_>,
    args: &[(Option<ValueId>, i64, &str)],
    destination_regs: &[&str],
    preserved_string_regs: &[(&str, &str)],
    preserved_scalar_regs: &[&str],
) -> Result<()> {
    if args.len() != destination_regs.len() {
        return Err(CodegenIrError::invalid_module(format!(
            "regex integer argument count {} does not match destination count {}",
            args.len(),
            destination_regs.len()
        )));
    }
    let scalar_base = preserved_string_regs.len() * 16;
    let integer_base = scalar_base + preserved_scalar_regs.len() * 16;
    let spill_bytes = integer_base + args.len() * 16;
    abi::emit_reserve_temporary_stack(ctx.emitter, spill_bytes);
    for (index, (ptr_reg, len_reg)) in preserved_string_regs.iter().enumerate() {
        abi::emit_store_to_sp(ctx.emitter, ptr_reg, index * 16);
        abi::emit_store_to_sp(ctx.emitter, len_reg, index * 16 + 8);
    }
    for (index, reg) in preserved_scalar_regs.iter().enumerate() {
        abi::emit_store_to_sp(ctx.emitter, reg, scalar_base + index * 16);
    }
    for (index, (value, default, context)) in args.iter().enumerate() {
        if let Some(value) = value {
            load_integer_arg_to_result(ctx, *value, context)?;
        } else {
            let result_reg = abi::int_result_reg(ctx.emitter);
            abi::emit_load_int_immediate(ctx.emitter, result_reg, *default);
        }
        let result_reg = abi::int_result_reg(ctx.emitter);
        abi::emit_store_to_sp(
            ctx.emitter,
            result_reg,
            integer_base + index * 16,
        );
    }
    for (index, (ptr_reg, len_reg)) in preserved_string_regs.iter().enumerate() {
        abi::emit_load_temporary_stack_slot(ctx.emitter, ptr_reg, index * 16);
        abi::emit_load_temporary_stack_slot(ctx.emitter, len_reg, index * 16 + 8);
    }
    for (index, reg) in preserved_scalar_regs.iter().enumerate() {
        abi::emit_load_temporary_stack_slot(ctx.emitter, reg, scalar_base + index * 16);
    }
    for (index, destination_reg) in destination_regs.iter().enumerate() {
        abi::emit_load_temporary_stack_slot(
            ctx.emitter,
            destination_reg,
            integer_base + index * 16,
        );
    }
    abi::emit_release_temporary_stack(ctx.emitter, spill_bytes);
    Ok(())
}

/// Resolves a regex integer operand into the canonical integer result register.
fn load_integer_arg_to_result(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    context: &str,
) -> Result<()> {
    match ctx.value_php_type(value)?.codegen_repr() {
        PhpType::Int | PhpType::Bool => {
            ctx.load_value_to_result(value)?;
        }
        PhpType::TaggedScalar => {
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_tagged_scalar_to_int_null_as_zero(ctx.emitter);
        }
        PhpType::Mixed | PhpType::Union(_) => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
        }
        PhpType::Void | PhpType::Never => {
            let result_reg = abi::int_result_reg(ctx.emitter);
            abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
        }
        PhpType::Float => {
            ctx.load_value_to_result(value)?;
            abi::emit_float_result_to_int_result(ctx.emitter);
        }
        PhpType::Str => {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_str_to_int");
        }
        ty => {
            return Err(CodegenIrError::unsupported(format!(
                "{} for PHP type {:?}",
                context, ty
            )));
        }
    }
    Ok(())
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
